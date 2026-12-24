"use client";

import { SmsConsent } from "@/components/SmsConsent";
import { useTimedText } from "@/components/useTimedText";
import { useRouter } from "next/navigation";
import { FormEvent, useState } from "react";
import { useUser } from "../UserProvider";
import { Option, Text } from "@/components/Text";
import { ContactMethod, sendCode, submitCode } from "./contactCode";
import { FormGrid } from "@/components/FormGrid";

export type TwoFactorMethod = ContactMethod;

export const TwoFactorVerificationBox = (props: {
  /** The method chosen when the form opens. */
  method: TwoFactorMethod;
}) => {
  const [option, setOption] = useState<TwoFactorMethod>(props.method);
  const [key, setKey] = useState<string>("");
  const [keyValidationMsg, setKeyValidationMsg] = useTimedText("");
  const [keySuccessMsg, setKeySuccessMsg] = useTimedText("");
  const [sent, setSent] = useState<boolean>(false);
  const [otp, setOtp] = useState<string>("");

  const { resetUser } = useUser();
  const { push } = useRouter();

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

  async function handleVerificationAttempt(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();

    const outcome = await submitCode(option, key, otp);
    if (!outcome.ok) {
      setKeyValidationMsg(outcome.msg);
      return;
    }
    setKey("");
    // Refreshing before the push is lost to it, and home would render logged out.
    push("/");
    resetUser();
  }

  return (
    <div>
      <div className="mb-2">
        <Text>
          enter your preferred two-factor authentication message. you will
          receive an SMS text message or email with a one-time code.
        </Text>
      </div>
      <form autoComplete="off" onSubmit={(event) => handleSend(event)}>
        <FormGrid>
          <select
            name="method"
            defaultValue={props.method}
            onChange={(e) => setOption(e.target.value as TwoFactorMethod)}
          >
            <Option value="email">email</Option>
            <Option value="phone">phone</Option>
          </select>

          <input
            className="m-1"
            type="text"
            name="key"
            autoComplete="off"
            placeholder={
              option === "email" ? "email@domain.com" : "+1 (000) 111-2222"
            }
            value={key}
            onChange={(e) => {
              setKey(e.target.value);
              setKeyValidationMsg("");
            }}
          />
          <span className="flex flex-col justify-center m-1 content-center">
            <Text color={keyValidationMsg ? "bad" : "good"}>
              {keyValidationMsg || keySuccessMsg}
            </Text>
          </span>
        </FormGrid>

        {option === "phone" && <SmsConsent />}

        <div className="flex flex-row w-8/12">
          <input
            type="submit"
            className="w-full m-1"
            value={!sent ? "send one-time code" : "resend"}
          />
        </div>
      </form>

      {sent && (
        <form
          autoComplete="off"
          onSubmit={(event) => handleVerificationAttempt(event)}
        >
          <FormGrid>
            <span className="flex flex-col justify-center">
              <Text>one-time code:</Text>
            </span>
            <input
              className="m-1"
              type="text"
              name="otp"
              autoComplete="off"
              placeholder=""
              value={otp}
              onChange={(e) => {
                setOtp(e.target.value);
              }}
            />
          </FormGrid>
          <span className="flex flex-col justify-center m-1 content-center">
            <Text color="bad">{keyValidationMsg}</Text>
          </span>

          <div className="flex flex-row w-8/12">
            <input type="submit" className="w-full m-1" value="submit" />
          </div>
        </form>
      )}
    </div>
  );
};
