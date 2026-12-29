import { Node, Pipeline } from "@/api/zookeeper";
import { CSSProperties } from "react";
import { DateTime } from "../DateTime";
import { RetryNodeButton } from "./RetryNodeButton";
import { humanize, stateColor } from "./state";
import {
  byEnvironment,
  endedAt,
  errorOf,
  formatDuration,
  Item,
  items,
  kindOf,
  overallState,
  span,
  startedAt,
  steps,
} from "./model";

const FULL: CSSProperties = { gridColumn: "1 / -1" };
const COLUMNS = "grid-cols-[3rem_7rem_16rem_26rem]";

/** A compact state label, StateBox's shape at a smaller size. */
function Chip({ state }: { state: string }) {
  const c = stateColor(state);
  return (
    <span
      className={`${c.text} ${c.bg} text-xs leading-none px-1 py-0.5 border border-black rounded whitespace-nowrap`}
    >
      {humanize(state)}
    </span>
  );
}

/** One segment per node state, sized by how many nodes are in it. */
export function ProgressBar({ nodes }: { nodes: Node[] }) {
  const order = ["finished", "in_progress", "executable", "failed", "pending", "cancelled"];
  return (
    <div className="flex flex-row h-6 w-3xl border border-black rounded overflow-hidden">
      {order.map((state) => {
        const count = nodes.filter((n) => n.state.state === state).length;
        if (count === 0) return null;
        const c = stateColor(state);
        return (
          <div
            key={state}
            className={`${c.bg} ${c.text} text-xs flex items-center justify-center whitespace-nowrap px-1 min-w-fit border-r border-black last:border-r-0`}
            style={{ width: `${(100 * count) / nodes.length}%` }}
          >
            {count} {humanize(state)}
          </div>
        );
      })}
    </div>
  );
}

/**
 * The time that matters for a step in its current state. A superseded deployment's failed steps
 * can't be retried, a newer revision replaced them.
 */
function StepTime({ node, pipelineState }: { node: Node; pipelineState: string }) {
  const state = node.state.state;
  const start = startedAt(node);
  const end = endedAt(node);

  if (state === "finished" && start && end) return <span>in {formatDuration(end - start)}</span>;
  if (state === "in_progress" && start) {
    return (
      <span className="flex flex-row gap-1 items-center">
        running since <DateTime date={new Date(start)} />
      </span>
    );
  }
  if ((state === "failed" || state === "unwind_failed") && end) {
    return (
      <span className="flex flex-row gap-1 items-center">
        <DateTime date={new Date(end)} />
        {pipelineState !== "superseded" && <RetryNodeButton nodeId={node.nodeId} />}
      </span>
    );
  }
  if (state === "executable") return <span className="text-gray-500">ready, waiting for a worker</span>;
  return null;
}

function StepStatus({ node, pipelineState }: { node: Node; pipelineState: string }) {
  return (
    <div className="flex flex-row gap-2 items-center text-xs min-h-5">
      <Chip state={node.state.state} />
      <StepTime node={node} pipelineState={pipelineState} />
    </div>
  );
}

/**
 * A single step shows only its status, with no repeated step name. Several steps list their
 * names, and fold into one line once all of them finished.
 */
function StatusCell({ item, pipelineState }: { item: Item; pipelineState: string }) {
  if (item.steps.length === 1) return <StepStatus node={item.steps[0]} pipelineState={pipelineState} />;

  const lines = (
    <div className="grid grid-cols-[4rem_1fr] gap-x-2 gap-y-0.5 items-center">
      {item.steps.map((n) => (
        <div key={n.nodeId} className="contents">
          <span className="text-xs">{kindOf(n)?.step}</span>
          <StepStatus node={n} pipelineState={pipelineState} />
        </div>
      ))}
    </div>
  );

  if (overallState(item.steps) !== "finished") return lines;

  return (
    <details>
      <summary className="cursor-pointer text-xs">
        <Chip state="finished" /> {steps(item.steps.length)} in {span(item.steps)}
      </summary>
      <div className="pt-1">{lines}</div>
    </details>
  );
}

/** Errors use the whole width of the table under their row, labeled when the row has steps. */
function StepError({ node, labeled }: { node: Node; labeled: boolean }) {
  const error = errorOf(node);
  if (!error) return null;
  return (
    <pre
      className="m-0 mt-1 text-red-700 text-xs whitespace-pre-wrap wrap-anywhere border border-red-700 rounded p-1"
      style={FULL}
    >
      {labeled && <b>{kindOf(node)?.step}: </b>}
      {error}
    </pre>
  );
}

/** "1:02": how far into the deployment a change started. */
function At({ at }: { at: number | undefined }) {
  if (at === undefined) return <span />;
  const s = Math.round(at / 1000);
  return (
    <code className="text-xs text-gray-600">
      {Math.floor(s / 60)}:{String(s % 60).padStart(2, "0")}
    </code>
  );
}

const firstStart = (nodes: Node[]) => {
  const starts = nodes.map(startedAt).filter((t): t is number => t !== undefined);
  return starts.length ? Math.min(...starts) : undefined;
};

/**
 * An environment's changes in order, under a band that never folds: folded, most finished
 * deployments would be two lines and a click.
 */
function Environment({
  environment,
  list,
  origin,
  pipelineState,
}: {
  environment: string | null;
  list: Item[];
  origin: number | undefined;
  pipelineState: string;
}) {
  const nodes = list.flatMap((i) => i.steps);
  const changes = `${list.length} ${list.length === 1 ? "change" : "changes"}`;
  return (
    <>
      <div
        className="flex flex-row gap-2 items-center min-h-7 px-2 -mx-2 border-t border-gray-400 bg-gray-100"
        style={FULL}
      >
        <Chip state={overallState(nodes)} />
        <b>{environment ?? "—"}</b>
        <span className="text-xs text-gray-600">
          {changes}, {steps(nodes.length)}
        </span>
      </div>
      {list.map((item) => {
        const start = firstStart(item.steps);
        return (
          <div
            key={item.key}
            className="grid grid-cols-subgrid items-start py-1 border-t border-gray-200 min-h-7"
            style={FULL}
          >
            <At at={start !== undefined && origin !== undefined ? start - origin : undefined} />
            <b className="text-sm">{item.type}</b>
            <code className="text-xs wrap-anywhere">{item.subject}</code>
            <StatusCell item={item} pipelineState={pipelineState} />
            {item.steps.map((n) => (
              <StepError key={n.nodeId} node={n} labeled={item.steps.length > 1} />
            ))}
          </div>
        );
      })}
    </>
  );
}

/**
 * Every change a deployment makes, top to bottom in the order it runs, under its environment.
 * "at" counts from the first step's start: a retried deployment's pipeline started again, after
 * steps that had already finished.
 */
export function DeploymentTable({ pipeline }: { pipeline: Pipeline }) {
  const list = items(pipeline);
  const origin = firstStart(list.flatMap((i) => i.steps));
  return (
    <div className="border rounded-lg w-fit text-sm">
      <div className={`grid ${COLUMNS} gap-x-3 px-2`}>
        <div className="grid grid-cols-subgrid items-center min-h-7 font-bold" style={FULL}>
          <div>at</div>
          <div>type</div>
          <div>target</div>
          <div>status</div>
        </div>
        {byEnvironment(list).map(([environment, envList]) => (
          <Environment
            key={environment}
            environment={environment}
            list={envList}
            origin={origin}
            pipelineState={pipeline.state}
          />
        ))}
      </div>
    </div>
  );
}
