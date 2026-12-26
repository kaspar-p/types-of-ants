"use client";

import { ChangePasswordsBox } from "@/components/ChangePasswordsBox";
import { passwordResetCode, passwordResetSecret } from "@/server/posts";
import { useRouter } from "next/navigation";
import { FormEvent, useState } from "react";
import { useUser } from "../../UserProvider";
import { Text, Title } from "@/components/Text";
import { FormActions, FormGrid } from "@/components/FormGrid";
import { ContactFields } from "@/components/ContactFields";
import { ContactMethod } from "../contactCode";

export default function Page() {
  const [step, setStep] = useState<0 | 1 | 2>(0);

  const [method, setMethod] = useState<ContactMethod>("email");
  const [contact, setContact] = useState("");
  const [contactValidationMsg, setContactValidationMsg] = useState("");
  const [codeRequestValidationMsg, setCodeRequestValidationMsg] = useState<{
    valid: boolean;
    msg: string;
  }>({ valid: false, msg: "" });

  const [otp, setOtp] = useState("");
  const [secretRequestValidationMsg, setSecretRequestValidationMsg] = useState<{
    valid: boolean;
    msg: string;
  }>({ valid: false, msg: "" });

  const [secret, setSecret] = useState("");

  const { resetUser } = useUser();
  const { push } = useRouter();

  async function handleCodeRequest(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();

    const res = await passwordResetCode({
      method: method === "email" ? { email: contact } : { phone: contact },
    });
    switch (res.__status) {
      case 200: {
        setCodeRequestValidationMsg({
          valid: true,
          msg: "one-time code sent!",
        });
        setStep(1);
        break;
      }
      case 400: {
        setContactValidationMsg(
          method === "email" ? "invalid email" : "invalid phone number",
        );
        break;
      }
      default: {
        setCodeRequestValidationMsg({
          valid: false,
          msg: "something went wrong, please retry",
        });
        break;
      }
    }
  }

  async function handleSecretRequest(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();

    const res = await passwordResetSecret({
      method:
        method === "email"
          ? { email: { email: contact, otp } }
          : { phone: { phoneNumber: contact, otp } },
    });
    switch (res.__status) {
      case 200: {
        setSecret(res.secret);
        setSecretRequestValidationMsg({
          valid: true,
          msg: "one-time code valid!",
        });
        setStep(2);
        break;
      }
      case 400: {
        setSecretRequestValidationMsg({ valid: false, msg: "invalid code." });
        break;
      }
      default: {
        setSecretRequestValidationMsg({
          valid: false,
          msg: "something went wrong, please retry",
        });
        break;
      }
    }
  }

  return (
    <div className="h-full w-full flex flex-col md:flex-row justify-center">
      <div className="m-4 md:w-8/12 xl:w-3/12">
        <Title>reset your password</Title>
        <div className="mb-2">
          <Text>
            choose an email or phone number on your account. we&apos;ll send a
            one-time code there.
          </Text>
        </div>

        <form autoComplete="off" onSubmit={(e) => handleCodeRequest(e)}>
          <ContactFields
            method={method}
            onMethod={(m) => {
              setMethod(m);
              setContactValidationMsg("");
            }}
            contact={contact}
            onContact={(c) => {
              setContact(c);
              setContactValidationMsg("");
            }}
            msg={<Text color="bad">{contactValidationMsg}</Text>}
          />

          <FormActions className="flex flex-row">
            <input
              type="submit"
              className="m-1 w-full"
              value="send one-time code"
            />
          </FormActions>
          <span className="m-1 content-center">
            <Text color={codeRequestValidationMsg.valid ? "good" : "bad"}>
              {codeRequestValidationMsg.msg}
            </Text>
          </span>
        </form>

        {step >= 1 && (
          <>
            <Title>submit your one-time code</Title>
            <div className="mb-2">
              <Text>enter the one-time code sent to {contact}.</Text>
            </div>

            <form autoComplete="off" onSubmit={(e) => handleSecretRequest(e)}>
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
                    setSecretRequestValidationMsg({ valid: false, msg: "" });
                  }}
                />
                <span className="flex flex-col justify-center m-1 content-center" />
              </FormGrid>
              <FormActions className="flex flex-row">
                <input
                  type="submit"
                  className="m-1 w-full"
                  value="submit one-time code"
                />
              </FormActions>
              <span className="m-1 content-center">
                <Text color={secretRequestValidationMsg.valid ? "good" : "bad"}>
                  {secretRequestValidationMsg.msg}
                </Text>
              </span>
            </form>
          </>
        )}

        {step >= 2 && (
          <ChangePasswordsBox
            secret={secret}
            onValid={() => {
              // Setting the new password logged the user in.
              push("/");
              resetUser();
            }}
          />
        )}
      </div>
    </div>
  );
}
