/**
 * The site as the browser tests see it, like prod: the standalone build finding ant-on-the-web
 * through a real Consul agent, behind a gateway sending /api to ant-on-the-web. Here that's a
 * fixture, its ants made up but shaped like the real ones. `npm run test:e2e` builds and runs it,
 * once as an environment that isn't beta and once as beta: `node tests/e2e/site.ts [env] [port]`.
 */
import { ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdtempSync } from "node:fs";
import {
  createServer,
  IncomingMessage,
  request,
  ServerResponse,
} from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** Where the browser tests open the site, see playwright.config.ts. */
export const PORT = 3299;
const ENVIRONMENT = process.argv[2] ?? "e2e";
const SITE_PORT = Number(process.argv[3] ?? PORT);
const STANDALONE = join(import.meta.dirname, "../../.next/standalone");
/** What serves the standalone build, as .anthill/run.sh runs it on a host. */
const SERVER = "node_modules/ant-library-nodejs/dist/next.js";

/** Who a visitor with the auth cookie is. */
const USER = {
  userId: "00000000-0000-0000-0000-0000000000aa",
  username: "someone",
  emails: ["someone@example.com", "someone.else@example.com"],
  phoneNumbers: ["+15555550123", "+15555550199"],
  joined: 1700000000,
  primaryContact: { email: "someone@example.com" } as
    { email: string } | { phone: string } | null,
};

/** The contact as ant-on-the-web's remove-contact and primary-contact take it. */
type Contact = { email?: string; phone?: string };

function isPrimary(contact: Contact): boolean {
  const primary = USER.primaryContact as Contact | null;
  return (
    primary !== null &&
    primary.email === contact.email &&
    primary.phone === contact.phone
  );
}

const WORDS = [
  "ant",
  "red",
  "carpenter",
  "who wants to move",
  "on a bike",
  "eating dinner",
  "that types other ants",
  "who is blurring the line between seeing the system for what it is and having a break",
  "tsa agent",
  "with huge cake",
];

/** Ants shaped like the real ones: a thousand-odd, some names long enough to wrap. */
const ANTS = Array.from({ length: 1296 }, (_, i) => {
  const name =
    i === 0
      ? "red ant"
      : `${WORDS[i % WORDS.length]} ant ${i}${i % 97 === 0 ? ` ${WORDS[7]}` : ""}`;
  return {
    antId: `00000000-0000-0000-0000-${String(i).padStart(12, "0")}`,
    antName: name,
    // Some have no hash, like the oldest real ones, and are ordered by the name's.
    hash: i % 5 === 0 ? null : (i * 2654435761) % 2147483647,
    createdAt: "2026-01-01T00:00:00Z",
    createdBy: "00000000-0000-0000-0000-000000000000",
    createdByUsername: i % 3 === 0 ? "nobody" : "someone",
    release: {
      releaseNumber: 1 + Math.floor(i / 100),
      releaseLabel: `release ${1 + Math.floor(i / 100)}`,
      createdAt: "2026-02-01T00:00:00Z",
      createdBy: "00000000-0000-0000-0000-000000000000",
    },
    favoritedAt: null as number | null,
  };
});

/**
 * Contacts the logged-in user sent a code to that aren't on the account yet. Tests run at once
 * against this one site, so each adds and removes contacts of its own.
 */
const pendingEmails: string[] = [];
const pendingPhoneNumbers: string[] = [];

/** The one-time code this ant-on-the-web "sends" and accepts. */
const OTP = "ant-abcde";

/** Favorites of the logged-in user, by ant id: when, in Unix seconds. */
const favorites = new Map<string, number>([[ANTS[0].antId, 1765000000]]);
/** Suggestions waiting for a release, newest first, as the feed lists them. */
const unreleased: unknown[] = [];

/** The login cookie with the attributes ant-on-the-web gives it, see cookie_defaults in auth.rs. */
const AUTH_COOKIE =
  "typesofants_auth=a-token; Path=/; HttpOnly; Secure; SameSite=Lax";

function loggedIn(req: IncomingMessage): boolean {
  return /typesofants_auth=/.test(req.headers.cookie ?? "");
}

