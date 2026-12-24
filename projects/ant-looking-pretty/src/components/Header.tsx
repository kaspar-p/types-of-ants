import { getTotalAnts, getVersion } from "@/server/queries";
import { Link } from "./Link";
import { Button } from "./Button";
import { LogoutButton } from "./LogoutButton";
import { VersionNumber } from "./VersionNumber";
import { AntsDiscoveredToDate } from "./AntsDiscoveredToDate";
import { getAuth } from "@/state/user";
import { Heading, SiteTitle, Text } from "./Text";

export async function Header() {
  // Started together, and the version and total below share these requests.
  const [user] = await Promise.all([getAuth(), getTotalAnts(), getVersion()]);

  return (
    <>
      <div className="p-5">
        <div className="flex flex-row align-center justify-center">
          <SiteTitle className="mb-0 pb-5">
            types of ants <VersionNumber />
          </SiteTitle>
        </div>

        <Heading className="text-center m-0">
          ants discovered to date: <AntsDiscoveredToDate />
        </Heading>

        <div className="flex flex-col gap-y-2 py-4 max-w-md mx-auto">
          <div className="text-center flex flex-row flex-wrap gap-2 align-center justify-center">
            {!user.loggedIn && (
              <Button path="/login">
                <Text>log in / signup</Text>
              </Button>
            )}
            <Button path="/">
              <Text>home</Text>
            </Button>
            {user.loggedIn && (
              <>
                <Button path="/profile">
                  <Text>profile</Text>
                </Button>
                <Button path="/feed">
                  <Text>feed</Text>
                </Button>
              </>
            )}

            <Button path="/blog">
              <Text>blog</Text>
            </Button>

            {user.loggedIn && (
              <LogoutButton>
                <Text>logout</Text>
              </LogoutButton>
            )}
          </div>

          <div className="text-center flex flex-row flex-wrap gap-2 align-center justify-center">
            <Link href="https://twitter.com/typesofants">
              <button className="cursor-pointer">
                <Text>twitter @typesofants</Text>
              </button>
            </Link>
            <Link href="https://github.com/kaspar-p/types-of-ants">
              <button id="github-link" className="cursor-pointer">
                <Text>ant who wants to read the code</Text>
              </button>
            </Link>
          </div>
        </div>
      </div>
    </>
  );
}
