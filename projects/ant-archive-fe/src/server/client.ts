import { readFile, stat } from "node:fs/promises";
import { Agent, request } from "node:https";
import { Readable } from "node:stream";

import { resolve } from "./discovery.ts";

/**
 * A certificate, its key and the roots it trusts, as spiffe-helper writes them, outside the
 * project: the build has none of them to trace (turbopackIgnore).
 */
const FILES = ["cert.pem", "key.pem", "roots.pem"];

/** The agent presenting this process's certificate, built again whenever spiffe-helper rewrites it. */
let identity: { stamp: string; agent: Agent } | undefined;

async function identityAgent(): Promise<Agent> {
  // Where ant-host-agent tells a service with an identity its files are, as identity.rs says.
  const dir = process.env.TYPESOFANTS_TLS_DIR;
  if (!dir) {
    throw new Error(
      `calling a service serving mutual TLS needs TYPESOFANTS_TLS_DIR`,
    );
  }
  const stamp = (
    await Promise.all(
      FILES.map((file) => stat(/*turbopackIgnore: true*/ `${dir}/${file}`)),
    )
  )
    .map((s) => `${s.mtimeMs}:${s.size}`)
    .join(",");
  if (identity?.stamp !== stamp) {
    const [cert, key, ca] = await Promise.all(
      FILES.map((file) => readFile(/*turbopackIgnore: true*/ `${dir}/${file}`)),
    );
    // No keep-alive: an agent replaced at a renewal holds no connections open.
    identity = { stamp, agent: new Agent({ cert, key, ca }) };
  }
  return identity.agent;
}

/**
 * GETs `route` from an instance of `service`, like ant_library::http::Client: over mutual TLS as
 * this process's identity when the instance registered `https`, requiring its certificate to name
 * `service.<service>.<role>`, its registered environment, since an address can lie; over plain
 * HTTP when it registered anything else, as in ah dev.
 */
export async function call(
  service: string,
  route: string,
  headers: Record<string, string>,
): Promise<Response> {
  const endpoint = await resolve(service);
  if (!endpoint) throw new Error(`no ${service} in service discovery`);
  if (endpoint.scheme !== "https") {
    // no-store: never a cached answer.
    return fetch(`http://${endpoint.address}:${endpoint.port}${route}`, {
      cache: "no-store",
      headers,
    });
  }
  if (!endpoint.role) throw new Error(`${service} registered no role`);

  const agent = await identityAgent();
  return new Promise((ok, fail) => {
    const req = request(
      {
        host: endpoint.address,
        port: endpoint.port,
        path: route,
        headers,
        agent,
        // The name the certificate has to carry, checked like a hostname.
        servername: `service.${service}.${endpoint.role}`,
      },
      (res) => {
        const answer = new Headers();
        for (const [name, value] of Object.entries(res.headers)) {
          for (const v of [value ?? []].flat()) answer.append(name, v);
        }
        const status = res.statusCode ?? 502;
        const empty = [204, 205, 304].includes(status);
        if (empty) res.resume();
        ok(
          new Response(empty ? null : (Readable.toWeb(res) as ReadableStream), {
            status,
            headers: answer,
          }),
        );
      },
    );
    req.on("error", fail);
    req.end();
  });
}