/** Routes that need a login, which ant-on-the-web answers without one with a 401 NotLoggedIn. */
const NEEDS_LOGIN = new Set([
  "POST /api/users/email",
  "POST /api/users/phone-number",
  "POST /api/users/remove-contact",
  "POST /api/users/primary-contact",
  "POST /api/users/username",
]);

async function body(req: IncomingMessage): Promise<Record<string, unknown>> {
  let text = "";
  for await (const chunk of req) text += chunk;
  return text ? JSON.parse(text) : {};
}

/** The parts of ant-on-the-web the site uses. */
async function antOnTheWeb(req: IncomingMessage, res: ServerResponse) {
  const path = (req.url ?? "").split("?")[0];
  const json = (status: number, payload: unknown) => {
    res.writeHead(status, { "Content-Type": "application/json" });
    res.end(JSON.stringify(payload));
  };
  const route = `${req.method} ${path}`;
  if (NEEDS_LOGIN.has(route) && !loggedIn(req))
    return json(401, { __type: "NotLoggedIn" });
  switch (route) {
    case "GET /api/version":
      res.writeHead(200, { "Content-Type": "text/plain" });
      return res.end("675");
    case "GET /api/ants/total":
      return json(200, { total: ANTS.length });
    case "GET /api/ants/latest-ants":
      return json(200, {
        date: 1785767335,
        release: 13,
        ants: ANTS.slice(1200, 1230),
      });
    case "GET /api/ants/released-ants":
      return json(200, {
        ants: ANTS.map((ant) => ({
          ...ant,
          favoritedAt: loggedIn(req)
            ? (favorites.get(ant.antId) ?? null)
            : null,
        })),
        hasNextPage: false,
      });
    case "GET /api/ants/unreleased-ants":
      return json(200, { ants: unreleased });
    case "GET /api/users/user":
      return loggedIn(req)
        ? json(200, { user: USER, pendingEmails, pendingPhoneNumbers })
        : json(401, { __type: "NotLoggedIn" });
    case "POST /api/ants/suggest": {
      const { suggestionContent } = await body(req);
      const ant = {
        antId: crypto.randomUUID(),
        antName: suggestionContent,
        createdAt: new Date().toISOString(),
        createdByUsername: "nobody",
        status: "unreleased",
      };
      unreleased.unshift(ant);
      return json(200, { __type: "SuggestionResponse", ant });
    }
    case "POST /api/ants/favorite": {
      const { antId } = await body(req);
      favorites.set(String(antId), 1765100000);
      return json(200, {
        __type: "FavoriteAntResponse",
        favoritedAt: 1765100000,
      });
    }
    case "POST /api/ants/unfavorite": {
      const { antId } = await body(req);
      favorites.delete(String(antId));
      return json(200, { __type: "UnfavoriteAntResponse" });
    }
    case "POST /api/users/login": {
      // A username with a space is one ant-on-the-web turns down, as a field error.
      const { method } = await body(req);
      const username = String((method as { username?: string })?.username);
      return username.includes(" ")
        ? json(400, {
            __type: "ValidationError",
            errors: [{ field: "method.username", msg: "Username Invalid" }],
          })
        : (res.setHeader("Set-Cookie", AUTH_COOKIE),
          json(200, { __type: "LoginResponse" }));
    }
    case "POST /api/users/email": {
      const { email } = await body(req);
      if (USER.emails.includes(String(email)))
        return json(200, {
          __type: "AddEmailResponse",
          resolution: "alreadyAdded",
        });
      if (!pendingEmails.includes(String(email)))
        pendingEmails.push(String(email));
      return json(200, { __type: "AddEmailResponse", resolution: "added" });
    }
    case "POST /api/users/phone-number": {
      const { phoneNumber } = await body(req);
      const canonical = String(phoneNumber).replace(/[^+\d]/g, "");
      if (!pendingPhoneNumbers.includes(canonical))
        pendingPhoneNumbers.push(canonical);
      return json(200, {
        __type: "AddPhoneNumberResponse",
        resolution: "added",
      });
    }
    case "POST /api/users/remove-contact": {
      // The user keeps at least one contact, as ant-on-the-web's remove_contact requires.
      const { method } = await body(req);
      const { email, phone } = method as { email?: string; phone?: string };
      const list = email !== undefined ? USER.emails : USER.phoneNumbers;
      const contact = String(email ?? phone);
      if (!list.includes(contact))
        return json(400, {
          __type: "ValidationError",
          errors: [{ msg: "Not on your account." }],
        });
      if (USER.emails.length + USER.phoneNumbers.length <= 1)
        return json(400, {
          __type: "ValidationError",
          errors: [{ msg: "Can't remove your last verified contact." }],
        });
      list.splice(list.indexOf(contact), 1);
      // Another contact takes the removed primary's place.
      if (isPrimary(method as Contact))
        USER.primaryContact = USER.emails.length
          ? { email: USER.emails[0] }
          : { phone: USER.phoneNumbers[0] };
      return json(200, { __type: "RemoveContactResponse" });
    }
    case "POST /api/users/primary-contact": {
      const { method } = await body(req);
      const { email, phone } = method as Contact;
      const onAccount =
        email !== undefined
          ? USER.emails.includes(email)
          : USER.phoneNumbers.includes(String(phone));
      if (!onAccount)
        return json(400, {
          __type: "ValidationError",
          errors: [{ msg: "Not a verified contact on your account." }],
        });
      USER.primaryContact =
        email !== undefined ? { email } : { phone: String(phone) };
      return json(200, { __type: "PrimaryContactResponse" });
    }
    case "POST /api/users/username": {
      const { username } = await body(req);
      USER.username = String(username);
      return json(200, { __type: "ChangeUsernameResponse" });
    }
    case "POST /api/users/two-factor-code": {
      // Always the same answer: the profile's test changes the primary while logins run.
      return loggedIn(req)
        ? json(200, {
            __type: "TwoFactorCodeResponse",
            sentTo: {
              method: "email",
              masked: "s\u2022\u2022\u2022@example.com",
            },
          })
        : json(401, { __type: "NotLoggedIn" });
    }
    case "POST /api/users/verification-attempt": {
      const { method } = await body(req);
      const { email, phone, primary } = method as {
        email?: { email: string; otp: string };
        phone?: { phoneNumber: string; otp: string };
        primary?: { otp: string };
      };
      const submission = (email ?? phone ?? primary) as { otp: string };
      // A pending contact the code was right for joins the account.
      if (submission.otp === OTP) {
        if (email && pendingEmails.includes(email.email)) {
          pendingEmails.splice(pendingEmails.indexOf(email.email), 1);
          USER.emails.push(email.email);
        }
        const number = phone?.phoneNumber.replace(/[^+\d]/g, "");
        if (number && pendingPhoneNumbers.includes(number)) {
          pendingPhoneNumbers.splice(pendingPhoneNumbers.indexOf(number), 1);
          USER.phoneNumbers.push(number);
        }
      }
      return submission.otp === OTP
        ? (res.setHeader("Set-Cookie", AUTH_COOKIE),
          json(200, {
            __type: "VerificationAttemptResponse",
            type: "success",
          }))
        : json(400, {
            __type: "ValidationError",
            errors: [{ msg: "Invalid token." }],
          });
    }
    case "POST /api/users/password-reset-code":
      return json(200, {
        __type: "PasswordResetCodeResponse",
        msg: "One-time code sent.",
      });
    case "POST /api/users/password-reset-secret": {
      // One code works, the one "sent" to whatever contact was typed.
      const { method } = await body(req);
      const submission = Object.values(method as object)[0] as { otp: string };
      return submission.otp === OTP
        ? json(200, {
            __type: "PasswordResetSecretResponse",
            secret: "a-secret",
          })
        : json(400, {
            __type: "ValidationError",
            errors: [{ msg: "Invalid code." }],
          });
    }
    case "POST /api/users/password":
      // A reset logs the user in, see password() in users.rs.
      res.setHeader("Set-Cookie", AUTH_COOKIE);
      return json(200, { __type: "PasswordResetResponse" });
    case "POST /api/web-actions/action":
      return json(200, { __type: "WebActionResponse" });
    default:
      return json(404, {});
  }
}

