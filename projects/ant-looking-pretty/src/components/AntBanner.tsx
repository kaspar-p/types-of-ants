import { getLatestAnts } from "../server/queries";
import { ErrorBoundary } from "./UnhappyPath";
import { AntBannerInner } from "./AntBannerInner";

export function AntBanner(props: {
  ants: Awaited<ReturnType<typeof getLatestAnts>>;
}) {
  return (
    <ErrorBoundary isError={!props.ants.success}>
      <AntBannerInner bannerAnts={props.ants.data} />
    </ErrorBoundary>
  );
}
