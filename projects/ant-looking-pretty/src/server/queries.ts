import { cache } from "react";
import { z } from "zod";
import { getEndpoint, getFetchOptions } from "./lib";
import { backendFetch } from "./backend";

const antSchema = z.object({
  antId: z.string(),
  hash: z.number().optional(),
  antName: z.string(),
  createdAt: z.string(),
  createdByUsername: z.string(),
  favoritedAt: z.date().optional(),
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
  hash: z.number().optional(),
  antName: z.string(),
  createdAt: z.string(),
  createdByUsername: z.string(),
  favoritedAt: z
    .union([z.number(), z.string()])
    .nullable()
    .transform((v) => {
      if (v === null) return null;
      if (typeof v === "number") return v;
      return Math.floor(new Date(v).getTime() / 1000);
    }),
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
      }),
    }),
    transformer: (d: {
      user: {
        userId: string;
        phoneNumbers: string[];
        emails: string[];
        joined: number;
        username: string;
      };
    }): {
      user: {
        userId: string;
        phoneNumbers: string[];
        emails: string[];
        joined: Date;
        username: string;
      };
    } => ({
      ...d,
      user: { ...d.user, joined: new Date(d.user.joined * 1000) },
    }),
  },
  getPasswordResetCode: {
    name: "getPasswordResetCode",
    path: "/api/users/password-reset-code",
    transformer: (d: unknown) => d,
    inputSchema: z.object({
      username: z.string(),
      phoneNumber: z.string(),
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

  const data: unknown =
    "isJson" in query && !query.isJson ? await res.text() : await res.json();

  // Each query's transformer takes the shape its endpoint returns.
  const transform = query.transformer as (d: unknown) => QueryRet<Q>;
  return {
    success: true,
    data: await transform(data),
    error: undefined,
  };
}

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
): Promise<Response> {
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
