// ant-zookeeper-fe's palette (components/deployment/state.ts): greens for done, blues for moving,
// red for failed, greys for what's set aside.
const STATE_COLORS: Record<string, { text: string; bg: string }> = {
  active: { text: "text-white", bg: "bg-green-700" },
  current: { text: "text-white", bg: "bg-green-700" },
  complete: { text: "text-white", bg: "bg-green-700" },
  incomplete: { text: "text-white", bg: "bg-red-700" },
  inactive: { text: "text-black", bg: "bg-gray-400" },
  deleted: { text: "text-black", bg: "bg-gray-400" },
  public: { text: "text-black", bg: "bg-blue-300" },
  internal: { text: "text-black", bg: "bg-gray-200" },
  private: { text: "text-black", bg: "bg-gray-200" },
};

export function stateColor(state: string): { text: string; bg: string } {
  return STATE_COLORS[state] ?? { text: "text-black", bg: "bg-gray-200" };
}
