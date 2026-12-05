// SPDX-License-Identifier: AGPL-3.0-only
//
// Draws an edit recipe live, by the same formulas the server renders the
// Edited picture with. They're written out once, in
// `backend/crates/noflex-server/src/photos/edit.rs` ("The math"), and the
// web's `web/src/lib/photos/edit/render.ts` draws them too; change all three
// together. `lib/features/photos/editor/recipe.dart` (`EditUniforms`) sets
// the uniforms, in this order.

#version 460 core
#include <flutter/runtime_effect.glsl>

precision highp float;

uniform vec2 uOut;
uniform vec4 uCrop;
uniform vec4 uShown;
uniform vec2 uTurned;
uniform vec2 uSinCos;
uniform float uTurns;
uniform vec2 uFlip;
uniform vec3 uGains;
uniform vec4 uTone;
uniform vec2 uVignette;
uniform float uOutside;
uniform float uPlain;
uniform sampler2D uImage;

out vec4 fragColor;

float toLinear(float x) {
  return x <= 0.04045 ? x / 12.92 : pow((x + 0.055) / 1.055, 2.4);
}

float toSrgb(float l) {
  return l <= 0.0031308 ? 12.92 * l : 1.055 * pow(l, 1.0 / 2.4) - 0.055;
}

void main() {
  vec2 uv = FlutterFragCoord().xy / uOut;
  if (uPlain > 0.5) {
    fragColor = vec4(texture(uImage, uv).rgb, 1.0);
    return;
  }
  vec2 frame = uCrop.xy + uv * uCrop.zw;
  vec2 c = uTurned * 0.5;
  vec2 d = frame * uTurned - c;
  vec2 q = vec2(c.x + uSinCos.y * d.x + uSinCos.x * d.y,
                c.y - uSinCos.x * d.x + uSinCos.y * d.y);
  vec2 st = q / uTurned;
  if (uFlip.x > 0.5) st.x = 1.0 - st.x;
  if (uFlip.y > 0.5) st.y = 1.0 - st.y;
  vec2 ab = st;
  if (uTurns > 2.5) {
    ab = vec2(1.0 - st.y, st.x);
  } else if (uTurns > 1.5) {
    ab = vec2(1.0 - st.x, 1.0 - st.y);
  } else if (uTurns > 0.5) {
    ab = vec2(st.y, 1.0 - st.x);
  }
  vec3 x = texture(uImage, clamp(ab, 0.0, 1.0)).rgb;

  vec3 l = vec3(toLinear(x.r), toLinear(x.g), toLinear(x.b)) * uGains;
  l = clamp(l, 0.0, 1.0);
  x = vec3(toSrgb(l.r), toSrgb(l.g), toSrgb(l.b));
  vec3 inv = 1.0 - x;
  x = x + 0.9 * uTone.x * x * inv * inv + 0.9 * uTone.y * x * x * inv;
  x = (x - 0.5) * uTone.z + 0.5;
  float luma = dot(x, vec3(0.2126, 0.7152, 0.0722));
  x = luma + (x - luma) * uTone.w;
  if (uVignette.x != 0.0) {
    vec2 v = (frame - uShown.xy) / uShown.zw;
    vec2 dv = 2.0 * v - 1.0;
    float a2 = uVignette.y * uVignette.y;
    float rho = sqrt((dv.x * dv.x * a2 + dv.y * dv.y) / (a2 + 1.0));
    x *= 1.0 - 0.6 * uVignette.x * smoothstep(0.3, 1.0, rho);
  }
  if (uOutside > 0.5 && (ab.x < 0.0 || ab.x > 1.0 || ab.y < 0.0 || ab.y > 1.0)) {
    x *= 0.22;
  }
  fragColor = vec4(clamp(x, 0.0, 1.0), 1.0);
}
