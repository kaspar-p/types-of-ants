"use client";

import { favorite, unfavorite } from "@/server/posts";
import { useRouter } from "next/navigation";
import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";

import { antListHtml, ListedAnt } from "./antListHtml";
import { Text } from "./Text";

const formatDatetime = (d: Date) => {
  return d.toLocaleTimeString() + " " + d.toLocaleDateString();
};

function AntDetails(props: {
  ant: ListedAnt;
  canLike: boolean;
  favoritedAt: number | null;
}) {
  const { ant, canLike, favoritedAt } = props;
  const liked = canLike && !!favoritedAt;
  return (
    <div className="flex flex-col justify-between gap-y-1 mb-2 pl-4">
      <div>
        <Text>
          suggested by{" "}
          {ant.by === "nobody" ? "an anonymous user" : `@${ant.by}`} at{" "}
          {formatDatetime(new Date(ant.createdAt))}
        </Text>
      </div>
      <div>
        <Text>
          released at {formatDatetime(new Date(ant.releasedAt))} in discovery #
          {ant.release}
        </Text>
      </div>
      {canLike ? (
        liked && favoritedAt ? (
          <div className="flex flex-row gap-x-1">
            <Text>
              favorited at {formatDatetime(new Date(favoritedAt * 1000))}
            </Text>
          </div>
        ) : (
          <div>
            <Text>not your favorite {":("}</Text>
          </div>
        )
      ) : (
        <div>
          <Text>
            <a id="login-link" href="/login">
              login
            </a>{" "}
            for more!
          </Text>
        </div>
      )}
    </div>
  );
}

/** The last list read, kept: it's the same on every page until the next release. */
let last:
  | { json: string; canLike: boolean; ants: ListedAnt[]; html: string }
  | undefined;

/** The ants a list's JSON holds and their HTML, built once for each list. */
function read(json: string, canLike: boolean) {
  if (last?.json !== json || last.canLike !== canLike) {
    const ants: ListedAnt[] = JSON.parse(json);
    last = { json, canLike, ants, html: antListHtml(ants, canLike) };
  }
  return last;
}

/** The ant list's HTML, from the server, and what clicking it does. */
export function AntList(props: { ants: string; canLike: boolean }) {
  const { ants, html } = read(props.ants, props.canLike);
  const list = useRef<HTMLDivElement>(null);
  const { push } = useRouter();
  /** Opened ants, by index, each with the element its details render into. */
  const [opened, setOpened] = useState<Map<number, HTMLElement>>(new Map());
  /** Favorites changed since the page loaded, by index. */
  const [favorites, setFavorites] = useState<Map<number, number | null>>(
    new Map(),
  );

  // The same object every render: React rewrites the HTML whenever this object changes, which
  // would close every opened ant.
  const inner = useMemo(() => ({ __html: html }), [html]);

  const favoritedAt = (index: number) =>
    favorites.has(index)
      ? (favorites.get(index) ?? null)
      : ants[index].favoritedAt;

  // New HTML, like after logging out, starts with every ant closed: its elements are new.
  const [shownHtml, setShownHtml] = useState(inner);
  if (shownHtml !== inner) {
    setShownHtml(inner);
    setOpened(new Map());
  }

  useEffect(() => {
    const element = list.current;
    if (!element) return;
    const find = (selector: string) =>
      element.querySelector<HTMLElement>(selector);

    const toggle = (ant: HTMLElement, index: number) => {
      const next = new Map(opened);
      const slot = next.get(index);
      if (slot) {
        slot.remove();
        next.delete(index);
      } else {
        // Its children lay out as the ant's own, like the details always did.
        const created = document.createElement("div");
        created.style.display = "contents";
        ant.appendChild(created);
        next.set(index, created);
      }
      ant.toggleAttribute("data-open", !slot);
      setOpened(next);
    };

    const like = async (index: number) => {
      const antId = ants[index].antId;
      const res = favoritedAt(index)
        ? await unfavorite({ antId })
        : await favorite({ antId });
      switch (res.__status) {
        case 200: {
          const at =
            "favoritedAt" in res && typeof res.favoritedAt === "number"
              ? res.favoritedAt
              : null;
          setFavorites((before) => new Map(before).set(index, at));
          find(`[data-heart="${index}"]`)?.toggleAttribute(
            "data-liked",
            at !== null,
          );
          break;
        }
        case 400: {
          console.error(res.errors);
          break;
        }
      }
    };

    // Pressing, not clicking, like the list always answered.
    const onMouseDown = (e: MouseEvent) => {
      const target = e.target as Element;
      const heart = target.closest("[data-heart]");
      if (heart) {
        e.preventDefault();
        e.stopPropagation();
        like(Number(heart.getAttribute("data-heart")));
        return;
      }
      if (target.id === "login-link") {
        push("/login");
        return;
      }
      const ant = target.closest<HTMLElement>("[data-ant]");
      if (ant) toggle(ant, Number(ant.getAttribute("data-ant")));
    };
    element.addEventListener("mousedown", onMouseDown);
    return () => element.removeEventListener("mousedown", onMouseDown);
  });

  return (
    <>
      <div
        ref={list}
        className="mt-2 ant-list"
        dangerouslySetInnerHTML={inner}
      />
      {Array.from(opened).map(([index, slot]) =>
        createPortal(
          <AntDetails
            ant={ants[index]}
            canLike={props.canLike}
            favoritedAt={favoritedAt(index)}
          />,
          slot,
          String(index),
        ),
      )}
    </>
  );
}
