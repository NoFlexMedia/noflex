// SPDX-License-Identifier: AGPL-3.0-only
//
// Sweet fades: the server plans how one track hands over to the next from
// both tracks' measured edges (`musicTransition`), and the player only carries
// the plan out on the AudioContext's clock. Pure, so the node tests hold it.

export type TransitionMode = "GAPLESS" | "SWEET" | "PLAIN";

/** `TransitionPlan`, times in each track's own milliseconds. */
export interface TransitionPlan {
  mode: TransitionMode;
  outgoingEndMs: number;
  fadeOutStartMs: number;
  incomingStartMs: number;
  fadeInMs: number;
  overlapMs: number;
}

export interface Ramp {
  /** Context time it starts. */
  at: number;
  duration: number;
  /** How far along its curve it starts (0–1): more than 0 for one begun late. */
  from: number;
}

/** A handover on the context's clock. */
export interface Handover {
  /** When the incoming track starts, and from where in it (s). */
  incomingAt: number;
  incomingFrom: number;
  /** When the outgoing track has faded out and stops. */
  outgoingStopAt: number;
  fadeOut: Ramp | null;
  fadeIn: Ramp | null;
}

/**
 * Lay `plan` on the context's clock, the outgoing track being `position`
 * seconds in at context time `now` and playing at normal speed. A handover
 * that should have begun already begins now, its ramps shortened by what's
 * past, so a late schedule never jumps the level.
 */
export function handover(plan: TransitionPlan, now: number, position: number): Handover {
  const end = plan.outgoingEndMs / 1000;
  const stopAt = now + Math.max(0, end - position);
  const overlap = Math.max(0, plan.overlapMs / 1000);
  const incomingAt = Math.max(now, stopAt - overlap);
  const fadeOutStart = Math.min(end, plan.fadeOutStartMs / 1000);
  const fadeOut = fadeOutStart < end ? clip(now + (fadeOutStart - position), end - fadeOutStart, now) : null;
  const fadeIn = plan.fadeInMs > 0 ? clip(stopAt - overlap, plan.fadeInMs / 1000, now) : null;
  // A late start skips into the incoming track as far as it would have played.
  const late = Math.max(0, now - (stopAt - overlap));
  return { incomingAt, incomingFrom: plan.incomingStartMs / 1000 + late, outgoingStopAt: stopAt, fadeOut, fadeIn };
}

/** The part of a ramp from `at` for `duration` still to come at `now`; null when it's over. */
function clip(at: number, duration: number, now: number): Ramp | null {
  const end = at + duration;
  if (end <= now) return null;
  return at >= now ? { at, duration, from: 0 } : { at: now, duration: end - now, from: (now - at) / duration };
}

/**
 * An equal-power curve for `setValueCurveAtTime`: `in` rises as sin, `out`
 * falls as cos, so the two summed hold their power through the overlap.
 * `from` (0–1) starts it partway, for a ramp `handover` began late.
 */
export function equalPower(direction: "in" | "out", from = 0, steps = 64): Float32Array {
  const curve = new Float32Array(steps);
  const start = Math.min(1, Math.max(0, from));
  for (let index = 0; index < steps; index++) {
    const t = start + ((1 - start) * index) / (steps - 1);
    curve[index] = direction === "in" ? Math.sin((t * Math.PI) / 2) : Math.cos((t * Math.PI) / 2);
  }
  return curve;
}
