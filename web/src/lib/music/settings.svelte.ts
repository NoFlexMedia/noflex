// SPDX-License-Identifier: AGPL-3.0-only
//
// Settings → Playback → Music: quality per connection and for downloads, the
// playback cache's size, sweet fades, leveling, the equalizer and autoplay. They belong to the listener on this browser (the
// equalizer is for these speakers or those headphones), so they're kept in
// `localStorage` per viewer, as the player's other per-browser choices are.

import { normalize, type Equalizer } from "$music/eq";
import type { AudioQuality } from "$music/delivery";
import type { LevelingMode } from "$music/leveling";

export interface MusicSettings {
  qualityWifi: AudioQuality;
  qualityCellular: AudioQuality;
  /** What music kept for offline is fetched at; apart from streaming's. */
  downloadQuality: AudioQuality;
  /** How much recently streamed music is kept to play again, MB; 0 keeps none. */
  cacheMb: number;
  sweetFades: boolean;
  /** The longest two tracks may overlap, ms. */
  maxOverlapMs: number;
  leveling: LevelingMode;
  equalizer: Equalizer;
  /** New queues keep going with similar music once they run out. */
  autoplay: boolean;
  volume: number;
}

export const OVERLAP_RANGE = { min: 1_000, max: 12_000, step: 500 };

/** The playback cache's sizes on offer, MB. */
export const CACHE_SIZES = [0, 256, 512, 1024, 2048, 5120, 10240];

export const DEFAULTS: MusicSettings = {
  qualityWifi: "ORIGINAL",
  qualityCellular: "HIGH",
  downloadQuality: "ORIGINAL",
  cacheMb: 1024,
  sweetFades: true,
  maxOverlapMs: 8_000,
  leveling: "auto",
  equalizer: normalize(null),
  autoplay: true,
  volume: 1,
};

const QUALITY = ["ORIGINAL", "HIGH", "MEDIUM", "LOW", "MINIMUM"];
const LEVELING = ["off", "track", "album", "auto"];

/** Stored settings, with anything missing or out of range back to its default. */
export function parseSettings(raw: string | null): MusicSettings {
  let stored: Partial<MusicSettings> = {};
  try { stored = raw ? JSON.parse(raw) : {}; } catch { /* a damaged entry starts over */ }
  const pick = <T,>(value: unknown, allowed: readonly unknown[], fallback: T): T => (allowed.includes(value) ? value as T : fallback);
  const overlap = Number(stored.maxOverlapMs);
  return {
    qualityWifi: pick(stored.qualityWifi, QUALITY, DEFAULTS.qualityWifi),
    qualityCellular: pick(stored.qualityCellular, QUALITY, DEFAULTS.qualityCellular),
    downloadQuality: pick(stored.downloadQuality, QUALITY, DEFAULTS.downloadQuality),
    cacheMb: pick(stored.cacheMb, CACHE_SIZES, DEFAULTS.cacheMb),
    sweetFades: typeof stored.sweetFades === "boolean" ? stored.sweetFades : DEFAULTS.sweetFades,
    maxOverlapMs: Number.isFinite(overlap) ? Math.min(OVERLAP_RANGE.max, Math.max(OVERLAP_RANGE.min, overlap)) : DEFAULTS.maxOverlapMs,
    leveling: pick(stored.leveling, LEVELING, DEFAULTS.leveling),
    equalizer: normalize(stored.equalizer),
    autoplay: typeof stored.autoplay === "boolean" ? stored.autoplay : DEFAULTS.autoplay,
    volume: Number.isFinite(Number(stored.volume)) ? Math.min(1, Math.max(0, Number(stored.volume))) : DEFAULTS.volume,
  };
}

const keyFor = (viewer: string | undefined): string => `noflex.music.${viewer ?? "anyone"}`;

function read(viewer: string | undefined): MusicSettings {
  try { return parseSettings(localStorage.getItem(keyFor(viewer))); } catch { return { ...DEFAULTS }; }
}

class Settings {
  #viewer: string | undefined = undefined;
  #value = $state<MusicSettings>({ ...DEFAULTS });

  get current(): MusicSettings { return this.#value; }

  /** Read `viewer`'s settings; the layout calls this whenever someone signs in. */
  load(viewer: string | undefined): void {
    if (viewer === this.#viewer) return;
    this.#viewer = viewer;
    this.#value = typeof localStorage === "undefined" ? { ...DEFAULTS } : read(viewer);
  }

  update(patch: Partial<MusicSettings>): void {
    const next = { ...this.#value, ...patch };
    if (patch.equalizer) next.equalizer = normalize(patch.equalizer);
    this.#value = next;
    try { localStorage.setItem(keyFor(this.#viewer), JSON.stringify(next)); } catch { /* this tab only */ }
  }
}

export const musicSettings = new Settings();
