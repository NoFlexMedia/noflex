// SPDX-License-Identifier: AGPL-3.0-only
//
// A photo's edit recipe, as the server keeps it (`PhotoEditRecipe`), and
// the geometry the editor needs to change it. What each field does to the
// pixels is defined once, in `backend/crates/noflex-server/src/photos/edit.rs`;
// `render.ts` draws it the same way.

export interface Crop { x: number; y: number; width: number; height: number }

export interface Adjustments {
  exposure: number;
  contrast: number;
  highlights: number;
  shadows: number;
  saturation: number;
  warmth: number;
  tint: number;
  vignette: number;
}

export interface Trim { startMs: number; endMs: number | null }

export interface Recipe {
  rotate: number;
  flipHorizontal: boolean;
  flipVertical: boolean;
  straighten: number;
  crop: Crop | null;
  adjustments: Adjustments;
  filter: string | null;
  trim: Trim | null;
}

export const FULL: Crop = { x: 0, y: 0, width: 1, height: 1 };
export const MAX_STRAIGHTEN = 45;
const MIN_CROP = 0.02;

export const NEUTRAL: Adjustments = {
  exposure: 0, contrast: 0, highlights: 0, shadows: 0, saturation: 0, warmth: 0, tint: 0, vignette: 0,
};

export const ADJUSTMENTS: { key: keyof Adjustments; label: string }[] = [
  { key: "exposure", label: "Exposure" },
  { key: "contrast", label: "Contrast" },
  { key: "highlights", label: "Highlights" },
  { key: "shadows", label: "Shadows" },
  { key: "saturation", label: "Saturation" },
  { key: "warmth", label: "Warmth" },
  { key: "tint", label: "Tint" },
  { key: "vignette", label: "Vignette" },
];

/** Presets of the adjustments: picking one sets them, and the sliders carry on from there. */
export const FILTERS: { id: string; label: string; adjustments: Partial<Adjustments> }[] = [
  { id: "vivid", label: "Vivid", adjustments: { contrast: 0.2, saturation: 0.35, shadows: 0.1 } },
  { id: "warm", label: "Warm", adjustments: { warmth: 0.45, saturation: 0.1, highlights: -0.1 } },
  { id: "cool", label: "Cool", adjustments: { warmth: -0.45, tint: -0.1, contrast: 0.1 } },
  { id: "fade", label: "Fade", adjustments: { contrast: -0.35, shadows: 0.4, saturation: -0.2 } },
  { id: "mono", label: "Mono", adjustments: { saturation: -1, contrast: 0.15 } },
  { id: "noir", label: "Noir", adjustments: { saturation: -1, contrast: 0.55, shadows: -0.3, vignette: 0.5 } },
  { id: "vintage", label: "Vintage", adjustments: { warmth: 0.3, tint: 0.15, contrast: -0.15, saturation: -0.3, vignette: 0.35 } },
];

export function blank(): Recipe {
  return { rotate: 0, flipHorizontal: false, flipVertical: false, straighten: 0, crop: null, adjustments: { ...NEUTRAL }, filter: null, trim: null };
}

/** A recipe from what the server sent, filling in what it left out. */
export function fromServer(recipe: Partial<Recipe> | null | undefined): Recipe {
  const base = blank();
  if (!recipe) return base;
  return {
    rotate: recipe.rotate ?? 0,
    flipHorizontal: recipe.flipHorizontal ?? false,
    flipVertical: recipe.flipVertical ?? false,
    straighten: recipe.straighten ?? 0,
    crop: recipe.crop ? { x: recipe.crop.x, y: recipe.crop.y, width: recipe.crop.width, height: recipe.crop.height } : null,
    adjustments: { ...NEUTRAL, ...(recipe.adjustments ?? {}) },
    filter: recipe.filter ?? null,
    trim: recipe.trim ? { startMs: recipe.trim.startMs, endMs: recipe.trim.endMs ?? null } : null,
  };
}

/** The `PhotoEditRecipeInput` for saving. */
export function toInput(recipe: Recipe) {
  const round = (value: number) => Math.round(value * 1e4) / 1e4;
  const crop = recipe.crop && !isFull(recipe.crop) ? recipe.crop : null;
  return {
    rotate: recipe.rotate,
    flipHorizontal: recipe.flipHorizontal,
    flipVertical: recipe.flipVertical,
    straighten: round(recipe.straighten),
    crop: crop && { x: round(crop.x), y: round(crop.y), width: round(Math.min(crop.width, 1 - round(crop.x))), height: round(Math.min(crop.height, 1 - round(crop.y))) },
    adjustments: Object.fromEntries(Object.entries(recipe.adjustments).map(([key, value]) => [key, round(value)])),
    filter: recipe.filter,
    trim: recipe.trim,
  };
}

const isFull = (crop: Crop) => crop.x <= 1e-4 && crop.y <= 1e-4 && crop.width >= 1 - 1e-4 && crop.height >= 1 - 1e-4;

export function same(a: Recipe, b: Recipe): boolean {
  return JSON.stringify(toInput(a)) === JSON.stringify(toInput(b));
}

/** Whether a still's recipe changes anything at all. */
export function changesPixels(recipe: Recipe): boolean {
  return same(recipe, { ...blank(), trim: recipe.trim, filter: recipe.filter }) === false;
}

