import { humanize, stateColor } from "./state";

/** A state label in the shape of the old UI's RevisionBox. */
export function StateBox({
  state,
  color: c = stateColor(state),
}: {
  state: string;
  color?: { text: string; bg: string };
}) {

  return (
    <span
      className={`${c.text} ${c.bg} px-1 h-6 flex justify-center items-center border border-black rounded whitespace-nowrap`}
    >
      {humanize(state)}
    </span>
  );
}
