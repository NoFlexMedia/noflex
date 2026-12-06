// SPDX-License-Identifier: AGPL-3.0-only
//
// Shell's: the poster in flight between a card and a title page (`lib/morph.ts`).
// It covers whatever it lands on until that has drawn its own picture, then lets go.

import { createEffect, createMemo, createSignal, on, onCleanup, Show } from "solid-js";
import { endFlight, flight, landFlight, type Rect } from "$lib/morph.js";
import { duration, ease, radius } from "../theme.js";

// The web's poster group: 460 ms, eased out.
const FLY = { duration: 460, easing: ease.out };
const FADE = { duration: duration.fast, easing: ease.out };
// Nowhere to land: it fades where it is, as the web's `vt-poster-out` does.
const LOST = { duration: 260, easing: ease.out };
/** Longest a landed poster covers one still loading its own picture. */
const HOLD_MS = 1200;
const POLL_MS = 50;

function Flying(props: { from: Rect }) {
  const [gone, setGone] = createSignal(false);
  const now = () => flight();
  const rect = () => now()?.to ?? props.from;
  let timer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(timer));

  const letGo = () => {
    if (gone()) return;
    // What it landed on shows first, under it, so nothing blinks as it goes.
    landFlight();
    setGone(true);
    clearTimeout(timer);
    timer = setTimeout(endFlight, (now()?.lost ? LOST : FADE).duration + 40);
  };
  // Memos, not `on(() => now()?.to)`: `on` reruns on every write to the flight, and
  // letting go writes it, so a lost flight let go of itself until the stack ran out.
  const to = createMemo(() => now()?.to ?? null);
  const lost = createMemo(() => !!now()?.lost);
  createEffect(on(to, (to) => {
    if (!to) return;
    const landed = performance.now() + FLY.duration;
    const check = () => {
      const late = performance.now() > landed + HOLD_MS;
      if (performance.now() >= landed && (late || now()?.ready())) letGo();
      else timer = setTimeout(check, POLL_MS);
    };
    timer = setTimeout(check, FLY.duration);
  }));
  createEffect(on(lost, (lost) => { if (lost) letGo(); }));

  return (
    <view
      src={now()?.src}
      // Ahead of what it times: props apply in order.
      transition={{ x: FLY, y: FLY, width: FLY, height: FLY, alpha: now()?.lost ? LOST : FADE, scale: LOST }}
      x={rect().x}
      y={rect().y}
      width={rect().width}
      height={rect().height}
      borderRadius={radius.m}
      // On the quad itself, or the page's text draws over it.
      zIndex={90}
      alpha={gone() ? 0 : 1}
      scale={now()?.lost ? 0.94 : 1}
      skipFocus
    />
  );
}

export default function Morph() {
  // A fresh launch draws afresh at its source, rather than flying there from the last one.
  return <Show when={flight()?.from} keyed>{(from) => <Flying from={from} />}</Show>;
}
