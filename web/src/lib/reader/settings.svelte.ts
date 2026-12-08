// SPDX-License-Identifier: AGPL-3.0-only
//
// How this device reads: theme, type and layout are the viewer's choice per
// screen, so they're kept in the browser rather than on the server.

import type { ReaderSettings } from "./types.js";

const KEY = "noflex.reader";
export const DEFAULT_SETTINGS: ReaderSettings = { theme: "dark", scale: 1, lineHeight: 1.6, margin: 1, font: "original", spread: true };

function read(): ReaderSettings {
  try { return { ...DEFAULT_SETTINGS, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") }; } catch { return { ...DEFAULT_SETTINGS }; }
}

export const reading = $state<{ settings: ReaderSettings }>({ settings: typeof window === "undefined" ? { ...DEFAULT_SETTINGS } : read() });

export function setReading(change: Partial<ReaderSettings>): void {
  reading.settings = { ...reading.settings, ...change };
  try { localStorage.setItem(KEY, JSON.stringify(reading.settings)); } catch { /* storage unavailable */ }
}
