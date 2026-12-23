import { ErrorBoundary } from "./UnhappyPath";
import { getTotalAnts } from "@/server/queries";
import { Text } from "@/components/Text";

export async function AntsDiscoveredToDate() {
  const totalAnts = await getTotalAnts();

  return (
    <Text>
      <ErrorBoundary isError={!totalAnts.success} fallback={"..."}>
        {totalAnts.data}
      </ErrorBoundary>
    </Text>
  );
}
