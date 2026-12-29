import { request } from "node:https";
import { Readable } from "node:stream";
import { identityAgent } from "ant-library-nodejs/tls";

import { resolve } from "./discovery.ts";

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

  const agent = identityAgent();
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
