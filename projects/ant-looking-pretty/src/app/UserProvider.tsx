"use client";

import { useRouter } from "next/navigation";
import { createContext, use, useContext } from "react";
import { PropsWithChildren } from "react";
import type { PrimaryContact } from "@/server/queries";

export const useUser = (): {
  user: TUserContext;
  resetUser: () => void;
} => {
  const user = useContext(UserContext);
  if (!user) throw new Error("UserContext not initialized");

  return {
    user: use(user.user),
    resetUser: user.resetUser,
  };
};

export type User = {
  userId: string;
  username: string;
  phoneNumbers: string[];
  emails: string[];
  primaryContact: PrimaryContact;
  /** Contacts sent a code that isn't entered yet, for as long as the code is valid. */
  pendingEmails: string[];
  pendingPhoneNumbers: string[];
  joined: Date;
};

export type TUserContext = { loggedIn: false } | { loggedIn: true; user: User };

export const UserContext = createContext<
  undefined | { user: Promise<TUserContext>; resetUser: () => void }
>(undefined);

export function UserProvider(
  props: PropsWithChildren<{ user: Promise<TUserContext> }>,
) {
  // Renders the page again on the server, which reads the user anew: no server action, whose
  // name a deploy would change under an open tab.
  const { refresh } = useRouter();
  return (
    <UserContext.Provider value={{ user: props.user, resetUser: refresh }}>
      {props.children}
    </UserContext.Provider>
  );
}
