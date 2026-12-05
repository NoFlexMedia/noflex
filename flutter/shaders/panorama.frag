// SPDX-License-Identifier: AGPL-3.0-only
//
// A panorama or photo sphere seen from inside, as the web's
// `PanoramaView.svelte` draws it: the picture is equirectangular, covering
// `uSpan` radians across and up, and each pixel looks out along its ray.

#version 460 core
#include <flutter/runtime_effect.glsl>

precision highp float;

uniform vec2 uSize;
// Yaw and pitch, in radians.
uniform vec2 uLook;
// The vertical field of view, in radians.
uniform float uFov;
uniform vec2 uSpan;
uniform sampler2D uImage;

out vec4 fragColor;

const float PI = 3.141592653589793;

void main() {
  vec2 p = FlutterFragCoord().xy;
  vec2 ndc = vec2(p.x / uSize.x * 2.0 - 1.0, 1.0 - p.y / uSize.y * 2.0);
  float t = tan(uFov * 0.5);
  vec3 dir = normalize(vec3(ndc.x * t * uSize.x / uSize.y, ndc.y * t, -1.0));
  float cp = cos(uLook.y);
  float sp = sin(uLook.y);
  dir = vec3(dir.x, dir.y * cp - dir.z * sp, dir.y * sp + dir.z * cp);
  float cy = cos(uLook.x);
  float sy = sin(uLook.x);
  dir = vec3(dir.x * cy - dir.z * sy, dir.y, dir.x * sy + dir.z * cy);
  float lon = atan(dir.x, -dir.z);
  float lat = asin(clamp(dir.y, -1.0, 1.0));
  vec2 uv = vec2(0.5 + lon / uSpan.x, 0.5 - lat / uSpan.y);
  if (uSpan.x >= 2.0 * PI - 0.001) {
    uv.x = fract(uv.x);
  }
  if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
    fragColor = vec4(0.0, 0.0, 0.0, 1.0);
    return;
  }
  fragColor = vec4(texture(uImage, uv).rgb, 1.0);
}
