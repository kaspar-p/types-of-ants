import { password } from "@/server/posts";
import { useState, FormEvent } from "react";
import { Text, Title } from "@/components/Text";
import { FormActions, FormGrid } from "@/components/FormGrid";

export type ChangePasswordsBoxProps = {
  secret: string;
  onValid: () => void;
};

export function ChangePasswordsBox(props: ChangePasswordsBoxProps) {
  const [password1, setPassword1] = useState("");
  const [password2, setPassword2] = useState("");
  const [passwordValidationMsg, setPasswordValidationMsg] = useState<{
    valid: boolean;
    msg: string;
  }>({ valid: false, msg: "" });

  async function handleNewPasswords(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();

    const res = await password({ secret: props.secret, password1, password2 });

    switch (res.__status) {
      case 400: {
        setPasswordValidationMsg({
          valid: false,
          msg: res.errors[0].msg.toLocaleLowerCase(),
        });

        break;
      }
      case 200: {
        setPasswordValidationMsg({ valid: true, msg: "password changed!" });
        setPassword1("");
        setPassword2("");
        props.onValid();
        break;
      }
    }
  }

  return (
    <>
      <Title>enter new password</Title>
      <div>
        <Text>change the password for your account</Text>
      </div>

      <form autoComplete="off" onSubmit={(e) => handleNewPasswords(e)}>
        <FormGrid>
          <span className="flex flex-col justify-center">
            <Text>password:</Text>
          </span>
          <input
            className="m-1"
            type="password"
            name="password1"
            autoComplete="off"
            placeholder=""
            value={password1}
            onChange={(e) => {
              setPassword1(e.target.value);
              setPasswordValidationMsg({ valid: false, msg: "" });
            }}
          />
          <span className="flex flex-col justify-center m-1 content-center" />

          <span className="flex flex-col justify-center">
            <Text>repeat password:</Text>
          </span>
          <input
            className="m-1"
            type="password"
            name="password2"
            autoComplete="off"
            placeholder=""
            value={password2}
            onChange={(e) => {
              setPassword2(e.target.value);
              setPasswordValidationMsg({ valid: false, msg: "" });
            }}
          />
          <span className="flex flex-col justify-center m-1 content-center" />
        </FormGrid>
        <FormActions>
          <input type="submit" value="change password" />
          <span className="flex flex-col justify-center m-1 content-center">
            <Text color={passwordValidationMsg.valid ? "good" : "bad"}>
              {passwordValidationMsg.msg}
            </Text>
          </span>
        </FormActions>
      </form>
    </>
  );
}
