// SPDX-License-Identifier: AGPL-3.0-only
//
// Design tokens, ported from web/src/app.css. The renderer takes 0xRRGGBBAA.
// Type and spacing are the web's scaled for a screen ten feet away.

import { Config } from "svelte-tv-native";
import { prefersReducedMotion } from "$motion";

export const color = {
  bg: 0x07080bff,
  bgRaised: 0x0c0e12ff,
  bgOverlay: 0x090a0ec7,
  surface: 0xffffff09,
  surface2: 0xffffff0f,
  surface3: 0xffffff1a,
  line: 0xffffff13,
  lineStrong: 0xffffff24,
  text: 0xf4f5f1ff,
  text2: 0xf4f5f1b3,
  text3: 0xf4f5f175,
  accent: 0xd4ff5aff,
  accentSoft: 0xd4ff5a24,
  accentInk: 0x10150aff,
  danger: 0xff6b6bff,
  dangerSoft: 0xff6b6b1f,
  warning: 0xffc164ff,
  warningSoft: 0xffc1641f,
  success: 0x6ee7a8ff,
  successSoft: 0x6ee7a81f,
  focus: 0xffffffff,
  light: 0xffffffff,
  lightInk: 0x0b0c0fff,
  // A studio's or network's logo tile by its tone: dark and colourful marks on soft white, mixed or unmeasured ones on mid grey.
  logoLight: 0xebeae5ff,
  logoMid: 0x74777eff,
  logoInk: 0x2b2d33ff,
  live: 0xff4d5eff,
  black: 0x000000ff,
  clear: 0x00000000,
} as const;

export const AMBIENT = 0x5a688cff;
export const radius = { xs: 8, s: 12, m: 16, l: 22, xl: 30, pill: 999 } as const;
export const type = { caption: 24, body: 28, lead: 32, title: 40, heading: 56, display: 84 } as const;
export const weight = { regular: 400, semibold: 600, bold: 700 } as const;

/**
 * Chips and badges (DESIGN.md): type, line, inset from edge to content (the
 * border is drawn inside it), icon and gap. Compact sits on cards and in
 * rows, regular on title pages and in sheets.
 */
export const chip = {
  compact: { font: 20, line: 24, insetY: 4, insetX: 14, icon: 20, gap: 8 },
  regular: { font: 24, line: 28, insetY: 5, insetX: 16, icon: 24, gap: 10 },
  border: 2,
} as const;
export const badge = { font: 20, line: 24, insetY: 3, insetX: 8 } as const;

/** Inter's cap height, which its figures share, as a fraction of the font size. */
export const CAP_HEIGHT = 2048 / 2816;
// The renderer centres the mean of the cap and x heights, including SDF padding.
const OPTICAL_ANCHOR = (34 + 26) / 2 / 42;
export const baselineIn = (fontSize: number, lineHeight: number) => (lineHeight + OPTICAL_ANCHOR * fontSize) / 2;

export const ease = { out: "cubic-bezier(0.16, 1, 0.3, 1)", inOut: "cubic-bezier(0.65, 0, 0.35, 1)", spring: "cubic-bezier(0.34, 1.56, 0.64, 1)" } as const;
export const duration = { fast: 140, base: 240, slow: 520 } as const;

// Keep the web's step and scale its 10px rise for TV; shorten the tail for the D-pad.
export const rolloutTiming = { rise: 14, step: 28, cap: 3, duration: 336 } as const;

export const theater = {
  dim: { duration: 700, easing: ease.inOut },
  controlsAfter: 450,
  controlsIn: { duration: duration.base, easing: ease.out },
  out: { duration: duration.base, easing: ease.inOut },
  up: { duration: duration.slow, easing: ease.out },
} as const;

export const motion = {
  out: { duration: duration.base, easing: ease.out },
  spring: { duration: duration.slow, easing: ease.spring },
  fast: { duration: duration.fast, easing: ease.out },
} as const;

/** Old engines and viewers who ask for less motion get an immediate focus change. */
export const richMotion = () => Config.animationsEnabled && typeof Proxy !== "undefined" &&
  !prefersReducedMotion();

/** Design space, fitted to the panel by the scene host. */
export const SCREEN = { width: 2133, height: 1200 } as const;
export const STAGE = { height: 1080, y: (SCREEN.height - 1080) / 2 } as const;
export const NAV_WIDTH = 112;
export const NAV_OPEN_WIDTH = 400;
/** Title-safe: TVs may overscan. */
export const GUTTER = 64;
export const NAV_FADE = 28;
/** Clear of the nav fade by more than a focused wide card reaches. */
export const PAGE_X = NAV_WIDTH + NAV_FADE + 28;
export const PAGE_WIDTH = SCREEN.width - PAGE_X;

export const POSTER = { width: 240, height: 360, total: 460 } as const;
/** Search's posters: smaller, so a screen of results holds more of them. */
export const COMPACT_POSTER = { width: 200, height: 300, total: 384 } as const;
export const WIDE = { width: 448, height: 252, total: 252 } as const;
/** An audiobook's cover is square. */
export const SQUARE = { width: 300, height: 300, total: 400 } as const;
export const RAIL_HEADING = 72;
export const RAIL_GAP = 32;
export const railHeight = (wide: boolean | "square" = false) => RAIL_HEADING + (wide === "square" ? SQUARE.total : wide ? WIDE.total : POSTER.total) + 48;
export const SHEET_WIDTH = 860;
export const SHEET_PAD = 40;
export const SHEET_ROW = 92;
export const OVERLAY_Z = 150;

/** First-to-last direction; the shader's π/2 runs right to left. */
export const toward = { down: 0, up: Math.PI, right: -Math.PI / 2 } as const;

export function gradient(colors: number[], angle: number, stops?: number[]) {
  return { colors, angle, stops: stops ?? colors.map((_, index) => index / (colors.length - 1)) };
}
