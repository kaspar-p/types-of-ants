"use client";

import { ActionLink } from "@/components/ActionLink";
import { ContactFields } from "@/components/ContactFields";
import { useTimedText } from "@/components/useTimedText";
import type { MaskedContact } from "@/server/rpc";
import { useRouter } from "next/navigation";
import { FormEvent, useEffect, useRef, useState } from "react";
import { useUser } from "../UserProvider";
import { Text } from "@/components/Text";
import {
  CodeOutcome,
  ContactMethod,
  sendCode,
  sendPrimaryCode,
  submitCode,
  submitPrimaryCode,
} from "./contactCode";
import { FormActions, FormGrid } from "@/components/FormGrid";

export type TwoFactorMethod = ContactMethod;

/** Where the code went, in words. */
function sentToText(sentTo: MaskedContact): string {
  return sentTo.method === "email"
    ? `we emailed a one-time code to ${sentTo.masked}.`
    : `we texted a one-time code to your phone number ending in ${sentTo.lastDigits}.`;
}

/** The one-time code, and the button that checks it. */
function CodeForm(props: {
  onSubmit: (otp: string) => Promise<CodeOutcome>;
  onValid: () => void;
}) {
  const [otp, setOtp] = useState<string>("");
  const [msg, setMsg] = useState<string>("");

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();

    const outcome = await props.onSubmit(otp);
    if (!outcome.ok) {
      setMsg(outcome.msg);
      return;
    }
    setOtp("");
    props.onValid();
  }

  return (
    <form autoComplete="off" onSubmit={(event) => handleSubmit(event)}>
      <FormGrid>
        <span className="flex flex-col justify-center">
          <Text>one-time code:</Text>
        </span>
        <input
          className="m-1"
          type="text"
          name="otp"
          autoComplete="one-time-code"
          value={otp}
          onChange={(e) => {
            setOtp(e.target.value);
            setMsg("");
          }}
        />
        <span className="m-1 flex flex-col content-center justify-center">
          <Text color="bad">{msg}</Text>
        </span>
      </FormGrid>

      <FormActions className="flex flex-row">
        <input type="submit" className="m-1 w-full" value="submit" />
      </FormActions>
    </form>
  );
}

/**
 * Two-factor, after the password: the code goes to the account's primary contact unasked, and
 * only the code is asked for. The person can send it somewhere else instead, and does when the
 * account has no primary yet, like right after signing up.
 */
export const TwoFactorVerificationBox = (props: {
  /** The method chosen when choosing where to send the code. */
  method: TwoFactorMethod;
  /** Opens at choosing, as ?choice= links do, sending nothing to the primary. */
  choosing: boolean;
}) => {
  // Where the primary's code went, or null while choosing.
  const [sentTo, setSentTo] = useState<MaskedContact | null | "sending">(
    props.choosing ? null : "sending",
  );
  const [resent, setResent] = useTimedText("");
  // Why the code didn't go to the primary, shown above choosing where it goes instead.
  const [primaryMsg, setPrimaryMsg] = useState<string>("");

  const [option, setOption] = useState<TwoFactorMethod>(props.method);
  const [key, setKey] = useState<string>("");
  const [keyValidationMsg, setKeyValidationMsg] = useTimedText("");
  const [keySuccessMsg, setKeySuccessMsg] = useTimedText("");
  const [sent, setSent] = useState<boolean>(false);

  const { resetUser } = useUser();
  const { push } = useRouter();

  // Development runs effects twice, and a second code would cancel the first.
  const askedPrimary = useRef(false);
  useEffect(() => {
    if (props.choosing || askedPrimary.current) return;
    askedPrimary.current = true;
    sendPrimaryCode().then((outcome) => {
      if ("msg" in outcome) {
        setPrimaryMsg(
          `we couldn't send a code to your primary contact: ${outcome.msg}`,
        );
        setSentTo(null);
        return;
      }
      setSentTo(outcome.sentTo);
    });
  }, [props.choosing]);

  function loggedIn() {
    // Refreshing before the push is lost to it, and home would render logged out.
    push("/");
    resetUser();
  }

  async function handleSend(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();

    const outcome = await sendCode(option, key, true);
    if (!outcome.ok) {
      setKeyValidationMsg(outcome.msg);
      return;
    }
    setKeySuccessMsg("sent!");
    setSent(true);
  }

  if (sentTo === "sending") {
    return (
      <div className="mb-2">
        <Text color="info">sending your one-time code...</Text>
      </div>
    );
  }

  if (sentTo !== null) {
    return (
      <div>
        <div className="mb-2">
          <Text>{`${sentToText(sentTo)} enter it below to finish logging in.`}</Text>
        </div>
        <CodeForm onSubmit={submitPrimaryCode} onValid={loggedIn} />
        <div className="m-1 flex flex-row flex-wrap gap-x-4">
          <ActionLink
            label="send a new code"
            onClick={async () => {
              const again = await sendPrimaryCode();
              setResent("msg" in again ? again.msg : "sent!");
            }}
          />
          <ActionLink
            label="send it somewhere else?"
            onClick={() => setSentTo(null)}
          />
          <Text color={resent === "sent!" ? "good" : "bad"}>{resent}</Text>
        </div>
      </div>
    );
  }

  return (
    <div>
      {primaryMsg && (
        <div className="mb-2">
          <Text color="bad">{primaryMsg}</Text>
        </div>
      )}
      <div className="mb-2">
        <Text>
          enter your preferred two-factor authentication message. you will
          receive an SMS text message or email with a one-time code.
        </Text>
      </div>
      <form autoComplete="off" onSubmit={(event) => handleSend(event)}>
        <ContactFields
          method={option}
          onMethod={setOption}
          contact={key}
          onContact={(contact) => {
            setKey(contact);
            setKeyValidationMsg("");
          }}
          msg={
            <Text color={keyValidationMsg ? "bad" : "good"}>
              {keyValidationMsg || keySuccessMsg}
            </Text>
          }
        />

        <FormActions className="flex flex-row">
          <input
            type="submit"
            className="m-1 w-full"
            value={!sent ? "send one-time code" : "resend"}
          />
        </FormActions>
      </form>

      {sent && (
        <CodeForm
          onSubmit={(otp) => submitCode(option, key, otp)}
          onValid={loggedIn}
        />
      )}
    </div>
  );
};
