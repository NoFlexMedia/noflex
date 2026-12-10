// SPDX-License-Identifier: AGPL-3.0-only
//
// One typed answer any menu or page can ask for (a playlist's name), on the
// remote's keyboard. The app mounts it once (`TextPrompt.svelte`), beside the
// action sheet, so a menu that has closed can still ask.

export interface TextAsk {
  title: string;
  detail?: string;
  placeholder?: string;
  value?: string;
  max?: number;
  done: (text: string) => void;
}

let asked = $state.raw<TextAsk | null>(null);

/** Ask for some text; `done` hears it trimmed, and never hears an empty answer. */
export function askText(ask: TextAsk): void { asked = ask; }
export function closeText(): void { asked = null; }
export function askedText(): TextAsk | null { return asked; }
