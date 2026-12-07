// SPDX-License-Identifier: AGPL-3.0-only

export const sideSheet = { travel: 48, duration: 360, scrim: 200 } as const;

export const prefersReducedMotion = () => typeof matchMedia === "function" &&
  matchMedia("(prefers-reduced-motion: reduce)").matches;
