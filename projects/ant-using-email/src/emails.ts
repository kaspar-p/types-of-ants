import type { Transporter } from "nodemailer";

export type Email = {
  from: string;
  to: string[];
  subject: string;
  text: string;
};

export type Outcome<T> = {
  sent: { to: string; info: T }[];
  failed: { to: string; error: Error }[];
};

// SendGrid's contact export: a header row, then one contact per row with the address first.
export function parseRecipients(csv: string): string[] {
  return csv
    .split(/\r?\n/)
    .slice(1)
    .map((row) => row.split(",")[0].replace(/"/g, "").trim())
    .filter((address) => address !== "");
}

// One message per recipient, so no recipient sees the others' addresses, and one refused
// address doesn't stop the rest.
export async function sendAll<T>(
  transporter: Transporter<T>,
  email: Email,
): Promise<Outcome<T>> {
  const outcome: Outcome<T> = { sent: [], failed: [] };
  for (const to of email.to) {
    try {
      const info = await transporter.sendMail({
        from: email.from,
        to,
        subject: email.subject,
        text: email.text,
      });
      outcome.sent.push({ to, info });
    } catch (error) {
      outcome.failed.push({
        to,
        error: error instanceof Error ? error : new Error(String(error)),
      });
    }
  }
  return outcome;
}
