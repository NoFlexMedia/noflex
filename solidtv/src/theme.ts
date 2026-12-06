// SPDX-License-Identifier: AGPL-3.0-only
//
// Design tokens, ported from web/src/app.css. The renderer takes 0xRRGGBBAA, so
// the web's rgb(… / a) values are spelled out here, as flutter/lib/theme.dart does.
// Type and spacing are the web's scaled for a screen ten feet away.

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
  success: 0x6ee7a8ff,
  focus: 0xa5dcffff,
  light: 0xf4f5f1ff,
  lightInk: 0x0b0c0fff,
  live: 0xff4d5eff,
  black: 0x000000ff,
  clear: 0x00000000,
} as const;

/** The default page tint, until artwork gives it another. */
export const AMBIENT = 0x5a688cff;

export const radius = { xs: 8, s: 12, m: 16, l: 22, xl: 30, pill: 999 } as const;

/** The smallest size that reads across a room is `caption`. */
export const type = { caption: 24, body: 28, lead: 32, title: 40, heading: 56, display: 84 } as const;

export const weight = { regular: 400, semibold: 600, bold: 700 } as const;

/** Inter's cap height, which its figures share, as a fraction of the font size. */
export const CAP_HEIGHT = 2048 / 2816;
// The renderer's default ('optical') baseline centres the mean of the cap and x heights
// on a line's mid-line, reading them off the atlas's H and x with their SDF padding:
// 34 and 26 px at 42 in every weight `fonts.ts` loads, so taller than Inter's own.
const OPTICAL_ANCHOR = (34 + 26) / 2 / 42;

/** How far below the top of a line `lineHeight` tall the renderer puts the baseline. */
export const baselineIn = (fontSize: number, lineHeight: number) => (lineHeight + OPTICAL_ANCHOR * fontSize) / 2;

// `--ease-spring` is a linear() curve the renderer can't take; this overshoots the same way.
export const ease = { out: "cubic-bezier(0.16, 1, 0.3, 1)", inOut: "cubic-bezier(0.65, 0, 0.35, 1)", spring: "cubic-bezier(0.34, 1.56, 0.64, 1)" } as const;
export const duration = { fast: 140, base: 240, slow: 520 } as const;

/**
 * The lights going down as anything starts playing, and up again after (the web's and
 * the app's too). Starting, the page fades to the black of the video plane behind the
 * canvas, then the player's controls come up into it. Leaving, a black veil covers the
 * video and controls, the player goes, and the veil lifts off the page.
 */
export const theater = {
  dim: { duration: 700, easing: ease.inOut },
  /** When the controls come up, into the dim, and how. */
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

/**
 * The design space, 16:9, fitted to whatever the panel is, so sizes are 90% of what
 * they'd be in 1080p's: at 1920×1080, Home's hero hid all but the top of Continue watching.
 */
export const SCREEN = { width: 2133, height: 1200 } as const;
/**
 * The rows a screen composed top to bottom lays out in, centred on the screen: those
 * outside the app's pages (Connect, Login, Profiles), whose few parts would otherwise
 * crowd the top.
 */
export const STAGE = { height: 1080, y: (SCREEN.height - 1080) / 2 } as const;
/** Width of the collapsed navigation, which the page sits beside. */
export const NAV_WIDTH = 112;
export const NAV_OPEN_WIDTH = 400;
/** Title-safe: TVs may overscan, so nothing that matters goes nearer the edge. */
export const GUTTER = 64;
/** The nav's fade past its own width, so what scrolls under it dissolves rather than cuts off. */
export const NAV_FADE = 28;
/** Clear of the fade by more than a focused wide card reaches: its ring, grown, at the spring's peak (24). */
export const PAGE_X = NAV_WIDTH + NAV_FADE + 28;
export const PAGE_WIDTH = SCREEN.width - PAGE_X;

/** Which way a gradient's colors run, first to last. The shader's π/2 runs right to left, so name a way, never an angle. */
export const toward = { down: 0, up: Math.PI, right: -Math.PI / 2 } as const;

/** A linear gradient's shader props, its colors evenly spread unless given stops. */
export function gradient(colors: number[], angle: number, stops?: number[]) {
  return { colors, angle, stops: stops ?? colors.map((_, index) => index / (colors.length - 1)) };
}
