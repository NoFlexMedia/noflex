// SPDX-License-Identifier: AGPL-3.0-only

import { SaveSetupGuideStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { app } from "$lib/session.svelte.js";

// `SaveSetupGuide` writes `SETUP_GUIDE_KEY` (`$lib/session.svelte.ts`), which bootstrap reads.

/**
 * The setup guide at `/welcome`: its steps in the order they teach, and how
 * far the administrator has come. Progress is a preference, so it follows
 * them to another browser and Administration can offer the rest.
 */

export interface SetupProgress { seen: string[]; finished: boolean }

export const CHAPTERS = [
  { key: "basics", label: "The basics" },
  { key: "media", label: "Your media" },
  { key: "running", label: "How it runs" },
  { key: "people", label: "Your people" },
] as const;

/**
 * Each step's `key` is its `?step=`. The order is the lesson: what the
 * server is, then what it can do, where details come from before media
 * arrives, what it learns from that media, and only then who it's for.
 */
export const STEPS = [
  { key: "hello", chapter: "basics", label: "Welcome" },
  { key: "hardware", chapter: "basics", label: "This server" },
  { key: "sources", chapter: "media", label: "Where details come from" },
  { key: "libraries", chapter: "media", label: "Libraries" },
  { key: "smart", chapter: "media", label: "Search and skipping" },
  { key: "photos", chapter: "media", label: "Photos" },
  { key: "priorities", chapter: "running", label: "Priorities" },
  { key: "keys", chapter: "running", label: "Encryption keys" },
  { key: "requests", chapter: "people", label: "Discover and requests" },
  { key: "sharing", chapter: "people", label: "Sharing" },
  { key: "apps", chapter: "people", label: "The apps" },
  { key: "done", chapter: "people", label: "All set" },
] as const;

export type StepKey = (typeof STEPS)[number]["key"];

export const stepIndex = (key: string) => STEPS.findIndex((step) => step.key === key);

/** The steps not yet seen, for Administration's reminder; the last is the summary. */
export function remaining(progress: SetupProgress): number {
  if (progress.finished) return 0;
  return STEPS.slice(0, -1).filter((step) => !progress.seen.includes(step.key)).length;
}

// A failed save leaves the guide where the session thinks it is; the next
// step saves the whole record again.
async function save(): Promise<void> {
  try { await request(new SaveSetupGuideStore(), { value: { ...app.setup } }, { metadata: { ownServer: true } }); } catch { /* kept in the session */ }
}

export function markSeen(key: string): void {
  if (app.setup.seen.includes(key)) return;
  app.setup = { ...app.setup, seen: [...app.setup.seen, key] };
  void save();
}

export function finish(): void {
  app.setup = { seen: STEPS.map((step) => step.key), finished: true };
  void save();
}

/**
 * The footer's main button, which a step may take over: what it says,
 * whether it's ready, and what it does before moving on. `action` resolving
 * to `true` keeps the guide on the step. Reset each time the step changes.
 */
export class StepNav {
  label = $state("Continue");
  disabled = $state(false);
  busy = $state(false);
  skip = $state(true);
  action = $state<null | (() => Promise<unknown>)>(null);
  #generation = 0;

  /**
   * A setter for the step being shown. A step leaving stays mounted while it
   * animates out, and what it sets then is dropped rather than landing on
   * the step after it.
   */
  claim(): (patch: Partial<Pick<StepNav, "label" | "disabled" | "skip" | "action">>) => void {
    const generation = this.#generation;
    return (patch) => { if (generation === this.#generation) Object.assign(this, patch); };
  }

  reset(): void {
    this.#generation++;
    this.label = "Continue";
    this.disabled = false;
    this.busy = false;
    this.skip = true;
    this.action = null;
  }
}
