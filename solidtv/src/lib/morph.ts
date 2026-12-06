// SPDX-License-Identifier: AGPL-3.0-only
//
// The web's shared-element morph (web/src/lib/transition.ts), drawn rather than
// snapshotted: a poster flies from the card that opened a title into the title's
// own poster, and back into the card on Back. `Morph` in Shell draws the flight; a
// card launches it, and whichever poster is waiting for it lands it.
//
// It flies the texture the source already shows, so it starts on the frame the key
// lands. Nothing to land on in time, and the poster fades where it stands.

import type { ElementNode } from "@solidtv/solid";
import { createSignal } from "solid-js";
import { richMotion } from "$lib/motion.js";

export interface Rect { x: number; y: number; width: number; height: number }

export interface Flight {
  work: string;
  src: string;
  /** "open" lands on a title's poster, "back" on the card that opened it. */
  way: "open" | "back";
  from: Rect;
  to: Rect | null;
  /** Gone without landing: fading where it is. */
  lost: boolean;
  /** Down where it lands, which now shows its own picture under it. */
  landed: boolean;
  /** The card at its card end, once known: the same title can sit in several rails. */
  card?: ElementNode;
  /** Whether what it lands on has drawn its own picture yet, for when to let go. */
  ready: () => boolean;
}

/**
 * How long a flight waits for somewhere to land before it fades where it is. A title
 * page is usually preloaded from the card's focus; a page rebuilt on Back fetches its
 * rails, and a poster frozen over it for long reads as the app hanging.
 */
const WAIT_MS = { open: 600, back: 300 } as const;

const [flight, setFlight] = createSignal<Flight | null>(null);
export { flight };

let root: ElementNode | undefined;
let waiting: ReturnType<typeof setTimeout> | undefined;
/** What the title page on screen would fly back from, for Shell's Back. */
let departure: (() => { work: string; src: string; from: Rect } | null) | undefined;

/** Shell's node: rects are measured in its space, where `Morph` draws. */
export function setMorphRoot(node: ElementNode): void { root = node; }

/**
 * Where `node` is drawn, in Shell's space, at its own scale or at `lifted`, the scale
 * it's springing to. `area` is the part of it the picture covers, in its own units.
 */
export function rectOf(node: ElementNode, area?: Rect, lifted?: number): Rect | null {
  const lng = (node as any).lng;
  const base = (root as any)?.lng;
  if (!lng || !base || node.destroyed) return null;
  const width = node.width ?? 0;
  const height = node.height ?? 0;
  const scale = lifted ?? node.scale ?? 1;
  const box = area ?? { x: 0, y: 0, width, height };
  // Scaled about its centre, as the renderer's default pivot does.
  const cx = lng.absX - base.absX + width / 2;
  const cy = lng.absY - base.absY + height / 2;
  return { x: cx + (box.x - width / 2) * scale, y: cy + (box.y - height / 2) * scale, width: box.width * scale, height: box.height * scale };
}

function lose(): void {
  setFlight((now) => (now && !now.to ? { ...now, lost: true } : now));
}

function launch(next: Omit<Flight, "to" | "lost" | "landed" | "ready">): void {
  clearTimeout(waiting);
  setFlight({ ...next, to: null, lost: false, landed: false, ready: () => true });
  waiting = setTimeout(lose, WAIT_MS[next.way]);
}

/** A card opening its title. */
export function launchOpen(card: ElementNode, work: string, src: string | undefined, from: Rect | null): void {
  if (!richMotion() || !src || !from) return;
  launch({ work, src, from, way: "open", card });
}

/** Shell's Back, leaving a title page: flies its poster back toward the card. */
export function launchBack(): void {
  const leaving = departure?.();
  if (!richMotion() || !leaving) return;
  launch({ ...leaving, way: "back" });
}

/** A title page's poster: where an opening flight for `work` lands, and where Back leaves from. */
export function offerTitle(work: string, measure: () => Rect | null, src: () => string | undefined, ready: () => boolean): () => void {
  const leave = () => {
    const from = measure();
    const known = src();
    return from && known ? { work, src: known, from } : null;
  };
  departure = leave;
  land(work, "open", measure(), ready);
  return () => { if (departure === leave) departure = undefined; };
}

/** A card taking focus: where a flight coming back to `work` lands. */
export function offerCard(card: ElementNode, work: string, to: Rect | null): void {
  land(work, "back", to, () => true, card);
}

function land(work: string, way: Flight["way"], to: Rect | null, ready: () => boolean, card?: ElementNode): void {
  const now = flight();
  if (!now || now.work !== work || now.way !== way || now.to || now.lost || !to) return;
  // A poster can't stretch into a still: those just fade.
  const aspect = (rect: Rect) => rect.width / rect.height;
  if (Math.abs(aspect(now.from) / aspect(to) - 1) > 0.1) { lose(); return; }
  clearTimeout(waiting);
  setFlight({ ...now, to, ready, card: card ?? now.card });
}

/**
 * Nothing in flight, or it's down. Until then `Backdrop` holds its crossfade: two
 * screens of art under the flight take the frames it needs on a TV, and it lands in
 * a jump.
 */
export const settled = (): boolean => {
  const now = flight();
  return !now || now.landed || now.lost;
};

/**
 * A poster is flying into this title's own poster. Its page holds back its lower
 * sections until then, for the same reason. Only an opening flight: one coming back
 * lands on a card inside those sections, which have to be there to land on.
 */
export const arriving = (work: string | undefined): boolean => {
  const now = flight();
  return !!now && now.way === "open" && now.work === work && !now.landed && !now.lost;
};

/** `Morph`'s, once the flight is down and its target has drawn. */
export function landFlight(): void { setFlight((now) => (now ? { ...now, landed: true } : now)); }

/** `Morph`'s, once the flight has faded out. */
export function endFlight(): void { setFlight(null); }

/**
 * Whether `work`'s poster on a card or a title page stands hidden, as the web's view
 * transition hides both ends of its morph: the one flying is the poster, not a copy
 * passing over it. The end it left stays hidden until the flight is over, and the end
 * it lands on shows the moment it's down.
 */
export function hidden(work: string | undefined, end: "card" | "title", card?: ElementNode): boolean {
  const now = flight();
  if (!now || now.work !== work || now.lost) return false;
  if (end === "card" && (!now.card || now.card !== card)) return false;
  const landsHere = (now.way === "open") === (end === "title");
  return landsHere ? !now.landed : true;
}
