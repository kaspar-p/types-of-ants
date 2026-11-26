// Colors follow the old UI's palette (components/Pipeline.tsx COLORS): greens for done,
// blues for moving, red for failed.
const STATE_COLORS: Record<string, { text: string; bg: string }> = {
  finished: { text: "text-white", bg: "bg-green-700" },
  in_progress: { text: "text-white", bg: "bg-blue-800" },
  executable: { text: "text-black", bg: "bg-blue-300" },
  active: { text: "text-white", bg: "bg-blue-800" },
  unwinding: { text: "text-black", bg: "bg-fuchsia-500" },
  pending: { text: "text-black", bg: "bg-gray-200" },
  failed: { text: "text-white", bg: "bg-red-700" },
  unwind_failed: { text: "text-white", bg: "bg-red-700" },
  cancelled: { text: "text-black", bg: "bg-gray-400" },
  superseded: { text: "text-black", bg: "bg-gray-400" },
  unwound: { text: "text-black", bg: "bg-fuchsia-300" },
};

export function stateColor(state: string): { text: string; bg: string } {
  return STATE_COLORS[state] ?? { text: "text-black", bg: "bg-gray-200" };
}

/** "in_progress" -> "in progress" */
export function humanize(s: string): string {
  return s.replaceAll("_", " ");
}
