import { AntBanner } from "../components/AntBanner";
import { getLatestAnts, getReleasedAnts } from "../server/queries";
import { ErrorBoundary } from "@/components/UnhappyPath";
import { InputBanner } from "@/components/InputBanner";
import { AntColumns } from "@/components/AntColumns";
import { getAuth } from "@/state/user";

export default async function Home() {
  // Together, and with the header's: the page waits for ant-on-the-web once.
  const [released, latest, user] = await Promise.all([
    getReleasedAnts(),
    getLatestAnts(),
    getAuth(),
  ]);

  return (
    <ErrorBoundary isError={!released.success}>
      <InputBanner />
      <AntBanner ants={latest} />
      <AntColumns
        ants={released.success ? (await released.data).ants : []}
        canLike={user.loggedIn}
      />
    </ErrorBoundary>
  );
}
