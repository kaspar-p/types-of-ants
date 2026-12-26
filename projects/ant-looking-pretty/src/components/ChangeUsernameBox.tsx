"use client";

import { useUser } from "@/app/UserProvider";
import { changeUsername } from "@/server/posts";
import { NOT_LOGGED_IN } from "@/server/rpc";
import { FormEvent, useState } from "react";
import { Text, Title } from "@/components/Text";
import { FormActions, FormGrid } from "@/components/FormGrid";

type ChangeUsernameBoxProps = {
  onSuccess: () => void | Promise<void>;
};

export default function ChangeUsernameBox(props: ChangeUsernameBoxProps) {
  const { resetUser } = useUser();
  const [username, setUsername] = useState<string>("");
  const [usernameValidationMsg, setUsernameValidationMsg] = useState<{
    valid: boolean;
    msg: string;
  }>({ valid: false, msg: "" });

  async function handleNewUsername(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();

    const res = await changeUsername({ username });
    switch (res.__status) {
      case 500: {
        setUsernameValidationMsg({
          valid: false,
          msg: "something went wrong, please retry",
        });

        break;
      }

      case 409: {
        setUsernameValidationMsg({
          valid: false,
          msg: "username already taken!",
        });
        break;
      }

      case 400: {
        setUsernameValidationMsg({
          valid: false,
          msg: res.errors[0].msg.toLocaleLowerCase(),
        });

        break;
      }

      case 401: {
        setUsernameValidationMsg({
          valid: false,
          msg:
            res.__type === "NotLoggedIn"
              ? NOT_LOGGED_IN
              : "something went wrong, please retry",
        });

        break;
      }

      case 200: {
        setUsernameValidationMsg({ valid: true, msg: "username changed!" });
        setUsername("");

        resetUser();

        await props.onSuccess();
      }
    }
  }

  return (
    <>
      <Title>enter new username</Title>
      <div>
        <Text>change the username of your account</Text>
      </div>
      <form autoComplete="off" onSubmit={(e) => handleNewUsername(e)}>
        <FormGrid>
          <span className="flex flex-col justify-center">
            <Text>username:</Text>
          </span>
          <input
            className="m-1"
            type="text"
            name="username"
            autoComplete="off"
            placeholder=""
            value={username}
            onChange={(e) => {
              setUsername(e.target.value);
              setUsernameValidationMsg({ valid: false, msg: "" });
            }}
          />
          <span className="flex flex-col justify-center m-1 content-center" />
        </FormGrid>
        <FormActions>
          <input type="submit" value="change username" />
          <span className="flex flex-col justify-center m-1 content-center">
            <Text color={usernameValidationMsg.valid ? "good" : "bad"}>
              {usernameValidationMsg.msg}
            </Text>
          </span>
        </FormActions>
      </form>
    </>
  );
}
