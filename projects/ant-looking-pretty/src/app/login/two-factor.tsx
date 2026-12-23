"use client";

import { Link } from "@/components/Link";
import { useTimedText } from "@/components/useTimedText";
import { addEmail, addPhoneNumber, verificationAttempt } from "@/server/posts";
import { useRouter } from "next/navigation";
import { FormEvent, useState } from "react";
import { useUser } from "../UserProvider";
import { Option, Text } from "@/components/Text";

export type TwoFactorMethod = "email" | "phone";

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

    const res =
      option === "phone"
        ? await addPhoneNumber({ phoneNumber: key, forceSend: true })
        : await addEmail({ email: key, forceSend: true });
    switch (res.__status) {
      case 500: {
        setKeyValidationMsg("internal server error, please retry.");
        break;
      }
      case 401: {
        setKeyValidationMsg(
          `unverified ${option === "email" ? "email" : "phone number"}`,
        );
        break;
      }
      case 400: {
        setKeyValidationMsg(res.errors[0].msg);
        break;
      }
      case 409: {
        setKeyValidationMsg("already taken!");
        break;
      }
      case 200: {
        setKeySuccessMsg("sent!");
        setSent(true);
        break;
      }
      default: {
        console.log("unknown", res);
        break;
      }
    }
  }

  async function handleVerificationAttempt(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();

    const res = await verificationAttempt({
      method:
        option === "phone"
          ? { phone: { phoneNumber: key, otp } }
          : { email: { email: key, otp } },
    });

    switch (res.__status) {
      case 500: {
        setKeyValidationMsg(res.msg.toLocaleLowerCase());
        break;
      }
      case 400: {
        setKeyValidationMsg("invalid code!");
        break;
      }
      case 200: {
        setKey("");
        // Refreshing before the push is lost to it, and home would render logged out.
        push("/");
        resetUser();
        break;
      }
      default: {
        console.log("unknown", res);
        break;
      }
    }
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
        <div className="grid grid-cols-3 gap-0">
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
        </div>

        {option === "phone" && (
          <p className="mt-1">
            <Text>
              by providing your phone number, you agree to receive sms messages
              from typesofants.org for authentication purposes. message and data
              rates may apply. message frequency varies. reply stop to opt out.
              <span className="ml-2 inline-flex gap-2">
                <Link href="/terms/privacy-policy/">privacy policy</Link>
                <Link href="/terms/terms-of-service/sms/">sms terms</Link>
              </span>
            </Text>
          </p>
        )}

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
          <div className="grid grid-cols-3 gap-0">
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
          </div>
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