/** The turned frame's size for a source of `width` × `height`. */
export function turned(recipe: Recipe, width: number, height: number): [number, number] {
  return recipe.rotate % 2 ? [height, width] : [width, height];
}

/**
 * The source's normalized point the turned, flipped and straightened frame
 * shows at normalized `(s, t)`: steps 3 to 5 of the server's geometry.
 */
export function toSource(recipe: Recipe, width: number, height: number, s: number, t: number): [number, number] {
  const [tw, th] = turned(recipe, width, height);
  const theta = (recipe.straighten * Math.PI) / 180;
  const sin = Math.sin(theta), cos = Math.cos(theta);
  const dx = s * tw - tw / 2, dy = t * th - th / 2;
  let u = (tw / 2 + cos * dx + sin * dy) / tw;
  let v = (th / 2 - sin * dx + cos * dy) / th;
  if (recipe.flipHorizontal) u = 1 - u;
  if (recipe.flipVertical) v = 1 - v;
  switch (recipe.rotate % 4) {
    case 1: return [v, 1 - u];
    case 2: return [1 - u, 1 - v];
    case 3: return [1 - v, u];
    default: return [u, v];
  }
}

/** Whether every corner of `crop` shows the picture, not what's past its edge. */
export function inside(recipe: Recipe, width: number, height: number, crop: Crop): boolean {
  const slack = 1e-4;
  const corners: [number, number][] = [[crop.x, crop.y], [crop.x + crop.width, crop.y], [crop.x, crop.y + crop.height], [crop.x + crop.width, crop.y + crop.height]];
  return corners.every(([s, t]) => {
    const [a, b] = toSource(recipe, width, height, s, t);
    return a >= -slack && a <= 1 + slack && b >= -slack && b <= 1 + slack;
  });
}

/** `crop` shrunk about its centre until it shows only the picture. */
export function fit(recipe: Recipe, width: number, height: number, crop: Crop): Crop {
  const clamped = clampToFrame(crop);
  if (inside(recipe, width, height, clamped)) return clamped;
  const cx = clamped.x + clamped.width / 2, cy = clamped.y + clamped.height / 2;
  const scaled = (k: number) => ({ x: cx - (clamped.width * k) / 2, y: cy - (clamped.height * k) / 2, width: clamped.width * k, height: clamped.height * k });
  let lo = 0, hi = 1;
  for (let i = 0; i < 24; i++) {
    const mid = (lo + hi) / 2;
    if (inside(recipe, width, height, scaled(mid))) lo = mid;
    else hi = mid;
  }
  return scaled(lo);
}

export function clampToFrame(crop: Crop): Crop {
  const width = Math.min(1, Math.max(MIN_CROP, crop.width));
  const height = Math.min(1, Math.max(MIN_CROP, crop.height));
  return { x: Math.min(1 - width, Math.max(0, crop.x)), y: Math.min(1 - height, Math.max(0, crop.y)), width, height };
}

/**
 * The largest crop of `ratio` (width over height, in pixels) centred on
 * `around`'s centre, inside the frame; `null` ratio keeps `around`.
 */
export function withRatio(recipe: Recipe, width: number, height: number, around: Crop, ratio: number | null): Crop {
  if (ratio == null) return fit(recipe, width, height, around);
  const [tw, th] = turned(recipe, width, height);
  // In normalized units a crop of ratio r has width/height = r · th / tw.
  const shape = (ratio * th) / tw;
  let w = 1, h = w / shape;
  if (h > 1) { h = 1; w = shape; }
  const cx = around.x + around.width / 2, cy = around.y + around.height / 2;
  return fit(recipe, width, height, { x: cx - w / 2, y: cy - h / 2, width: w, height: h });
}

/** A quarter turn clockwise of everything, crop included. */
export function turnClockwise(recipe: Recipe): Recipe {
  const crop = recipe.crop ?? FULL;
  // A turn on top of a flip is the other flip under the turn.
  return {
    ...recipe,
    rotate: (recipe.rotate + 1) % 4,
    flipHorizontal: recipe.flipVertical,
    flipVertical: recipe.flipHorizontal,
    crop: { x: 1 - crop.y - crop.height, y: crop.x, width: crop.height, height: crop.width },
  };
}

/** Mirrored left to right, as it's seen now. */
export function mirror(recipe: Recipe, vertical = false): Recipe {
  const crop = recipe.crop ?? FULL;
  return {
    ...recipe,
    flipHorizontal: vertical ? recipe.flipHorizontal : !recipe.flipHorizontal,
    flipVertical: vertical ? !recipe.flipVertical : recipe.flipVertical,
    // A mirror turns a straighten the other way.
    straighten: -recipe.straighten,
    crop: vertical ? { ...crop, y: 1 - crop.y - crop.height } : { ...crop, x: 1 - crop.x - crop.width },
  };
}

/** The edited picture's size, as the server will make it from a source this size. */
export function outputSize(recipe: Recipe, width: number, height: number): [number, number] {
  const [tw, th] = turned(recipe, width, height);
  const crop = recipe.crop ?? FULL;
  return [Math.max(1, Math.round(crop.width * tw)), Math.max(1, Math.round(crop.height * th))];
}
