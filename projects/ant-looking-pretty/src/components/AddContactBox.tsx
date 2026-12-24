"use client";

import { useUser } from "@/app/UserProvider";
import { ContactMethod, sendCode, submitCode } from "@/app/login/contactCode";
import { SmsConsent } from "@/components/SmsConsent";
import { Text, Title } from "@/components/Text";
import { FormEvent, useState } from "react";

type AddContactBoxProps = {
  method: ContactMethod;
  /** A contact already sent a code, still pending: the box opens at entering it. */
  pending?: string;
  onDone: () => void | Promise<void>;
};

/**
 * Adds an email or phone number to the account: a code is sent to it, and it joins the account
 * once the code is entered. Until then it's pending, for as long as the code is valid.
 */
export default function AddContactBox(props: AddContactBoxProps) {
  const { resetUser } = useUser();
  const [contact, setContact] = useState<string>(props.pending ?? "");
  const [sent, setSent] = useState<boolean>(props.pending !== undefined);
  const [otp, setOtp] = useState<string>("");
  const [msg, setMsg] = useState<{ good: boolean; text: string }>({
    good: false,
    text: "",
  });

  const noun = props.method === "email" ? "email" : "phone number";

  async function handleSend(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();

    const outcome = await sendCode(props.method, contact, false);
    if (!outcome.ok) {
      setMsg({ good: false, text: outcome.msg.toLocaleLowerCase() });
      return;
    }
    if (outcome.alreadyAdded) {
      setMsg({ good: false, text: `already on your account!` });
      return;
    }
    setMsg({ good: true, text: "sent!" });
    setSent(true);
    // The contact is pending now, and the profile lists it.
    resetUser();
  }

  async function handleSubmit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();

    const outcome = await submitCode(props.method, contact, otp);
    if (!outcome.ok) {
      setMsg({ good: false, text: outcome.msg });
      return;
    }
    setMsg({ good: true, text: `${noun} added!` });
    setOtp("");
    resetUser();
    await props.onDone();
  }

  return (
    <>
      <Title>
        add {props.method === "email" ? "an email" : "a phone number"}
      </Title>
      <div>
        <Text>
          we&apos;ll send a one-time code to it. it joins your account once you
          enter the code, within 5 minutes.
        </Text>
      </div>
      <form autoComplete="off" onSubmit={(e) => handleSend(e)}>
        <div className="grid grid-cols-1 gap-0 sm:grid-cols-[8rem_max-content_1fr]">
          <span className="flex flex-col justify-center">
            <Text>{noun}:</Text>
          </span>
          {props.pending !== undefined ? (
            <span className="m-1 flex flex-col justify-center">
              <Text>{props.pending}</Text>
            </span>
          ) : (
            <input
              className="m-1"
              type="text"
              name="contact"
              autoComplete="off"
              placeholder={
                props.method === "email"
                  ? "email@domain.com"
                  : "+1 (000) 111-2222"
              }
              value={contact}
              onChange={(e) => {
                setContact(e.target.value);
                setMsg({ good: false, text: "" });
              }}
            />
          )}
          <span className="m-1 flex flex-col content-center justify-center">
            <Text color={msg.good ? "good" : "bad"}>{msg.text}</Text>
          </span>
        </div>
        {props.method === "phone" && <SmsConsent />}
        <div className="w-8/12">
          <input
            type="submit"
            value={!sent ? "send one-time code" : "resend"}
          />
        </div>
      </form>

      {sent && (
        <form autoComplete="off" onSubmit={(e) => handleSubmit(e)}>
          <div className="grid grid-cols-1 gap-0 sm:grid-cols-[8rem_max-content_1fr]">
            <span className="flex flex-col justify-center">
              <Text>one-time code:</Text>
            </span>
            <input
              className="m-1"
              type="text"
              name="otp"
              autoComplete="off"
              value={otp}
              onChange={(e) => setOtp(e.target.value)}
            />
          </div>
          <div className="w-8/12">
            <input type="submit" value={`add ${noun}`} />
          </div>
        </form>
      )}
    </>
  );
}
