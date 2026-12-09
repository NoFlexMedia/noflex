// SPDX-License-Identifier: AGPL-3.0-only
//
// Settings → Music: quality, sweet fades, leveling, the equalizer and
// autoplay, as the web keeps them (`web/src/lib/music/settings.svelte.ts`).
// They belong to the listener on this TV (the equalizer is for this room's
// speakers), so they're kept in the host's storage per viewer.

import type { AudioQuality } from "$music/delivery";
import { normalize, type Equalizer } from "$music/eq";
import type { LevelingMode } from "$music/leveling";
import { host } from "$lib/host.js";

export interface MusicSettings {
  quality: AudioQuality;
  sweetFades: boolean;
  /** The longest two tracks may overlap, ms. */
  maxOverlapMs: number;
  leveling: LevelingMode;
  equalizer: Equalizer;
  /** New queues keep going with similar music once they run out. */
  autoplay: boolean;
  volume: number;
}

export const OVERLAP_RANGE = { min: 1_000, max: 12_000, step: 1_000 };

export const DEFAULTS: MusicSettings = {
  quality: "ORIGINAL",
  sweetFades: true,
  maxOverlapMs: 8_000,
  leveling: "auto",
  equalizer: normalize(null),
  autoplay: true,
  volume: 1,
};

const QUALITY = ["ORIGINAL", "HIGH", "MEDIUM", "LOW", "MINIMUM"];
const LEVELING = ["off", "track", "album", "auto"];

export const LEVELING_CHOICES: readonly { value: LevelingMode; label: string; detail: string }[] = [
  { value: "auto", label: "Automatic", detail: "Album gain while an album plays in order, else track gain" },
  { value: "track", label: "By track", detail: "Every track at the same loudness" },
  { value: "album", label: "By album", detail: "Albums keep their own dynamics" },
  { value: "off", label: "Off", detail: "As the files are" },
];

/** Stored settings, with anything missing or out of range back to its default. */
export function parseSettings(raw: string | null): MusicSettings {
  let stored: Partial<MusicSettings> & { qualityWifi?: unknown } = {};
  try { stored = raw ? JSON.parse(raw) : {}; } catch { /* a damaged entry starts over */ }
  const pick = <T,>(value: unknown, allowed: readonly unknown[], fallback: T): T => (allowed.indexOf(value) >= 0 ? value as T : fallback);
  const overlap = Number(stored.maxOverlapMs);
  const volume = Number(stored.volume);
  return {
    quality: pick(stored.quality, QUALITY, DEFAULTS.quality),
    sweetFades: typeof stored.sweetFades === "boolean" ? stored.sweetFades : DEFAULTS.sweetFades,
    maxOverlapMs: Number.isFinite(overlap) && stored.maxOverlapMs != null ? Math.min(OVERLAP_RANGE.max, Math.max(OVERLAP_RANGE.min, overlap)) : DEFAULTS.maxOverlapMs,
    leveling: pick(stored.leveling, LEVELING, DEFAULTS.leveling),
    equalizer: normalize(stored.equalizer),
    autoplay: typeof stored.autoplay === "boolean" ? stored.autoplay : DEFAULTS.autoplay,
    volume: Number.isFinite(volume) && stored.volume != null ? Math.min(1, Math.max(0, volume)) : DEFAULTS.volume,
  };
}

const keyFor = (viewer: string | undefined): string => `noflex.music.${viewer ?? "anyone"}`;

class Settings {
  #viewer: string | undefined = undefined;
  #value = $state.raw<MusicSettings>({ ...DEFAULTS });

  get current(): MusicSettings { return this.#value; }

  /** Read `viewer`'s settings, whenever someone signs in. */
  load(viewer: string | undefined): void {
    if (viewer === this.#viewer) return;
    this.#viewer = viewer;
    this.#value = parseSettings(host.storage.get(keyFor(viewer)));
  }

  update(patch: Partial<MusicSettings>): void {
    const next = { ...this.#value, ...patch };
    if (patch.equalizer) next.equalizer = normalize(patch.equalizer);
    this.#value = next;
    host.storage.set(keyFor(this.#viewer), JSON.stringify(next));
  }
}

export const musicSettings = new Settings();
