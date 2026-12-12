"use client";

import { PropsWithChildren } from "react";
import { TUserContext, UserProvider } from "@/app/UserProvider";

export const Providers = (
  props: PropsWithChildren<{
    user: Promise<TUserContext>;
    resetUser: () => void;
  }>,
) => {
  return (
    <UserProvider user={props.user} resetUser={props.resetUser}>
      {props.children}
    </UserProvider>
  );
};
