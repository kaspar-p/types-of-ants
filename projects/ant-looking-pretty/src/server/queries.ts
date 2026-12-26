import { cache } from "react";
import * as z from "zod/mini";
import { getEndpoint, getFetchOptions } from "./lib";
import { backendFetch, type BackendResponse } from "./backend";

/** The verified contact two-factor sends its code to unasked, or none while the account has none. */
export type PrimaryContact = { email: string } | { phone: string } | null;

const antSchema = z.object({
  antId: z.string(),
  hash: z.optional(z.number()),
  antName: z.string(),
  createdAt: z.string(),
  createdByUsername: z.string(),
  favoritedAt: z.optional(z.date()),
  status: z.union([
    z.literal("unreleased"),
    z.object({
      released: z.object({
        createdAt: z.string(),
        createdBy: z.string(),
        releaseNumber: z.number(),
      }),
    }),
  ]),
});

export type Ant = z.infer<typeof antSchema>;

export const releasedAntSchema = z.object({
  antId: z.string(),
  hash: z.optional(z.number()),
  antName: z.string(),
  createdAt: z.string(),
  createdByUsername: z.string(),
  favoritedAt: z.pipe(
    z.nullable(z.union([z.number(), z.string()])),
    z.transform((v) => {
      if (v === null) return null;
      if (typeof v === "number") return v;
      return Math.floor(new Date(v).getTime() / 1000);
    }),
  ),
  release: z.object({
    createdAt: z.string(),
    createdBy: z.string(),
    releaseNumber: z.number(),
    releaseLabel: z.string(),
  }),
});
export type ReleasedAnt = z.infer<typeof releasedAntSchema>;

/** Each name's hash, kept: an ant's name never changes, and the list has a thousand of them. */
const hashes = new Map<string, number>();

const contentHash = async (content: string): Promise<number> => {
  const known = hashes.get(content);
  if (known !== undefined) return known;
  const encoder = new TextEncoder();
  const buf = await crypto.subtle.digest("SHA-512", encoder.encode(content));
  const view = new DataView(buf);
  const hash = Math.abs(view.getInt32(0, false));
  hashes.set(content, hash);
  return hash;
};

const queries = {
  getVersion: {
    name: "getVersion",
    path: "/api/version",
    schema: z.string(),
    transformer: (d: string): string => d,
    isJson: false,
  },
  getLatestRelease: {
    name: "getLatestRelease",
    path: "/api/ants/latest-release",
    schema: z.object({
      release: z.object({
        releaseNumber: z.number(),
        createdAt: z.string(),
      }),
    }),
    transformer: (data: {
      release: {
        releaseNumber: number;
        createdAt: string;
      };
    }): { release: { releaseNumber: number; createdAt: Date } } => {
      return {
        release: {
          releaseNumber: data.release.releaseNumber,
          createdAt: new Date(data.release.createdAt),
        },
      };
    },
  },
  getLatestAnts: {
    name: "getLatestAnts",
    path: "/api/ants/latest-ants",
    schema: z.object({
      date: z.number(),
      ants: z.array(antSchema),
    }),
    transformer: (data: {
      date: number;
      ants: { antId: string; antName: string }[];
    }): { date: Date; ants: string[] } => {
      return {
        date: new Date(data.date * 1000),
        ants: data.ants.map((ant) => ant.antName),
      };
    },
  },
  getTotalAnts: {
    name: "getTotalAnts",
    path: "/api/ants/total",
    schema: z.object({
      total: z.number(),
    }),
    transformer(d: { total: number }): number {
      return d.total;
    },
  },
  getUnseenAnts: {
    name: "getUnseenAntsPaginated",
    path: "/api/ants/unreleased-ants",
    queryParams: ["page"],
    schema: z.object({
      ants: z.array(antSchema),
    }),
    transformer: (data: { ants: Ant[] }): Ant[] => {
      return data.ants;
    },
  },
  getReleasedAnts: {
    name: "getReleasedAnts",
    path: "/api/ants/released-ants",
    schema: z.object({
      ants: z.array(antSchema),
      hasNextPage: z.boolean(),
    }),
    transformer: async (data: {
      ants: ReleasedAnt[];
      hasNextPage: boolean;
    }): Promise<{ ants: ReleasedAnt[]; hasNextPage: boolean }> => {
      const ants = await Promise.all(
        data.ants.map(async (a) => ({
          ...a,
          hash: a.hash ?? (await contentHash(a.antName)),
        })),
      );

      ants.sort((a, b) => (a.hash < b.hash ? -1 : 1));

      return {
        ants: ants,
        hasNextPage: data.hasNextPage,
      };
    },
  },
  getUser: {
    name: "getUser",
    path: "/api/users/user",
    schema: z.object({
      user: z.object({
        userId: z.string(),
        username: z.string(),
        emails: z.array(z.string()),
        joined: z.number(),
        phoneNumbers: z.array(z.string()),
        primaryContact: z.nullable(
          z.union([
            z.object({ email: z.string() }),
            z.object({ phone: z.string() }),
          ]),
        ),
      }),
      pendingEmails: z.array(z.string()),
      pendingPhoneNumbers: z.array(z.string()),
    }),
    transformer: (d: {
      user: {
        userId: string;
        phoneNumbers: string[];
        emails: string[];
        joined: number;
        username: string;
        primaryContact: PrimaryContact;
      };
      pendingEmails: string[];
      pendingPhoneNumbers: string[];
    }): {
      user: {
        userId: string;
        phoneNumbers: string[];
        emails: string[];
        joined: Date;
        username: string;
        primaryContact: PrimaryContact;
        pendingEmails: string[];
        pendingPhoneNumbers: string[];
      };
    } => ({
      user: {
        ...d.user,
        joined: new Date(d.user.joined * 1000),
        pendingEmails: d.pendingEmails,
        pendingPhoneNumbers: d.pendingPhoneNumbers,
      },
    }),
  },
} as const;

