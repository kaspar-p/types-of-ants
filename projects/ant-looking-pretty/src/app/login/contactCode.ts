import {
  addEmail,
  addPhoneNumber,
  twoFactorCode,
  verificationAttempt,
} from "@/server/posts";
import { NOT_LOGGED_IN, type MaskedContact } from "@/server/rpc";

export type ContactMethod = "email" | "phone";

/** An example of the contact, the input's placeholder. A phone number's +1 is optional. */
export const contactPlaceholder: Record<ContactMethod, string> = {
  email: "email@domain.com",
  phone: "(000) 111-2222",
};

/** What became of a request, and the message the form shows for it. */
export type CodeOutcome =
  { ok: true; alreadyAdded: boolean } | { ok: false; msg: string };

/**
 * Sends a one-time code to the contact. `forceSend` sends one even when the contact is already on
 * the account, as two-factor at login does.
 */
export async function sendCode(
  method: ContactMethod,
  contact: string,
  forceSend: boolean,
): Promise<CodeOutcome> {
  const res =
    method === "phone"
      ? await addPhoneNumber({ phoneNumber: contact, forceSend })
      : await addEmail({ email: contact, forceSend });
  switch (res.__status) {
    case 200:
      return { ok: true, alreadyAdded: res.resolution === "alreadyAdded" };
    case 401:
      if (res.__type === "NotLoggedIn")
        return { ok: false, msg: NOT_LOGGED_IN };
      return {
        ok: false,
        msg: `unverified ${method === "email" ? "email" : "phone number"}`,
      };
    case 400:
      return { ok: false, msg: res.errors[0].msg };
    case 409:
      return { ok: false, msg: "already taken!" };
    case 500:
      return { ok: false, msg: "internal server error, please retry." };
    default:
      console.log("unknown", res);
      return { ok: false, msg: "something went wrong, please retry." };
  }
}

/** Checks the code sent to the contact, which then joins the account. */
export async function submitCode(
  method: ContactMethod,
  contact: string,
  otp: string,
): Promise<CodeOutcome> {
  return verificationOutcome(
    await verificationAttempt({
      method:
        method === "phone"
          ? { phone: { phoneNumber: contact, otp } }
          : { email: { email: contact, otp } },
    }),
  );
}

/** Checks the code sendPrimaryCode sent. */
export async function submitPrimaryCode(otp: string): Promise<CodeOutcome> {
  return verificationOutcome(
    await verificationAttempt({ method: { primary: { otp } } }),
  );
}

function verificationOutcome(
  res: Awaited<ReturnType<typeof verificationAttempt>>,
): CodeOutcome {
  switch (res.__status) {
    case 200:
      return { ok: true, alreadyAdded: false };
    case 400:
      return { ok: false, msg: "invalid code!" };
    case 500:
      return { ok: false, msg: res.msg.toLocaleLowerCase() };
    default:
      console.log("unknown", res);
      return { ok: false, msg: "something went wrong, please retry." };
  }
}

/** What became of sending a code to the primary contact. */
export type PrimaryCodeOutcome =
  /** Sent, and where to. */
  | { sentTo: MaskedContact }
  /** Nothing to send to: the account has no primary, or this isn't a login. */
  | { sentTo: null }
  /** The primary couldn't be sent to, and why. */
  | { msg: string };

/** Sends a two-factor code to the account's primary contact. */
export async function sendPrimaryCode(): Promise<PrimaryCodeOutcome> {
  const res = await twoFactorCode();
  switch (res.__status) {
    case 200:
      return { sentTo: res.sentTo };
    case 401:
      return { sentTo: null };
    case 400:
      return { msg: res.errors[0].msg.toLocaleLowerCase() };
    default:
      return { msg: "something went wrong, please retry." };
  }
}
