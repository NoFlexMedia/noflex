// SPDX-License-Identifier: AGPL-3.0-only
//
// Motion beyond a node's own `transition`: what the web does with view transitions,
// `in:`/`out:` transitions and its `.stagger` rollout, on the TVs that can hold the
// frame rate. The values are the web's (web/src/app.css), shared by the app too.

import { Config, type ElementNode } from "@solidtv/solid";
import { duration, ease } from "../theme.js";

// Engines old enough to need the ES5 bundle (webOS 3, Tizen 3) run on TVs that
// can't hold a frame rate through it: they jump instead.
export const richMotion = (): boolean => Config.animationsEnabled && typeof Proxy !== "undefined";

export interface Timing { duration?: number; easing?: string; delay?: number }

const RESOLVE: Timing = { duration: duration.base, easing: ease.out };

/** The rollout: each item fades up `RISE`, item i waiting min(i, `STAGGER_CAP`) steps. */
export const STAGGER_STEP = 28;
export const STAGGER_CAP = 14;
export const RISE = 14;
const ROLL: Timing = { duration: duration.slow, easing: ease.out };

/** Frames to wait for a node to render before showing it outright. */
const RENDER_TRIES = 30;

/** Where a node comes in from, relative to where it's laid out. */
export interface From { alpha?: number; dx?: number; dy?: number }

/**
 * A ref runs before its node is rendered, where `animate` does nothing at all, so this
 * waits for it. A node that never renders is shown where it is, never left hidden.
 */
function whenRendered(node: ElementNode, run: () => void, fallback: () => void): void {
  let tries = 0;
  const check = () => {
    if (node.destroyed) return;
    if (node.rendered) run();
    else if (++tries < RENDER_TRIES) setTimeout(check, 16);
    else fallback();
  };
  setTimeout(check, 0);
}

/**
 * A node coming in: from `from`, to where it's laid out, at full alpha. Never from
 * quite 0 alpha, or what's on it would never load.
 */
export function enter(node: ElementNode, from: From, timing: Timing = RESOLVE): void {
  if (!richMotion()) return;
  const alpha = node.alpha ?? 1;
  node.alpha = Math.max(0.001, from.alpha ?? alpha);
  whenRendered(node, () => {
    // Read where layout put it now, not before it was placed.
    const x = node.x ?? 0;
    const y = node.y ?? 0;
    const props: Record<string, number> = { alpha };
    if (from.dx) { node.x = x + from.dx; props.x = x; }
    if (from.dy) { node.y = y + from.dy; props.y = y; }
    node.animate(props, { ...RESOLVE, ...timing }).start();
  }, () => { node.alpha = alpha; });
}

/** A node going: to `to`, relative to where it is. Resolves when it's done. */
export function leave(node: ElementNode | undefined, to: From, timing: Timing): Promise<void> {
  if (!node || node.destroyed || !node.rendered || !richMotion()) return Promise.resolve();
  const props: Record<string, number> = { alpha: to.alpha ?? 0 };
  if (to.dx) props.x = (node.x ?? 0) + to.dx;
  if (to.dy) props.y = (node.y ?? 0) + to.dy;
  node.animate(props, timing).start();
  return new Promise((resolve) => setTimeout(resolve, (timing.duration ?? 0) + (timing.delay ?? 0)));
}

/** A `ref` for what arrives after its page has drawn (a section): it resolves in rather than appearing. */
export function fadeIn(node: ElementNode, timing: Timing = RESOLVE): void {
  enter(node, { alpha: 0 }, timing);
}

/** The rollout's step for item `index` of a list as it first mounts. */
export function rollIn(node: ElementNode, index: number): void {
  enter(node, { alpha: 0, dy: RISE }, { ...ROLL, delay: Math.min(index, STAGGER_CAP) * STAGGER_STEP });
}
