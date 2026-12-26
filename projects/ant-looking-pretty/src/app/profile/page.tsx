"use client";

import AddContactBox from "@/components/AddContactBox";
import { ChangePasswordsBox } from "@/components/ChangePasswordsBox";
import ChangeUsernameBox from "@/components/ChangeUsernameBox";
import { ActionLink } from "@/components/ActionLink";
import { InputBanner } from "@/components/InputBanner";
import { ErrorBoundary, LoadingBoundary } from "@/components/UnhappyPath";
import Link from "next/link";
import { PropsWithChildren, useState } from "react";
import { useUser } from "../UserProvider";
import { Code, Heading, Text } from "@/components/Text";
import { ContactMethod } from "../login/contactCode";
import type { PrimaryContact } from "@/server/queries";
import { primaryContact, removeContact } from "@/server/posts";
import { NOT_LOGGED_IN } from "@/server/rpc";

const formatPhoneNumber = (p: string): string => {
  const r = /^\+(\d)(\d{3})(\d{3})(\d{4})$/;
  const matches = r.exec(p);
  if (!matches) return p;
  return `+${matches[1]} (${matches[2]}) ${matches[3]}-${matches[4]}`;
};

/**
 * What a row of the profile is, beside it, or on a phone, too narrow for the two side by side,
 * above it and apart from the row before.
 */
function Label(props: PropsWithChildren) {
  return <span className="mt-2 first:mt-0 sm:mt-0">{props.children}</span>;
}

/**
 * One kind of contact on the account: each one with a link to remove it and to make it primary,
 * or saying it is, the primary first; then each pending one with a link to enter its code; and a
 * link to add another. Its label and its contacts are two cells of the profile's grid, so every
 * kind's contacts start where the others' do.
 */
function ContactList(props: {
  method: ContactMethod;
  contacts: string[];
  /** The account's primary contact, when it's one of these. */
  primary: string | undefined;
  pending: string[];
  /** Whether a contact can be removed: the account keeps at least one. */
  removable: boolean;
  format: (contact: string) => string;
  onAdd: (pending?: string) => void;
}) {
  const { resetUser } = useUser();
  const [msg, setMsg] = useState<string>("");

  const singular = props.method === "email" ? "email" : "phone number";
  const plural = props.method === "email" ? "emails" : "phone numbers";
  const count = props.contacts.length + props.pending.length;

  const methodOf = (contact: string) =>
    props.method === "email" ? { email: contact } : { phone: contact };

  async function remove(contact: string) {
    answered(await removeContact({ method: methodOf(contact) }));
  }

  async function makePrimary(contact: string) {
    answered(await primaryContact({ method: methodOf(contact) }));
  }

  function answered(
    res:
      | Awaited<ReturnType<typeof removeContact>>
      | Awaited<ReturnType<typeof primaryContact>>,
  ) {
    switch (res.__status) {
      case 200: {
        setMsg("");
        resetUser();
        break;
      }
      case 400: {
        setMsg(res.errors[0].msg.toLocaleLowerCase());
        break;
      }
      case 401: {
        setMsg(
          res.__type === "NotLoggedIn"
            ? NOT_LOGGED_IN
            : "something went wrong, please retry",
        );
        break;
      }
      default: {
        setMsg("something went wrong, please retry");
        break;
      }
    }
  }

  return (
    <>
      <Label>
        <Text>{`${count === 1 ? singular : plural}:`}</Text>
      </Label>
      <span className="flex flex-col gap-y-1">
        {count === 0 && <Text>none!</Text>}
        {primaryFirst(props.contacts, props.primary).map((c) => (
          <span key={c} className="flex flex-row flex-wrap gap-x-2">
            <Text>{props.format(c)}</Text>
            {c === props.primary ? (
              <span title="where your login codes go">
                <Text>(primary)</Text>
              </span>
            ) : (
              <ActionLink label="make primary" onClick={() => makePrimary(c)} />
            )}
            {props.removable && (
              <ActionLink label="remove" onClick={() => remove(c)} />
            )}
          </span>
        ))}
        {props.pending.map((c) => (
          <span key={c} className="flex flex-row flex-wrap gap-x-2">
            <Text>{props.format(c)}</Text>
            <Text>(pending)</Text>
            <ActionLink label="enter code" onClick={() => props.onAdd(c)} />
          </span>
        ))}
        <ActionLink label="add?" onClick={() => props.onAdd()} />
        {msg && <Text color="bad">{msg}</Text>}
      </span>
    </>
  );
}

