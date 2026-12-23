"use client";

import { useEffect, useState } from "react";
import { SignupBox } from "./signup";
import { LoginBox } from "./login";
import { useRouter } from "next/navigation";
import { useUser } from "@/app/UserProvider";
import { Title } from "@/components/Text";

export default function LoginPage() {
  const { user } = useUser();
  const { push } = useRouter();

  const [, setWeakAuth] = useState(false);

  useEffect(() => {
    if (user.loggedIn) {
      push("/");
    }
  });

  return (
    <div className="h-full w-full flex flex-col md:flex-row justify-center">
      <>
        <div className="m-4 w-full md:w-8/12 xl:w-3/12">
          <Title>login</Title>
          <LoginBox setWeakAuth={setWeakAuth} />
        </div>
        <div className="m-4 w-full md:w-8/12 xl:w-3/12">
          <Title>signup</Title>
          <SignupBox setWeakAuth={setWeakAuth} />
        </div>
      </>
    </div>
  );
}
