// SPDX-License-Identifier: AGPL-3.0-only
//
// The renderer's linear gradient, dithered. The backdrop's tint fades across most of
// the screen through a few dozen 8-bit levels, which a TV draws as visible bands. A
// 4×4 Bayer offset under one level, per device pixel, spreads each step into the next.
// Ordered rather than hashed noise: it holds at mediump, where a TV GPU's fragments
// may run, and stays still from frame to frame.

import { LinearGradient } from "@solidtv/renderer/shaders";

const BAYER = "float bayer2(vec2 a){a=floor(a);return fract(dot(a,vec2(0.5,a.y*0.75)));}";
const OFFSET = "gl_FragColor.rgb+=(bayer2(0.5*gl_FragCoord.xy)*0.25+bayer2(gl_FragCoord.xy)-0.46875)/255.0;";

type Fragment = (...args: unknown[]) => string;

export const DitheredLinearGradient: typeof LinearGradient = {
  ...LinearGradient,
  fragment: ((...args: unknown[]) => {
    const source = (LinearGradient.fragment as unknown as Fragment)(...args);
    return source.replace("void main(){", `${BAYER}\nvoid main(){`).replace(/\}$/, `${OFFSET}}`);
  }) as unknown as typeof LinearGradient.fragment,
};