/** The contacts with the primary first, when it's one of them, and the rest as they were. */
function primaryFirst(contacts: string[], primary: string | undefined) {
  if (primary === undefined || !contacts.includes(primary)) return contacts;
  return [primary, ...contacts.filter((c) => c !== primary)];
}

/** The primary contact, when it's an email or a phone number as `method` says. */
function primaryOf(
  primary: PrimaryContact,
  method: ContactMethod,
): string | undefined {
  if (primary === null) return undefined;
  if (method === "email") return "email" in primary ? primary.email : undefined;
  return "phone" in primary ? primary.phone : undefined;
}

export default function ProfilePage() {
  const { user } = useUser();

  const [changingPassword, setChangingPassword] = useState<boolean>(false);
  const [changingUsername, setChangingUsername] = useState<boolean>(false);
  const [adding, setAdding] = useState<{
    method: ContactMethod;
    pending?: string;
  } | null>(null);

  return (
    <ErrorBoundary isError={false}>
      <LoadingBoundary isLoading={false}>
        <div>
          <InputBanner />

          <div className="m-3">
            {!user.loggedIn ? (
              <Heading>
                seems like you aren&apos;t logged in:{" "}
                <Link href={"/login"}>/login</Link>
              </Heading>
            ) : (
              <div className="flex w-fit flex-col">
                <div className="m-1 grid grid-cols-1 items-baseline gap-x-2 gap-y-1 sm:grid-cols-[max-content_auto] sm:gap-y-2">
                  <Label>
                    <Text>username:</Text>
                  </Label>
                  <span className="flex flex-row gap-x-2">
                    <Text>{user.user.username}</Text>
                    <ActionLink
                      label="change?"
                      onClick={() => setChangingUsername((s) => !s)}
                    />
                  </span>

                  <Label>
                    <Text>id:</Text>
                  </Label>
                  <Text>
                    <Code>{user.user.userId}</Code>
                  </Text>

                  {(["email", "phone"] as const).map((method) => (
                    <ContactList
                      key={method}
                      method={method}
                      contacts={
                        method === "email"
                          ? user.user.emails
                          : user.user.phoneNumbers
                      }
                      primary={primaryOf(user.user.primaryContact, method)}
                      pending={
                        method === "email"
                          ? user.user.pendingEmails
                          : user.user.pendingPhoneNumbers
                      }
                      removable={
                        user.user.emails.length +
                          user.user.phoneNumbers.length >
                        1
                      }
                      format={method === "email" ? (e) => e : formatPhoneNumber}
                      onAdd={(pending) =>
                        // The link that opened the box closes it, like "change?".
                        setAdding((a) =>
                          a?.method === method && a.pending === pending
                            ? null
                            : { method, pending },
                        )
                      }
                    />
                  ))}

                  <Label>
                    <Text>created:</Text>
                  </Label>
                  <Text>{user.user.joined.toLocaleString()}</Text>
                </div>

                <button
                  className="min-w-min m-1"
                  onClick={() => setChangingPassword((s) => !s)}
                >
                  <Text>change password?</Text>
                </button>
              </div>
            )}
            {/* Under the profile and apart from it: a box's text, like the sms terms, would
                otherwise widen it to the page. */}
            {user.loggedIn && (
              <div className="flex max-w-sm flex-col">
                {changingPassword && (
                  <ChangePasswordsBox
                    secret={""}
                    onValid={() => {
                      setTimeout(() => setChangingPassword(false), 3000);
                    }}
                  />
                )}
                {adding && (
                  <AddContactBox
                    key={`${adding.method}-${adding.pending ?? ""}`}
                    method={adding.method}
                    pending={adding.pending}
                    onDone={() => {
                      setTimeout(() => setAdding(null), 3000);
                    }}
                  />
                )}
                {changingUsername && (
                  <ChangeUsernameBox
                    onSuccess={async () => {
                      setTimeout(() => setChangingUsername(false), 3000);
                    }}
                  />
                )}
              </div>
            )}
          </div>
        </div>
      </LoadingBoundary>
    </ErrorBoundary>
  );
}
