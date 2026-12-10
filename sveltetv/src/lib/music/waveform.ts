// SPDX-License-Identifier: AGPL-3.0-only
//
// The seek bar's waveform (DESIGN.md Music), drawn once per track into a
// texture the bar's two layers share: every bin a bar mirrored about the
// middle, its peak the faint outline and its RMS the solid body. Tinted, the
// same texture is the quiet unplayed part and the accent played part, so
// playing moves only a clip's width, never a redraw.

import { renderer } from "svelte-tv-native";
import type { Waveform } from "./engine.svelte.js";

export interface Bar { x: number; width: number; peak: number; body: number }

/** A hairline, so silence still reads as the bar. */
const MIN = 2;

/** Each bin as a bar `width` × `height` would draw it: where it starts, how wide, and its peak and body heights. */
export function waveformBars(wave: Pick<Waveform, "peaks" | "rms">, width: number, height: number): Bar[] {
  const count = Math.min(wave.peaks.length, wave.rms.length);
  const step = width / count;
  // A gap between bars where there's room for one; packed solid where there isn't.
  const gap = step >= 4 ? Math.max(1, step * 0.28) : 0;
  const bars: Bar[] = [];
  for (let index = 0; index < count; index++) {
    const peak = Math.max(MIN, ((wave.peaks[index] ?? 0) / 255) * height);
    const body = Math.max(MIN, Math.min(peak, ((wave.rms[index] ?? 0) / 255) * height));
    bars.push({ x: index * step + gap / 2, width: step - gap, peak, body });
  }
  return bars;
}

/**
 * How far one press of Left or Right carries the scrub head: five seconds,
 * then more the longer the key is held, so a held key crosses a track in a
 * few seconds whatever the remote's repeat rate.
 */
export function scrubStep(repeats: number): number {
  if (repeats < 6) return 5_000;
  if (repeats < 16) return 10_000;
  return 20_000;
}

const textures = new Map<string, unknown>();

/** The waveform drawn white on clear at `width` × `height` design pixels (`ratio` device pixels each), kept per key. */
export function waveformTexture(key: string, wave: Pick<Waveform, "peaks" | "rms">, width: number, height: number, ratio: number): unknown {
  const known = textures.get(key);
  if (known) return known;
  if (!renderer || typeof document === "undefined") return null;
  const bars = waveformBars(wave, width, height);
  const image = (): ImageData | null => {
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(width * ratio));
    canvas.height = Math.max(1, Math.round(height * ratio));
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    ctx.scale(ratio, ratio);
    const middle = height / 2;
    // Peaks are the outline, faint; the RMS the body, solid. Both mirrored about the middle.
    ctx.fillStyle = "rgba(255,255,255,0.42)";
    for (const bar of bars) ctx.fillRect(bar.x, middle - bar.peak / 2, bar.width, bar.peak);
    ctx.fillStyle = "#ffffff";
    for (const bar of bars) ctx.fillRect(bar.x, middle - bar.body / 2, bar.width, bar.body);
    return ctx.getImageData(0, 0, canvas.width, canvas.height);
  };
  const texture = renderer.createTexture("ImageTexture", { src: image, key: `waveform:${key}` });
  textures.set(key, texture);
  // One per track played; a session's worth is plenty.
  if (textures.size > 24) textures.delete(textures.keys().next().value!);
  return texture;
}
