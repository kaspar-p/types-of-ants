"use client";

import { PropsWithChildren } from "react";
import { TUserContext, UserProvider } from "@/app/UserProvider";

export const Providers = (
  props: PropsWithChildren<{
    user: Promise<TUserContext>;
  }>,
) => {
  return <UserProvider user={props.user}>{props.children}</UserProvider>;
};
