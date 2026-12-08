// SPDX-License-Identifier: AGPL-3.0-only
//
// One sheet of choices any card or page can raise: a discovered title's menu,
// a confirmation. The app mounts it once (`ActionSheet.svelte`).

import type { SheetChoice } from "$components/Sheet.svelte";

export interface Actions {
  title: string;
  subtitle?: string;
  choices: SheetChoice[];
  /** Focus starts here; a confirmation that forgets something starts on the safe choice. */
  value?: string;
  pick: (value: string) => void;
}

let opened = $state.raw<Actions | null>(null);

export function showActions(actions: Actions): void { opened = actions; }
export function closeActions(): void { opened = null; }
export function shownActions(): Actions | null { return opened; }

/** Ask before something that can't be undone, starting on "Keep". */
export function confirm(title: string, subtitle: string, yes: string, run: () => void, keep = "Keep it"): void {
  showActions({ title, subtitle, value: "keep", choices: [{ value: "keep", label: keep }, { value: "yes", label: yes }], pick: (value) => { if (value === "yes") run(); } });
}
