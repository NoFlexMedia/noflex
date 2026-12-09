// SPDX-License-Identifier: AGPL-3.0-only
//
// The wall clock: the time in the corner, and when a title would end if
// started or kept playing now. It ticks on the minute, and only while
// something on screen reads it.

import { createSubscriber } from "svelte/reactivity";
import { clockTime, endsAt } from "$format";
import { host } from "$lib/host.js";

const MINUTE = 60_000;
let now = Date.now();

const subscribe = createSubscriber((update) => {
  let timer: ReturnType<typeof setTimeout>;
  const tick = () => {
    now = Date.now();
    update();
    // Just past the minute's turn, so the corner never shows the minute before.
    timer = setTimeout(tick, MINUTE - (now % MINUTE) + 50);
  };
  tick();
  return () => clearTimeout(timer);
});

/** The time now (ms), to the minute where an effect or the template reads it. */
export function wallClock(): number {
  if (!$effect.tracking()) return Date.now();
  subscribe();
  return now;
}

/** A time of day as this TV's clock reads it. */
export function timeOfDay(at: number): string {
  return clockTime(at, host.hour12?.());
}

/** "Ends at 9:33 PM" for `remainingMs` played from now at `rate`; empty when nothing is left. */
export function endsAtNow(remainingMs: number | null | undefined, rate = 1): string {
  return endsAt(remainingMs, wallClock(), rate, host.hour12?.());
}
