import { readFile } from "node:fs/promises";
import path from "node:path";

import nodemailer from "nodemailer";

import { parseRecipients, sendAll } from "./emails.ts";

const log = {
  info: (...args: unknown[]): void => {
    console.info("[ant-using-email]", "[inf]", ...args);
  },
  error: (...args: unknown[]): void => {
    console.error("[ant-using-email]", "[err]", ...args);
  },
};

const root = path.join(import.meta.dirname, "..");

function requireEnv(name: string): string {
  const value = process.env[name];
  if (!value) {
    throw new Error(`${name} isn't set, put it in .env.email`);
  }
  return value;
}

async function main(): Promise<void> {
  log.info("Starting...");

  const user = requireEnv("GMAIL_USER");
  const transporter = nodemailer.createTransport({
    service: "gmail",
    auth: { user, pass: requireEnv("GMAIL_PASSWORD") },
  });

  const text = await readFile(
    path.join(root, "emails", "12-31-2023", "new_year.txt"),
    "utf8",
  );
  const to = parseRecipients(
    await readFile(path.join(root, "data", "emails.csv"), "utf8"),
  );
  log.info("Got emails:", to);

  const outcome = await sendAll(transporter, {
    from: user,
    to,
    subject: "happy new year",
    text,
  });
  transporter.close();

  for (const { to, error } of outcome.failed) {
    log.error(`Failed to send to ${to}:`, error.message);
  }
  log.info(`Sent ${outcome.sent.length}, failed ${outcome.failed.length}.`);
  if (outcome.failed.length > 0) {
    process.exitCode = 1;
  }
}

await main();
