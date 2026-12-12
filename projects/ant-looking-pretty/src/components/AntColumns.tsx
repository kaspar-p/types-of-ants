import { ReleasedAnt } from "@/server/queries";
import { AntList } from "./AntList";
import { ListedAnt } from "./antListHtml";

type AntColumnsProps = {
  ants: ReleasedAnt[];
  canLike: boolean;
};

/**
 * The released ants. Only what the list shows goes to the browser, which builds the same HTML the
 * server wrote, and React makes nothing per ant in either.
 */
export function AntColumns(props: AntColumnsProps) {
  const ants: ListedAnt[] = props.ants.map((ant) => ({
    antId: ant.antId,
    name: ant.antName,
    by: ant.createdByUsername,
    createdAt: ant.createdAt,
    releasedAt: ant.release.createdAt,
    release: ant.release.releaseNumber,
    favoritedAt: ant.favoritedAt,
  }));

  return <AntList ants={ants} canLike={props.canLike} />;
}
