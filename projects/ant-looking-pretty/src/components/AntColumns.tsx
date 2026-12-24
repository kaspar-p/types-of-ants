import { ReleasedAnt } from "@/server/queries";
import { AntList } from "./AntList";
import { ListedAnt } from "./antListHtml";

type AntColumnsProps = {
  ants: ReleasedAnt[];
  canLike: boolean;
};

/**
 * The released ants. Only what the list shows goes to the browser, as one JSON string, which the
 * flight payload carries as it is instead of walking a thousand objects, and the browser builds
 * the same HTML the server wrote. React makes nothing per ant in either.
 */
export function AntColumns(props: AntColumnsProps) {
  return <AntList ants={listed(props.ants)} canLike={props.canLike} />;
}

/** The list's JSON for each answer from ant-on-the-web, which queries.ts reuses while it's the same. */
const listedJson = new WeakMap<ReleasedAnt[], string>();

function listed(released: ReleasedAnt[]): string {
  const known = listedJson.get(released);
  if (known !== undefined) return known;
  const ants: ListedAnt[] = released.map((ant) => ({
    antId: ant.antId,
    name: ant.antName,
    by: ant.createdByUsername,
    createdAt: ant.createdAt,
    releasedAt: ant.release.createdAt,
    release: ant.release.releaseNumber,
    favoritedAt: ant.favoritedAt,
  }));
  const json = JSON.stringify(ants);
  listedJson.set(released, json);
  return json;
}
