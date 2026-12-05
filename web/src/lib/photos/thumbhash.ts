// SPDX-License-Identifier: AGPL-3.0-only
//
// Decoding a ThumbHash (https://evanw.github.io/thumbhash/) into pixels, for
// a blurred stand-in while a thumbnail loads. The CSP allows no `data:`
// images, so callers paint these onto a canvas.

export interface Decoded { w: number; h: number; rgba: Uint8ClampedArray<ArrayBuffer> }

/** The hash's base64 as bytes; null for anything that isn't base64. */
export function hashBytes(base64: string): Uint8Array | null {
  try {
    return Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
  } catch {
    return null;
  }
}

/** Width over height, as the hash recorded it. */
export function hashAspect(hash: Uint8Array): number {
  const header = hash[3] ?? 0;
  const hasAlpha = (hash[2] ?? 0) & 0x80;
  const landscape = (hash[4] ?? 0) & 0x80;
  const lx = landscape ? (hasAlpha ? 5 : 7) : header & 7;
  const ly = landscape ? header & 7 : hasAlpha ? 5 : 7;
  return lx / ly;
}

/** At most 32 pixels a side; the browser blurs it up. */
export function decodeThumbHash(hash: Uint8Array): Decoded | null {
  if (hash.length < 6) return null;
  const at = (i: number) => hash[i] ?? 0;
  const { PI, min, max, cos, round } = Math;
  const header24 = at(0) | (at(1) << 8) | (at(2) << 16);
  const header16 = at(3) | (at(4) << 8);
  const lDc = (header24 & 63) / 63;
  const pDc = ((header24 >> 6) & 63) / 31.5 - 1;
  const qDc = ((header24 >> 12) & 63) / 31.5 - 1;
  const lScale = ((header24 >> 18) & 31) / 31;
  const hasAlpha = header24 >> 23;
  const pScale = ((header16 >> 3) & 63) / 63;
  const qScale = ((header16 >> 9) & 63) / 63;
  const landscape = header16 >> 15;
  const lx = max(3, landscape ? (hasAlpha ? 5 : 7) : header16 & 7);
  const ly = max(3, landscape ? header16 & 7 : hasAlpha ? 5 : 7);
  const aDc = hasAlpha ? (at(5) & 15) / 15 : 1;
  const aScale = (at(5) >> 4) / 15;

  // The varying factors, saturation boosted 1.25 times against quantization.
  const start = hasAlpha ? 6 : 5;
  let index = 0;
  const channel = (nx: number, ny: number, scale: number) => {
    const ac: number[] = [];
    for (let cy = 0; cy < ny; cy++) {
      for (let cx = cy ? 0 : 1; cx * ny < nx * (ny - cy); cx++) {
        const byte = at(start + (index >> 1));
        ac.push((((byte >> ((index++ & 1) << 2)) & 15) / 7.5 - 1) * scale);
      }
    }
    return ac;
  };
  const lAc = channel(lx, ly, lScale);
  const pAc = channel(3, 3, pScale * 1.25);
  const qAc = channel(3, 3, qScale * 1.25);
  const aAc = hasAlpha ? channel(5, 5, aScale) : [];

  const ratio = hashAspect(hash);
  const w = round(ratio > 1 ? 32 : 32 * ratio);
  const h = round(ratio > 1 ? 32 / ratio : 32);
  const rgba = new Uint8ClampedArray(new ArrayBuffer(w * h * 4));
  // Every index below is in range by construction; `noUncheckedIndexedAccess` can't see it.
  const fx: number[] = [];
  const fy: number[] = [];
  for (let y = 0, i = 0; y < h; y++) {
    for (let x = 0; x < w; x++, i += 4) {
      let l = lDc, p = pDc, q = qDc, a = aDc;
      for (let cx = 0, n = max(lx, hasAlpha ? 5 : 3); cx < n; cx++) fx[cx] = cos((PI / w) * (x + 0.5) * cx);
      for (let cy = 0, n = max(ly, hasAlpha ? 5 : 3); cy < n; cy++) fy[cy] = cos((PI / h) * (y + 0.5) * cy);
      for (let cy = 0, j = 0; cy < ly; cy++) {
        for (let cx = cy ? 0 : 1, fy2 = fy[cy]! * 2; cx * ly < lx * (ly - cy); cx++, j++) l += lAc[j]! * fx[cx]! * fy2;
      }
      for (let cy = 0, j = 0; cy < 3; cy++) {
        for (let cx = cy ? 0 : 1, fy2 = fy[cy]! * 2; cx < 3 - cy; cx++, j++) {
          const f = fx[cx]! * fy2;
          p += pAc[j]! * f;
          q += qAc[j]! * f;
        }
      }
      if (hasAlpha) {
        for (let cy = 0, j = 0; cy < 5; cy++) {
          for (let cx = cy ? 0 : 1, fy2 = fy[cy]! * 2; cx < 5 - cy; cx++, j++) a += aAc[j]! * fx[cx]! * fy2;
        }
      }
      const b = l - (2 / 3) * p;
      const r = (3 * l - b + q) / 2;
      const g = r - q;
      rgba[i] = max(0, 255 * min(1, r));
      rgba[i + 1] = max(0, 255 * min(1, g));
      rgba[i + 2] = max(0, 255 * min(1, b));
      rgba[i + 3] = max(0, 255 * min(1, a));
    }
  }
  return { w, h, rgba };
}

/** Svelte action: paint `hash` (base64) onto the canvas it's on. */
export function thumbhash(canvas: HTMLCanvasElement, hash: string | null | undefined) {
  const paint = (value: string | null | undefined) => {
    const bytes = value ? hashBytes(value) : null;
    const decoded = bytes && decodeThumbHash(bytes);
    if (!decoded) return;
    canvas.width = decoded.w;
    canvas.height = decoded.h;
    canvas.getContext("2d")?.putImageData(new ImageData(decoded.rgba, decoded.w, decoded.h), 0, 0);
  };
  paint(hash);
  return { update: paint };
}