type Query = (typeof queries)[keyof typeof queries];
type QueryRet<Q extends Query> = ReturnType<Q["transformer"]>;
type QueryParams<Q extends Query> = Q extends { queryParams: readonly string[] }
  ? { [x in Q["queryParams"][number]]: unknown }
  : undefined;

export const unwrap = async <Q extends Query>(
  f: Promise<QueryResult<Q>>,
): Promise<ReturnType<Q["transformer"]>> => {
  const r = await f;
  if (!r.success) {
    throw new Error(r.error);
  } else {
    return r.data;
  }
};

type QueryResult<Q extends Query> =
  | { success: true; data: ReturnType<Q["transformer"]>; error: undefined }
  | { success: false; data: undefined; error: string };

async function constructQuery<Q extends Query>(
  query: Q,
  inputData?: QueryParams<Q>,
): Promise<Awaited<QueryResult<Q>>> {
  const endpoint = await getEndpoint(query.path);
  if ("queryParams" in query && inputData !== undefined) {
    for (const param of query.queryParams) {
      endpoint.searchParams.set(
        param,
        encodeURIComponent(JSON.stringify(inputData[param])),
      );
    }
  }

  const res = await backendFetch(endpoint, await getFetchOptions());

  if (!res.ok) {
    return { success: false, data: undefined, error: await res.text() };
  }

  const text = await res.text();
  const key = endpoint.toString();
  const known = answers.get(key);
  if (known?.text === text) {
    return { success: true, data: known.data as QueryRet<Q>, error: undefined };
  }

  const data: unknown =
    "isJson" in query && !query.isJson ? text : JSON.parse(text);

  // Each query's transformer takes the shape its endpoint returns.
  const transform = query.transformer as (d: unknown) => QueryRet<Q>;
  const transformed = await transform(data);
  answers.set(key, { text, data: transformed });
  return { success: true, data: transformed, error: undefined };
}

/**
 * Each endpoint's last answer, its body and what it became. Released ants are the same on every
 * page until the next release: comparing the body costs microseconds, parsing and transforming
 * it again ~30ms on the hosts. Pages only read what they're given, so it's shared.
 */
const answers = new Map<string, { text: string; data: unknown }>();

// Each is asked for once per request, however many components show it: React's cache.
export const getVersion = cache(() => constructQuery(queries.getVersion));
export const getLatestAnts = cache(() => constructQuery(queries.getLatestAnts));
export const getTotalAnts = cache(() => constructQuery(queries.getTotalAnts));
export const getReleasedAnts = cache(() =>
  constructQuery(queries.getReleasedAnts),
);
export const getUnseenAnts = (page: number) =>
  constructQuery(queries.getUnseenAnts, { page });
export const getLatestRelease = () => constructQuery(queries.getLatestRelease);

async function constructQuery2<Q extends Query>(
  query: Q,
  inputData?: QueryParams<Q>,
): Promise<BackendResponse> {
  const endpoint = await getEndpoint(query.path);
  if ("queryParams" in query && inputData !== undefined) {
    for (const param of query.queryParams) {
      endpoint.searchParams.set(
        param,
        encodeURIComponent(JSON.stringify(inputData[param])),
      );
    }
  }

  const response = await backendFetch(endpoint, await getFetchOptions());

  return response;
}

export const getUser = () => constructQuery2(queries.getUser);
export const getUserSchema = queries.getUser;
