"use client";

import { DatePreferenceContext } from "@/context/DatePreference";
import { useContext } from "react";

const pad = (s: string, padTo: number, padWith: string): string => {
  if (s.length >= padTo) return s;

  return (
    Array.from({ length: padTo - s.length })
      .map(() => padWith)
      .join("") + s
  );
};

/**
 * Rendered on the server and again in the browser, a moment later and maybe in another timezone, so
 * its text is expected to differ between the two.
 */
function DateTimeText({
  pref,
  date,
}: {
  pref: "local-relative" | "utc-absolute";
  date: Date;
}) {
  switch (pref) {
    case "local-relative": {
      const diff = new Date().getTime() - date.getTime();

      const secs = Math.floor(diff / 1000);
      const mins = Math.floor(diff / (1000 * 60));
      const hours = Math.floor(diff / (1000 * 60 * 60));
      const days = Math.floor(diff / (1000 * 60 * 60 * 24));

      // One string, so the server's and browser's renders have the same shape.
      const text =
        mins === 0
          ? `${secs}s ago`
          : mins < 5
            ? `${mins}m ${secs % 60}s ago`
            : hours === 0
              ? `${mins}m ago`
              : days === 0
                ? `${hours}h ${mins % 60}m ago`
                : `${days}d ${hours % 24}h ago`;

      return <div suppressHydrationWarning>{text}</div>;
    }

    case "utc-absolute": {
      const time = `${pad(date.getHours().toString(), 2, "0")}:${pad(date.getMinutes().toString(), 2, "0")}:${pad(date.getSeconds().toString(), 2, "0")}`;
      const dateStr = `${date.getFullYear()}-${pad((date.getMonth() + 1).toString(), 2, "0")}-${pad(date.getDate().toString(), 2, "0")}`;

      return (
        <div className="flex flex-row space-x-1 ">
          <div suppressHydrationWarning>@</div>
          <div suppressHydrationWarning>{time}</div>
          <div suppressHydrationWarning>{dateStr}</div>
        </div>
      );
    }
  }
}

export function DateTime(props: { date: Date | string }) {
  const pref = useContext(DatePreferenceContext);
  if (!pref) throw "!";

  const date = new Date(props.date);

  return (
    <div className="bg-gray-100 rounded px-1 py-0.5">
      <DateTimeText pref={pref} date={date} />
    </div>
  );
}
