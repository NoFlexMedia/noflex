// SPDX-License-Identifier: AGPL-3.0-only
//
// What this browser plays music as, asked once: which codecs a SourceBuffer
// takes in fragmented MP4 (a gapless run) and which whole files an `<audio>`
// element plays (the fallback). Nothing is declared to the server that these
// didn't say yes to.

import type { Support } from "$lib/music/delivery.js";

type MediaSourceClass = typeof MediaSource;

/** `ManagedMediaSource` where the browser has it (Safari, iOS 17.1 and up), else `MediaSource`. */
export function mediaSourceClass(): MediaSourceClass | null {
  if (typeof window === "undefined") return null;
  const managed = (window as unknown as { ManagedMediaSource?: MediaSourceClass }).ManagedMediaSource;
  return managed ?? window.MediaSource ?? null;
}

/** Whether the MediaSource is Safari's managed kind, which wants remote playback off and may evict on its own. */
export const isManaged = (): boolean => typeof window !== "undefined" && !!(window as unknown as { ManagedMediaSource?: unknown }).ManagedMediaSource && mediaSourceClass() !== window.MediaSource;

/** Whether a SourceBuffer can switch type in place, so one run spans codecs. */
export const canChangeType = (): boolean => typeof SourceBuffer !== "undefined" && "changeType" in SourceBuffer.prototype;

/** Which engine plays: what `lateSamples` was measured against. */
export function engine(): "chromium" | "gecko" | "webkit" | "other" {
  if (typeof navigator === "undefined") return "other";
  const brands = (navigator as unknown as { userAgentData?: { brands?: { brand: string }[] } }).userAgentData?.brands ?? [];
  if (brands.some((item) => item.brand === "Chromium") || /Chrome\//.test(navigator.userAgent)) return "chromium";
  if (/Firefox\//.test(navigator.userAgent)) return "gecko";
  if (/AppleWebKit\//.test(navigator.userAgent)) return "webkit";
  return "other";
}

let cached: Support | null = null;

export function probeSupport(): Support {
  if (cached) return cached;
  const Source = mediaSourceClass();
  const mse = (type: string): boolean => {
    try { return !!Source?.isTypeSupported(type); } catch { return false; }
  };
  const element = typeof document !== "undefined" ? document.createElement("audio") : null;
  const file = (type: string): boolean => !!element && element.canPlayType(type) !== "";
  cached = {
    // Chrome names FLAC in MP4 `flac`, Safari and the spec's registry `fLaC`.
    fmp4: { FLAC: mse('audio/mp4; codecs="fLaC"') || mse('audio/mp4; codecs="flac"'), OPUS: mse('audio/mp4; codecs="opus"'), AAC: mse('audio/mp4; codecs="mp4a.40.2"'), MP3: mse('audio/mp4; codecs="mp3"') },
    mseMp3: mse("audio/mpeg"),
    file: {
      FLAC: file("audio/flac"),
      OGG_OPUS: file('audio/ogg; codecs="opus"'),
      OGG_VORBIS: file('audio/ogg; codecs="vorbis"'),
      OGG_FLAC: file('audio/ogg; codecs="flac"'),
      MP3: file("audio/mpeg"),
      AAC: file('audio/mp4; codecs="mp4a.40.2"'),
      ALAC: file('audio/mp4; codecs="alac"'),
      WAV: file("audio/wav"),
    },
  };
  return cached;
}
