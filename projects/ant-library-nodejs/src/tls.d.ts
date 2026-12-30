import type { RequestListener, Server } from "node:http";
import type { Agent } from "node:https";

/** See tls.js. */
export function identityAgent(): Agent;

/** See tls.js. */
export function createServer(listener: RequestListener): Server;

/** See tls.js. */
export function createMetricsServer(listener: RequestListener): Server;
