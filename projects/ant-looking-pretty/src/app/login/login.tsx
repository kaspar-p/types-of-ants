import { login } from "@/server/posts";
import { LoginForm, loginOutcome } from "./loginOutcome";
import { FormEvent, useState } from "react";
import { useRouter } from "next/navigation";
import Link from "next/link";
import { Text } from "@/components/Text";
import { FormActions, FormGrid } from "@/components/FormGrid";

export type LoginBoxProps = {
  setWeakAuth: (weakAuth: boolean) => void;
};

export const LoginBox = (props: LoginBoxProps) => {
  const [loginUnique, setLoginUnique] = useState("");
  const [loginValidationMsg, setLoginValidationMsg] = useState("");

  const [passwordAttempt, setPasswordAttempt] = useState("");
  const [passwordAttemptValidationMsg, setPasswordAttemptValidationMsg] =
    useState("");

  const { push } = useRouter();

  const [formState, setFormState] = useState<LoginForm>({
    loading: false,
    success: false,
    msg: "",
  });

  async function handleLogin(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    setFormState({ loading: true });
    const response = await login({
      method: { username: loginUnique },
      password: passwordAttempt,
    });

    const outcome = loginOutcome(response);
    setFormState(outcome.form);
    if (outcome.loggedIn) {
      setLoginUnique("");
      setLoginValidationMsg("");
      setPasswordAttempt("");
      setPasswordAttemptValidationMsg("");
      props.setWeakAuth(true);
      push("/login/two-factor");
      return;
    }
    if (outcome.usernameMsg !== undefined) {
      setLoginValidationMsg(outcome.usernameMsg);
    }
    if (outcome.passwordMsg !== undefined) {
      setPasswordAttemptValidationMsg(outcome.passwordMsg);
    }
  }

  return (
    <div>
      <div className="mb-2">
        <Text>if you already have an account, login:</Text>
      </div>
      <form autoComplete="off" onSubmit={(event) => handleLogin(event)}>
        <FormGrid>
          <span className="flex flex-col justify-center">
            <Text>your username:</Text>
          </span>
          <input
            className="m-1"
            type="text"
            name="unique"
            autoComplete="off"
            placeholder="ex. kaspar"
            value={loginUnique}
            onChange={(e) => {
              setLoginUnique(e.target.value);
              setLoginValidationMsg("");
            }}
          />
          <span className="flex flex-col justify-center m-1 content-center">
            <Text color="bad">{loginValidationMsg}</Text>
          </span>
          <span className="flex flex-col justify-center">
            <Text>your password:</Text>
          </span>
          <input
            className="m-1"
            type="password"
            name="password"
            autoComplete="off"
            value={passwordAttempt}
            onChange={(e) => {
              setPasswordAttempt(e.target.value);
              setPasswordAttemptValidationMsg("");
            }}
          />
          <span className="flex flex-col justify-center m-1 content-center">
            <Text color="bad">{passwordAttemptValidationMsg}</Text>
          </span>
        </FormGrid>

        <FormActions className="flex flex-row justify-start">
          <Link href="/login/forgot-password">
            <Text>forgot your password?</Text>
          </Link>
        </FormActions>
        <FormActions className="flex flex-row justify-center">
          <input type="submit" className="w-full m-1" value="login" />
        </FormActions>
        <span className="m-1 content-center">
          <Text
            color={
              formState.loading ? "info" : formState.success ? "good" : "bad"
            }
          >
            {formState.loading ? "loading..." : formState.msg}
          </Text>
        </span>
      </form>
    </div>
  );
};
