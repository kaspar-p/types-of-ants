"use client";

import { ChangePasswordsBox } from "@/components/ChangePasswordsBox";
import { passwordResetCode, passwordResetSecret } from "@/server/posts";
import { useRouter } from "next/navigation";
import { FormEvent, useState } from "react";
import { useUser } from "../../UserProvider";
import { Text, Title } from "@/components/Text";

/** Text with an @ is an email, anything else a phone number. */
function isEmail(contact: string): boolean {
  return contact.includes("@");
}

export default function Page() {
  const [step, setStep] = useState<0 | 1 | 2>(0);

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
      method: isEmail(contact) ? { email: contact } : { phone: contact },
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
          isEmail(contact) ? "invalid email" : "invalid phone number",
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
      method: isEmail(contact)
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
      <div className="m-4 w-full md:w-8/12 xl:w-3/12">
        <Title>reset your password</Title>
        <div>
          <Text>
            enter the email or phone number on your account. you will receive a
            one-time code there.
          </Text>
        </div>

        <form autoComplete="off" onSubmit={(e) => handleCodeRequest(e)}>
          <div className="grid grid-cols-3 gap-0">
            <span className="flex flex-col justify-center">
              <Text>your email or phone number:</Text>
            </span>
            <input
              className="m-1"
              type="text"
              name="contact"
              autoComplete="off"
              placeholder="email@domain.com"
              value={contact}
              onChange={(e) => {
                setContact(e.target.value);
                setContactValidationMsg("");
              }}
            />
            <span className="flex flex-col justify-center m-1 content-center">
              <Text color="bad">{contactValidationMsg}</Text>
            </span>
          </div>

          <div className="w-8/12">
            <input type="submit" value="send one-time code" />
            <span className="flex flex-col justify-center m-1 content-center">
              <Text color={codeRequestValidationMsg.valid ? "good" : "bad"}>
                {codeRequestValidationMsg.msg}
              </Text>
            </span>
          </div>
        </form>

        {step >= 1 && (
          <>
            <Title>submit your one-time code</Title>
            <div>
              <Text>enter the one-time code sent to {contact}.</Text>
            </div>

            <form autoComplete="off" onSubmit={(e) => handleSecretRequest(e)}>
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
                    setSecretRequestValidationMsg({ valid: false, msg: "" });
                  }}
                />
                <span className="flex flex-col justify-center m-1 content-center" />
              </div>
              <div className="w-8/12">
                <input type="submit" value="submit one-time code" />
                <span className="flex flex-col justify-center m-1 content-center">
                  <Text
                    color={secretRequestValidationMsg.valid ? "good" : "bad"}
                  >
                    {secretRequestValidationMsg.msg}
                  </Text>
                </span>
              </div>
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
