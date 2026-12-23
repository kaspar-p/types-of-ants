import { ErrorBoundary } from "./UnhappyPath";
import { getVersion } from "@/server/queries";
import { SmallText } from "@/components/Text";

export const VersionNumber = async () => {
  const version = await getVersion();

  return (
    <SmallText>
      v1.
      <ErrorBoundary isError={!version.success} fallback="0000">
        {version.data}
      </ErrorBoundary>
    </SmallText>
  );
};
