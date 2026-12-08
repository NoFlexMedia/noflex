// SPDX-License-Identifier: AGPL-3.0-only
//
// The renderer's shaders, with the gradients dithered. An 8-bit framebuffer draws a
// dark gradient over a screen's width in a few dozen visible steps (the backdrop's
// ambient tint falls about 28 levels over 750 px), which a TV shows as bands.

import {
  defaultShaderLinearGradient,
  defaultShaderRadialGradient,
  registerDefaultShaderHolePunch,
  registerDefaultShaderRounded,
  registerDefaultShaderRoundedWithBorder,
  registerDefaultShaderRoundedWithBorderAndShadow,
  registerDefaultShaderRoundedWithShadow,
  registerDefaultShaderShadow,
} from "svelte-tv-native/shaders";

type Manager = Parameters<typeof registerDefaultShaderRounded>[0];
type Gradient = typeof defaultShaderLinearGradient;

/**
 * Half a level of noise either way, unscaled by alpha: blending rounds a pixel the
 * gradient leaves clear back to what was there, and spreads the steps of one it covers.
 * Interleaved gradient noise over a 64 px tile keeps its inputs small enough for
 * mediump (binary16), which some TV GPUs give fragment shaders.
 */
export const DITHER = "vec2 nfTile=mod(gl_FragCoord.xy,64.0);" +
  "float nfNoise=fract(52.9829189*fract(dot(nfTile,vec2(0.06711056,0.00583715))));" +
  "gl_FragColor.rgb+=(nfNoise-0.5)/255.0;";

/** `type` with DITHER at the end of its fragment shader's main(). */
export function dithered(type: Gradient): Gradient {
  const fragment = type.fragment;
  if (typeof fragment !== "function") return type;
  return {
    ...type,
    fragment: (ctx, props) => {
      const source = fragment(ctx, props);
      const end = source.lastIndexOf("}");
      return end < 0 ? source : source.slice(0, end) + DITHER + source.slice(end);
    },
  };
}

/** What `createRenderer` registers by default, with dithered gradients in place of the stock ones. */
export function registerShaders(manager: Manager) {
  registerDefaultShaderRounded(manager);
  registerDefaultShaderShadow(manager);
  registerDefaultShaderRoundedWithBorder(manager);
  registerDefaultShaderRoundedWithShadow(manager);
  registerDefaultShaderRoundedWithBorderAndShadow(manager);
  registerDefaultShaderHolePunch(manager);
  manager.registerShaderType("radialGradient", dithered(defaultShaderRadialGradient as unknown as Gradient));
  manager.registerShaderType("linearGradient", dithered(defaultShaderLinearGradient));
}
