import { login } from "@/server/posts";
import { LoginForm, loginOutcome } from "./loginOutcome";
import { FormEvent, useState } from "react";
import { useRouter } from "next/navigation";
import Link from "next/link";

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
      <div className="mb-2">if you already have an account, login:</div>
      <form autoComplete="off" onSubmit={(event) => handleLogin(event)}>
        <div className="grid grid-cols-3 gap-0">
          <span className="flex flex-col justify-center">your username:</span>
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
          <span
            className={`flex flex-col justify-center m-1 text-red-600 content-center`}
          >
            {loginValidationMsg}
          </span>
          <span className="flex flex-col justify-center">your password:</span>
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
          <span className="flex flex-col justify-center m-1 text-red-600 content-center">
            {passwordAttemptValidationMsg}
          </span>
        </div>

        <div className="flex flex-row justify-start w-8/12">
          <Link href="/login/forgot-password">forgot your password?</Link>
        </div>
        <div className="flex flex-row justify-center w-8/12">
          <input type="submit" className="w-full m-1" value="login" />
        </div>
        <span
          className={`m-1 text-${
            formState.loading ? "blue" : formState.success ? "green" : "red"
          }-600 content-center`}
        >
          {formState.loading ? "loading..." : formState.msg}
        </span>
      </form>
    </div>
  );
};
