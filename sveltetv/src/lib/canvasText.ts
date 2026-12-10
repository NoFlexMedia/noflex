// SPDX-License-Identifier: AGPL-3.0-only
//
// Draws a run of text the atlases can't (`$lib/scripts.ts`) with the
// platform's fonts, white on clear, for a view to tint as text is tinted.
// Each distinct run is drawn once and kept as a texture.

import { renderer } from "svelte-tv-native";
import { readsRightToLeft, wrapLines } from "$lib/scripts.js";
import { SCREEN } from "$theme";

export interface TextRun {
  /** The texture's size in the design space: the widest line, and every line's height. */
  width: number;
  height: number;
  texture: unknown;
  rtl: boolean;
}

export interface RunStyle {
  fontSize: number;
  fontWeight: number;
  lineHeight: number;
  width: number;
  maxLines: number;
}

let context: CanvasRenderingContext2D | null | undefined;

function canvasContext(): CanvasRenderingContext2D | null {
  if (context !== undefined) return context;
  try {
    context = typeof document === "undefined" ? null : document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  } catch {
    context = null;
  }
  return context;
}

/** Whether runs can be drawn here: a 2D canvas, and a renderer to show them. */
export const canDrawRuns = (): boolean => !!canvasContext() && !!renderer;

const runs = new Map<string, TextRun>();
const FONTS = '"Noto Sans", Roboto, "Droid Sans Fallback", "LG Smart UI", system-ui, sans-serif';

// Drawn in the device pixels it covers, as artwork is asked for (`sized`).
export function pixelRatio(): number {
  if (typeof window === "undefined") return 1;
  const scale = Math.min((window.innerWidth || SCREEN.width) / SCREEN.width, (window.innerHeight || SCREEN.height) / SCREEN.height);
  return Math.min(2, scale * (globalThis.devicePixelRatio || 1));
}

/** `text` drawn by the platform's fonts, or null where it can't be. */
export function drawRun(text: string, style: RunStyle): TextRun | null {
  const ctx = canvasContext();
  if (!ctx || !renderer) return null;
  const ratio = pixelRatio();
  const key = `${ratio}|${style.fontSize}|${style.fontWeight}|${style.lineHeight}|${style.width}|${style.maxLines}|${text}`;
  const known = runs.get(key);
  if (known) return known;
  const font = `${style.fontWeight} ${style.fontSize}px ${FONTS}`;
  ctx.font = font;
  const lines = wrapLines(text, style.width, style.maxLines, (line) => ctx.measureText(line).width);
  if (!lines.length) return null;
  const rtl = readsRightToLeft(text);
  const width = Math.min(style.width, Math.ceil(Math.max(...lines.map((line) => ctx.measureText(line).width))));
  const height = lines.length * style.lineHeight;
  const image = (): ImageData | null => {
    const canvas = ctx.canvas;
    canvas.width = Math.max(1, Math.ceil(width * ratio));
    canvas.height = Math.max(1, Math.ceil(height * ratio));
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, width, height);
    ctx.font = font;
    ctx.fillStyle = "#ffffff";
    ctx.textBaseline = "middle";
    ctx.direction = rtl ? "rtl" : "ltr";
    ctx.textAlign = rtl ? "right" : "left";
    lines.forEach((line, index) => ctx.fillText(line, rtl ? width : 0, index * style.lineHeight + style.lineHeight / 2));
    return ctx.getImageData(0, 0, canvas.width, canvas.height);
  };
  const texture = renderer.createTexture("ImageTexture", { src: image, key: `text-run:${key}` });
  const run = { width, height, texture, rtl };
  runs.set(key, run);
  if (runs.size > 400) runs.delete(runs.keys().next().value!);
  return run;
}
