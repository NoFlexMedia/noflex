// SPDX-License-Identifier: AGPL-3.0-only

import { expoOut } from "svelte/easing";
import { hasFocus, renderer, type ElementNode } from "svelte-tv-native";
import { fly, type SceneTransitionConfig } from "svelte-tv-native/transition";
import { richMotion, rolloutTiming } from "$theme";

const entries = new Map<string, Map<string, string>>();

function intersects(node: ElementNode) {
  const { absX: x, absY: y } = node.lng;
  const root = renderer?.root;
  if (x === undefined || y === undefined || !root) return false;
  const { width, height } = node;
  return x < root.w && x + width > 0 && y < root.h && y + height > 0;
}

/** Take the first viewport's keys once, not whatever happens to mount during a later layout. */
export function createRollout(entry: string, lane: string, revision: string, keys: readonly string[]) {
  const pending = new Map<string, number>();
  if (keys.length) {
    const lanes = entries.get(entry) ?? new Map<string, string>();
    if (lanes.get(lane) !== revision && richMotion()) {
      keys.forEach((key, index) => pending.set(key, index));
    }
    lanes.set(lane, revision);
    // Back can rebuild a page after its poster started flying toward it.
    entries.delete(entry);
    entries.set(entry, lanes);
    if (entries.size > 50) entries.delete(entries.keys().next().value!);
  }

  return (node: ElementNode, key: string): SceneTransitionConfig => {
    const index = pending.get(key);
    pending.delete(key);
    if (index === undefined || !richMotion() || hasFocus(node) || !intersects(node)) return {};
    // Even a card focused before its stagger elapses has a visible focus ring and artwork.
    const { hidden, ...config } = fly(node, {
      y: rolloutTiming.rise, opacity: 0.65, duration: rolloutTiming.duration, easing: expoOut,
      delay: Math.min(index, rolloutTiming.cap) * rolloutTiming.step,
    });
    return { ...config, hidden: { y: hidden?.y, alpha: hidden?.alpha } };
  };
}
