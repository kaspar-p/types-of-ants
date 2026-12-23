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

/**
 * The ant list's HTML, from the server, and what clicking it does. Every layout has a copy of each
 * ant, so opening or favoriting one changes all its copies: a resized window shows the same.
 */
export function AntList(props: { ants: ListedAnt[]; canLike: boolean }) {
  const list = useRef<HTMLDivElement>(null);
  const { push } = useRouter();
  /** Opened ants, by index, each with the element its details render into in every copy. */
  const [opened, setOpened] = useState<Map<number, HTMLElement[]>>(new Map());
  /** Favorites changed since the page loaded, by index. */
  const [favorites, setFavorites] = useState<Map<number, number | null>>(
    new Map(),
  );

  // The same object every render: React rewrites the HTML whenever this object changes, which
  // would close every opened ant.
  const inner = useMemo(
    () => ({ __html: antListHtml(props.ants, props.canLike) }),
    [props.ants, props.canLike],
  );

  const favoritedAt = (index: number) =>
    favorites.has(index)
      ? (favorites.get(index) ?? null)
      : props.ants[index].favoritedAt;

  // New HTML, like after logging out, starts with every ant closed: its elements are new.
  const [shownHtml, setShownHtml] = useState(inner);
  if (shownHtml !== inner) {
    setShownHtml(inner);
    setOpened(new Map());
  }

  useEffect(() => {
    const element = list.current;
    if (!element) return;
    const copies = (selector: string) =>
      Array.from(element.querySelectorAll<HTMLElement>(selector));

    const toggle = (index: number) => {
      const next = new Map(opened);
      const slots = next.get(index);
      if (slots) {
        slots.forEach((slot) => slot.remove());
        next.delete(index);
      } else {
        next.set(
          index,
          copies(`[data-ant="${index}"]`).map((ant) => {
            // Its children lay out as the ant's own, like the details always did.
            const slot = document.createElement("div");
            slot.style.display = "contents";
            ant.appendChild(slot);
            return slot;
          }),
        );
      }
      copies(`[data-ant="${index}"]`).forEach((ant) =>
        ant.toggleAttribute("data-open", !slots),
      );
      setOpened(next);
    };

    const like = async (index: number) => {
      const antId = props.ants[index].antId;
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
          copies(`[data-heart="${index}"]`).forEach((heart) =>
            heart.toggleAttribute("data-liked", at !== null),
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
      const ant = target.closest("[data-ant]");
      if (ant) toggle(Number(ant.getAttribute("data-ant")));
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
      {Array.from(opened).flatMap(([index, slots]) =>
        slots.map((slot, copy) =>
          createPortal(
            <AntDetails
              ant={props.ants[index]}
              canLike={props.canLike}
              favoritedAt={favoritedAt(index)}
            />,
            slot,
            `${index}-${copy}`,
          ),
        ),
      )}
    </>
  );
}
