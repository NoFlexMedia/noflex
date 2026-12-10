// SPDX-License-Identifier: AGPL-3.0-only
//
// The keyboard shortcuts that work across the app, and the help that lists
// them (`?`). A shortcut never fires while focus is in a text field, so
// typing is never taken over; Now playing's and the player's own keys are
// listed with them but handled where they live.

import { cycleRepeat, music, next, previous, setShuffle, setVolume, toggle } from "$lib/music/player.svelte.js";
import { player } from "$lib/playback.svelte.js";

export const shortcutsHelp = $state({ open: false });

export interface Shortcut { keys: string[]; label: string }
export const SHORTCUT_GROUPS: { title: string; items: Shortcut[] }[] = [
  { title: "Anywhere", items: [
    { keys: ["/"], label: "Search" },
    { keys: ["Ctrl", "K"], label: "Search, from a text field too" },
    { keys: ["["], label: "Collapse or expand the sidebar" },
    { keys: ["?"], label: "These shortcuts" },
  ] },
  { title: "Music, wherever you are", items: [
    { keys: ["Space"], label: "Play or pause" },
    { keys: ["Shift", "→"], label: "Next track" },
    { keys: ["Shift", "←"], label: "Previous track" },
    { keys: ["Shift", "↑"], label: "Volume up" },
    { keys: ["Shift", "↓"], label: "Volume down" },
    { keys: ["Shift", "S"], label: "Shuffle on or off" },
    { keys: ["Shift", "R"], label: "Repeat: off, all, this track" },
  ] },
  { title: "Now playing", items: [
    { keys: ["K"], label: "Play or pause" },
    { keys: ["←"], label: "Back 10 seconds" },
    { keys: ["→"], label: "Forward 10 seconds" },
    { keys: ["N"], label: "Next track" },
    { keys: ["P"], label: "Previous track" },
    { keys: ["Esc"], label: "Close" },
  ] },
];

/** A step of `Shift ↑`/`Shift ↓`. */
const VOLUME_STEP = 0.05;

/** Whether `target` takes typing (or its own keys), so a shortcut stands down there. */
export function typingIn(target: EventTarget | null): boolean {
  const element = target as HTMLElement | null;
  if (!element?.tagName) return false;
  if (element.isContentEditable) return true;
  if (element.tagName === "TEXTAREA" || element.tagName === "SELECT") return true;
  return element.tagName === "INPUT" && (element as HTMLInputElement).type !== "checkbox" && (element as HTMLInputElement).type !== "radio";
}

/**
 * Music's keys from anywhere, while music is loaded and no film fills the
 * screen. Space stays a focused button's or link's own, and a menu's or
 * dialog's keys stay theirs. Returns whether it took the key.
 */
export function musicKey(event: KeyboardEvent): boolean {
  if (event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey || !music.current) return false;
  if (player.current && !player.mini) return false;
  const target = event.target as HTMLElement | null;
  if (typingIn(target) || target?.closest?.("[role=menu], [role=listbox], [role=slider], [role=dialog]:not(.full)")) return false;
  if (event.key === " " && !event.shiftKey) {
    // Space presses a focused control; it's music's only on the page itself.
    if (target?.closest?.('button, a[href], [role=button], [tabindex]:not([tabindex="-1"]), summary')) return false;
    toggle();
  } else if (!event.shiftKey) {
    return false;
  } else if (event.key === "ArrowRight") next();
  else if (event.key === "ArrowLeft") previous();
  else if (event.key === "ArrowUp") setVolume(music.volume + VOLUME_STEP);
  else if (event.key === "ArrowDown") setVolume(music.volume - VOLUME_STEP);
  else if (event.key === "S") setShuffle(!music.queue?.shuffle);
  else if (event.key === "R") cycleRepeat();
  else return false;
  event.preventDefault();
  return true;
}
