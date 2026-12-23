"use client";

import { ChangePasswordsBox } from "@/components/ChangePasswordsBox";
import ChangeUsernameBox from "@/components/ChangeUsernameBox";
import { InputBanner } from "@/components/InputBanner";
import { ErrorBoundary, LoadingBoundary } from "@/components/UnhappyPath";
import Link from "next/link";
import { useState } from "react";
import { useUser } from "../UserProvider";
import { Code, Heading, Text } from "@/components/Text";

const formatPhoneNumber = (p: string): string => {
  const r = /^\+(\d)(\d{3})(\d{3})(\d{4})$/;
  const matches = r.exec(p);
  if (!matches) return p;
  return `+${matches[1]} (${matches[2]}) ${matches[3]}-${matches[4]}`;
};

export default function ProfilePage() {
  const { user } = useUser();

  const [changingPassword, setChangingPassword] = useState<boolean>(false);
  const [changingUsername, setChangingUsername] = useState<boolean>(false);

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
              <div className="flex flex-col md:w-12 xl:w-3/12">
                <div>
                  <span className="min-w-min m-1">
                    <Text>username: {user.user.username}</Text>
                  </span>
                  <a
                    href="javascript:void"
                    className="min-w-min m-1 ml-1"
                    onClick={(e) => {
                      e.preventDefault();
                      setChangingUsername((s) => !s);
                    }}
                  >
                    <Text>change?</Text>
                  </a>
                </div>

                <span className="min-w-min m-1">
                  <Text>
                    id: <Code>{user.user.userId}</Code>
                  </Text>
                </span>

                <span className="min-w-min m-1 flex flex-row gap-x-2">
                  {user.user.emails.length > 0 ? (
                    <>
                      <Text>
                        email{user.user.emails.length > 1 ? "s" : ""}:
                      </Text>
                      <span className="flex flex-col gap-y-1">
                        {user.user.emails.map((email) => (
                          <Text key={email}>{email}</Text>
                        ))}
                      </span>
                    </>
                  ) : (
                    <Text>emails: none!</Text>
                  )}
                </span>

                <span className="min-w-min m-1 flex flex-row gap-x-2">
                  {user.user.phoneNumbers.length > 0 ? (
                    <>
                      <Text>
                        phone number
                        {user.user.phoneNumbers.length > 1 ? "s" : ""}:
                      </Text>
                      <span className="flex flex-col gap-y-1">
                        {user.user.phoneNumbers.map((p) => (
                          <Text key={p}>{formatPhoneNumber(p)}</Text>
                        ))}
                      </span>
                    </>
                  ) : (
                    <Text>phone numbers: none!</Text>
                  )}
                </span>

                <span className="min-w-min m-1">
                  <Text>created: {user.user.joined.toLocaleString()}</Text>
                </span>

                <button
                  className="min-w-min m-1"
                  onClick={() => setChangingPassword((s) => !s)}
                >
                  <Text>change password?</Text>
                </button>
                {changingPassword && (
                  <ChangePasswordsBox
                    secret={""}
                    onValid={() => {
                      setTimeout(() => setChangingPassword(false), 3000);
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
