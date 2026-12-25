import { stateColor } from "./state";

/** A state label, ant-zookeeper-fe's StateBox. */
export function StateBox({ state }: { state: string }) {
  const c = stateColor(state);

  return (
    <span
      className={`${c.text} ${c.bg} px-1 h-6 flex justify-center items-center border border-black rounded whitespace-nowrap`}
    >
      {state}
    </span>
  );
}

/** A compact state label, StateBox's shape at a smaller size. */
export function Chip({
  state,
  children,
}: {
  state: string;
  children?: React.ReactNode;
}) {
  const c = stateColor(state);
  return (
    <span
      className={`${c.text} ${c.bg} text-xs leading-none px-1 py-0.5 border border-black rounded whitespace-nowrap`}
    >
      {children ?? state}
    </span>
  );
}