function listen(server: ReturnType<typeof createServer>, port = 0) {
  return new Promise<number>((resolve) =>
    server.listen(port, "127.0.0.1", () =>
      resolve((server.address() as AddressInfo).port),
    ),
  );
}

async function until(ready: () => Promise<boolean>, what: string) {
  for (let attempt = 0; attempt < 300; attempt++) {
    try {
      if (await ready()) return;
    } catch {
      // Not listening yet.
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`${what} never became ready`);
}

/** A port nothing listens on, for the frontend, which only takes one as a number. */
async function freePort(): Promise<number> {
  const probe = createServer();
  const port = await listen(probe);
  await new Promise((resolve) => probe.close(resolve));
  return port;
}

async function main() {
  if (!existsSync(join(STANDALONE, SERVER))) {
    throw new Error("no standalone build, run `npm run test:e2e`");
  }
  const children: ChildProcess[] = [];
  const stop = () => {
    children.forEach((child) => child.kill());
    process.exit(0);
  };
  process.on("SIGTERM", stop);
  process.on("SIGINT", stop);

  const backend = await listen(createServer(antOnTheWeb));

  const consulPort = await freePort();
  const consul = spawn(
    "consul",
    [
      "agent",
      "-dev",
      "-node",
      "e2e",
      "-bind",
      "127.0.0.1",
      "-client",
      "127.0.0.1",
      "-http-port",
      String(consulPort),
      "-serf-lan-port",
      String(await freePort()),
      "-serf-wan-port",
      "-1",
      "-server-port",
      String(await freePort()),
      "-dns-port",
      "-1",
      "-grpc-port",
      "-1",
      // Dev mode opens gRPC over TLS on 8503 otherwise, which a second agent can't.
      "-grpc-tls-port",
      "-1",
      "-data-dir",
      mkdtempSync(join(tmpdir(), "consul-")),
    ],
    { stdio: "ignore" },
  );
  children.push(consul);
  const consulUrl = `http://127.0.0.1:${consulPort}`;
  await until(async () => {
    const res = await fetch(`${consulUrl}/v1/status/leader`);
    return res.ok && (await res.text()).length > 2;
  }, "consul");
  await fetch(`${consulUrl}/v1/agent/service/register`, {
    method: "PUT",
    body: JSON.stringify({
      ID: "ant-on-the-web",
      Name: "ant-on-the-web",
      Address: "127.0.0.1",
      Port: backend,
      Meta: { role: ENVIRONMENT },
    }),
  });

  const frontendPort = await freePort();
  const frontend = spawn(process.execPath, [SERVER], {
    cwd: STANDALONE,
    stdio: "inherit",
    env: {
      NODE_ENV: "production",
      PATH: process.env.PATH,
      HOSTNAME: "127.0.0.1",
      PORT: String(frontendPort),
      TYPESOFANTS_ENV: ENVIRONMENT,
      ANT_MATCHMAKER_HTTP_PORT: String(consulPort),
      VERSION: "e2e",
    },
  });
  children.push(frontend);
  frontend.on("exit", stop);

  // The gateway: /api to ant-on-the-web, everything else to the frontend.
  const gateway = createServer((req, res) => {
    const api = (req.url ?? "").startsWith("/api");
    const upstream = request(
      {
        host: "127.0.0.1",
        port: api ? backend : frontendPort,
        path: req.url,
        method: req.method,
        headers: req.headers,
      },
      (answer) => {
        res.writeHead(answer.statusCode ?? 502, answer.headers);
        answer.pipe(res);
      },
    );
    upstream.on("error", () => res.writeHead(502).end());
    req.pipe(upstream);
  });
  await listen(gateway, SITE_PORT);
  await until(
    async () => (await fetch(`http://127.0.0.1:${SITE_PORT}/blog/`)).ok,
    "the frontend",
  );
  console.log(`The ${ENVIRONMENT} site is at http://127.0.0.1:${SITE_PORT}`);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
