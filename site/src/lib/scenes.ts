// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Painted stand-ins for photos: a sky, a horizon and a sun, in CSS. The site
 * has no photos it may publish as someone's library, so its Photos demos draw
 * these instead.
 */
// A sun is [colour, position, radius as a fraction of the picture's shorter side, soft edge].
const scenes = {
  dusk: { sky: ["#22305e", "#c56b74 52%", "#f2a65e 64%"], ground: ["#3a2233 64%", "#140d18"], sun: ["#ffd9a0", "50% 60%", 0.13] },
  beach: { sky: ["#6fb7e8", "#cdeaf7 50%"], ground: ["#2f86ad 50%", "#4aa6c4 64%", "#e8d3a2 64%", "#d3b67c"], sun: ["#fffbe6", "30% 24%", 0.1] },
  forest: { sky: ["#b7d3c1", "#dfeadd 38%"], ground: ["#5d8a63 38%", "#2c4a33 70%", "#16261b"] },
  snow: { sky: ["#9fb4cc", "#dde6f0 46%"], ground: ["#7d8fa6 46%", "#f2f5f9 58%", "#c9d4e2"], sun: ["#ffffff", "22% 22%", 0.09] },
  city: { sky: ["#0b1030", "#2b2d63 62%"], ground: ["#151a2d 62%", "#0a0c14"], sun: ["#f3efd2", "30% 24%", 0.08] },
  meadow: { sky: ["#8fcbee", "#e2f2fa 54%"], ground: ["#a5c95f 54%", "#5f8a2e"], sun: ["#fff6cf", "20% 22%", 0.1] },
  desert: { sky: ["#f3b27a", "#fbe0bd 56%"], ground: ["#d98b4d 56%", "#a5592c"], sun: ["#fff3c7", "64% 44%", 0.12] },
  lake: { sky: ["#ffbf9f", "#ffd9c4 48%"], ground: ["#7a8fd6 48%", "#a7b8ea 60%", "#3e4f8f"], sun: ["#fff0d6", "40% 38%", 0.09] },
  lavender: { sky: ["#c4b0e0", "#f0e3f2 50%"], ground: ["#8a6bb8 50%", "#4a3770"] },
  autumn: { sky: ["#f0c27e", "#f6dcb0 44%"], ground: ["#c4612f 44%", "#7a2f17 74%", "#3f170b"] },
  aurora: { sky: ["#061219", "#0f3a3a 40%", "#164b3b 52%"], ground: ["#0b1a1f 64%", "#04090c"], sun: ["rgb(120 255 190 / 0.45)", "60% 30%", 0.6, true] },
  harbor: { sky: ["#86a7c6", "#d2dde8 46%"], ground: ["#4f6c87 46%", "#6f8ca5 56%", "#2e4256"], sun: ["#fffdf0", "70% 26%", 0.08] },
} as const;

export type Scene = keyof typeof scenes;

/** The CSS `background` painting `name` on a picture `aspect` wide for each unit of height. */
export function scene(name: Scene, aspect = 1): string {
  const s: { sky: readonly string[]; ground: readonly string[]; sun?: readonly [string, string, number, boolean?] } = scenes[name];
  const sky = `linear-gradient(180deg, ${[...s.sky, ...s.ground].join(", ")})`;
  if (!s.sun) return sky;
  const [colour, at, radius, soft] = s.sun;
  // An ellipse sized in percent of each side draws a circle at any aspect.
  const r = radius * Math.min(aspect, 1);
  const size = `${((r / aspect) * 100).toFixed(2)}% ${(r * 100).toFixed(2)}%`;
  const edge = soft ? `transparent 100%` : `${colour} 92%, transparent 100%`;
  return `radial-gradient(ellipse ${size} at ${at}, ${colour}, ${edge}), ${sky}`;
}

/** A head and shoulders, for the People and pets demos. */
export function portrait(skin: string, shirt: string, backdrop: string): string {
  return `radial-gradient(circle at 50% 40%, ${skin} 17%, transparent 18%), radial-gradient(ellipse 42% 30% at 50% 100%, ${shirt} 98%, transparent 100%), ${backdrop}`;
}

/** A cat or dog's head, ears up. */
export function pet(fur: string, backdrop: string): string {
  const ear = (x: number) => `radial-gradient(ellipse 9% 14% at ${x}% 30%, ${fur} 96%, transparent 100%)`;
  return `${ear(35)}, ${ear(65)}, radial-gradient(ellipse 25% 22% at 50% 50%, ${fur} 97%, transparent 100%), radial-gradient(ellipse 34% 26% at 50% 100%, ${fur} 97%, transparent 100%), ${backdrop}`;
}
