import { TUserContext } from "@/app/UserProvider";
import { getUser, getUserSchema } from "@/server/queries";
import { cache } from "react";
import { log } from "@/server/log";

export const getAuth = cache(async (): Promise<TUserContext> => {
  const u = await getUser();
  if (u.ok) {
    const res: unknown = await u.json();
    const user = getUserSchema.transformer(getUserSchema.schema.parse(res));
    return { loggedIn: true, user: user.user };
  }
  log.debug("ant_looking_pretty::user", "no user");
  return { loggedIn: false };
});
