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

const WEEK = 7 * 24 * 60 * 60 * 1000;

// A finished deploy ages like a leaf, green to lime to yellow, so a service that hasn't shipped in
// a while stands out. Its other states keep their colors.
const AGE_COLORS: { under: number; color: { text: string; bg: string } }[] = [
  { under: WEEK, color: STATE_COLORS.finished },
  { under: 4 * WEEK, color: { text: "text-black", bg: "bg-lime-600" } },
  { under: 12 * WEEK, color: { text: "text-black", bg: "bg-lime-500" } },
  { under: Infinity, color: { text: "text-black", bg: "bg-yellow-600" } },
];

/** The color of a finished deploy that ended ageMs ago. */
export function deployAgeColor(ageMs: number): { text: string; bg: string } {
  return AGE_COLORS.find((a) => ageMs < a.under)!.color;
}

/** "in_progress" -> "in progress" */
export function humanize(s: string): string {
  return s.replaceAll("_", " ");
}
