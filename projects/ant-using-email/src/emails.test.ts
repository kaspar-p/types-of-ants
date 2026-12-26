import assert from "node:assert/strict";
import { test } from "node:test";

import nodemailer, { type Transport } from "nodemailer";

import { parseRecipients, sendAll } from "./emails.ts";

test("recipients are the first column of every row after the header", () => {
  const csv = [
    '"email","first_name"',
    '"a@example.com","A"',
    "b@example.com,B",
    "",
    "  c@example.com  ",
  ].join("\n");

  assert.deepEqual(parseRecipients(csv), [
    "a@example.com",
    "b@example.com",
    "c@example.com",
  ]);
});

test("a CSV with Windows line endings parses the same", () => {
  assert.deepEqual(parseRecipients("email\r\na@example.com\r\n"), [
    "a@example.com",
  ]);
});

test("every recipient gets the email, from the sender, with the subject and text", async () => {
  const transporter = nodemailer.createTransport({ jsonTransport: true });

  const outcome = await sendAll(transporter, {
    from: "ants@example.com",
    to: ["a@example.com", "b@example.com"],
    subject: "happy new year",
    text: "hello",
  });

  assert.deepEqual(outcome.failed, []);
  assert.deepEqual(
    outcome.sent.map((s) => s.to),
    ["a@example.com", "b@example.com"],
  );
  const first = JSON.parse(outcome.sent[0].info.message);
  assert.equal(first.from.address, "ants@example.com");
  assert.deepEqual(
    first.to.map((t: { address: string }) => t.address),
    ["a@example.com"],
  );
  assert.equal(first.subject, "happy new year");
  assert.equal(first.text, "hello");
});

// Refuses one recipient, like an SMTP server answering 550 for a mailbox that's gone.
function refusing(refused: string): Transport<{ to: string }> {
  return {
    name: "refusing",
    version: "1",
    send(mail, callback) {
      const to = mail.message.getEnvelope().to;
      if (to.includes(refused)) {
        callback(new Error(`550 no such user: ${refused}`), { to: "" });
      } else {
        callback(null, { to: to.join(",") });
      }
    },
  };
}

test("a recipient that fails is reported, and the rest are still sent", async () => {
  const transporter = nodemailer.createTransport(refusing("a@example.com"));

  const outcome = await sendAll(transporter, {
    from: "ants@example.com",
    to: ["a@example.com", "b@example.com"],
    subject: "happy new year",
    text: "hello",
  });

  assert.deepEqual(
    outcome.failed.map((f) => [f.to, f.error.message]),
    [["a@example.com", "550 no such user: a@example.com"]],
  );
  assert.deepEqual(
    outcome.sent.map((s) => s.to),
    ["b@example.com"],
  );
});
