import { isServer } from "@tanstack/react-query";
import { PHASE_PRODUCTION_BUILD } from "next/dist/shared/lib/constants";
import { z } from "zod";

const environmentSchema = z.string().optional();

const isBuildTime = process.env.NEXT_PHASE === PHASE_PRODUCTION_BUILD;
const isClientSide = typeof document !== "undefined";

async function generateBaseUrl(): Promise<string> {
  const environment = environmentSchema.parse(
    process.env.NEXT_PUBLIC_TYPESOFANTS_ENV,
  );

  switch (environment) {
    case "dev": {
      return `http://localhost:3231`;
    }

    default: {
      if (isClientSide) {
        // If this code is running client-side, keep talking to the same endpoint that the user
        // navigated to originally, e.g. "https://beta.typesofants.org:2053"
        return document.baseURI;
      } else if (isBuildTime) {
        // If this code is running at build-time, return a fake URL to prevent needing to lookup env-vars.
        return "http://fake.local:1";
      } else {
        // If the code is running server-side, ask service discovery where this environment's
        // backend runs.
        return await discoveredBaseUrl();
      }
    }
  }
}

async function discoveredBaseUrl(): Promise<string> {
  // `typeof window` is replaced when bundling, so the browser's bundle drops the Consul client.
  if (typeof window !== "undefined") {
    throw new Error("ant-on-the-web is only discovered server-side");
  }
  const { discovery } = await import("./discovery");
  const backend = await discovery().resolve("ant-on-the-web");
  if (backend === undefined) {
    throw new Error("no ant-on-the-web in service discovery");
  }
  return `http://${backend.address}:${backend.port}`;
}

export async function getEndpoint(path: string): Promise<URL> {
  if (path[0] !== "/") path = "/" + path;
  return new URL(path, await generateBaseUrl());
}

export async function getFetchOptions(): Promise<RequestInit> {
  const environment = environmentSchema.parse(
    process.env.NEXT_PUBLIC_TYPESOFANTS_ENV,
  );

  const headers = {
    Cookie: isServer
      ? (await (await import("next/headers")).cookies()).toString()
      : "",
  };

  switch (environment) {
    case "dev": {
      return {
        credentials: "include",
        headers: headers,
      };
    }

    default: {
      return {
        headers,
      };
    }
  }
}
