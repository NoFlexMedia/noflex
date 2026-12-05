// SPDX-License-Identifier: AGPL-3.0-only
//
// Draws an edit recipe live on a canvas with WebGL, by the same formulas
// the server renders the Edited picture with. They're written out once, in
// `backend/crates/noflex-server/src/photos/edit.rs` ("The math"); change
// both together. The server's golden test picture is the check that they
// agree.

import { FULL, type Crop, type Recipe, outputSize, turned } from "./recipe.js";

const VERTEX = `
attribute vec2 aCorner;
void main() { gl_Position = vec4(aCorner, 0.0, 1.0); }
`;

const FRAGMENT = `
precision highp float;
uniform sampler2D uImage;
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

float toLinear(float x) { return x <= 0.04045 ? x / 12.92 : pow((x + 0.055) / 1.055, 2.4); }
float toSrgb(float l) { return l <= 0.0031308 ? 12.92 * l : 1.055 * pow(l, 1.0 / 2.4) - 0.055; }

void main() {
  vec2 uv = vec2(gl_FragCoord.x / uOut.x, 1.0 - gl_FragCoord.y / uOut.y);
  vec2 frame = uCrop.xy + uv * uCrop.zw;
  if (uPlain > 0.5) { gl_FragColor = vec4(texture2D(uImage, uv).rgb, 1.0); return; }
  vec2 c = uTurned * 0.5;
  vec2 d = frame * uTurned - c;
  vec2 q = vec2(c.x + uSinCos.y * d.x + uSinCos.x * d.y, c.y - uSinCos.x * d.x + uSinCos.y * d.y);
  vec2 st = q / uTurned;
  if (uFlip.x > 0.5) st.x = 1.0 - st.x;
  if (uFlip.y > 0.5) st.y = 1.0 - st.y;
  vec2 ab = st;
  if (uTurns > 2.5) ab = vec2(1.0 - st.y, st.x);
  else if (uTurns > 1.5) ab = vec2(1.0 - st.x, 1.0 - st.y);
  else if (uTurns > 0.5) ab = vec2(st.y, 1.0 - st.x);
  vec3 x = texture2D(uImage, ab).rgb;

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
  if (uOutside > 0.5 && (ab.x < 0.0 || ab.x > 1.0 || ab.y < 0.0 || ab.y > 1.0)) x *= 0.22;
  gl_FragColor = vec4(clamp(x, 0.0, 1.0), 1.0);
}
`;

export interface DrawOptions {
  /** Draw the whole straightened frame rather than the crop, for cropping. */
  wholeFrame?: boolean;
  /** Draw the source as it is, for comparing. */
  plain?: boolean;
}

/** One canvas drawing one picture by recipe. */
export class EditCanvas {
  readonly canvas: HTMLCanvasElement;
  #gl: WebGLRenderingContext;
  #program: WebGLProgram;
  #texture: WebGLTexture;
  #uniforms = new Map<string, WebGLUniformLocation | null>();
  width = 0;
  height = 0;

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;
    const gl = canvas.getContext("webgl", { preserveDrawingBuffer: true, premultipliedAlpha: false, antialias: false });
    if (!gl) throw new Error("This browser can’t draw with WebGL, which the editor needs.");
    this.#gl = gl;
    const shader = (type: number, source: string) => {
      const made = gl.createShader(type)!;
      gl.shaderSource(made, source);
      gl.compileShader(made);
      if (!gl.getShaderParameter(made, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(made) ?? "shader");
      return made;
    };
    const program = gl.createProgram()!;
    gl.attachShader(program, shader(gl.VERTEX_SHADER, VERTEX));
    gl.attachShader(program, shader(gl.FRAGMENT_SHADER, FRAGMENT));
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) ?? "program");
    gl.useProgram(program);
    this.#program = program;
    const corners = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, corners);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const at = gl.getAttribLocation(program, "aCorner");
    gl.enableVertexAttribArray(at);
    gl.vertexAttribPointer(at, 2, gl.FLOAT, false, 0, 0);
    this.#texture = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, this.#texture);
    // LINEAR and CLAMP_TO_EDGE are the server's bilinear sample, clamped.
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  }

  #uniform(name: string) {
    if (!this.#uniforms.has(name)) this.#uniforms.set(name, this.#gl.getUniformLocation(this.#program, name));
    return this.#uniforms.get(name) ?? null;
  }

  /** The picture to draw, upright as the server reads the original. */
  setSource(source: ImageBitmap | HTMLImageElement | HTMLCanvasElement) {
    const gl = this.#gl;
    gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB, gl.RGB, gl.UNSIGNED_BYTE, source);
    this.width = source.width;
    this.height = source.height;
  }

  /** Draw `recipe`, sizing the canvas to what it makes from the source. */
  draw(recipe: Recipe, options: DrawOptions = {}) {
    if (!this.width) return;
    const gl = this.#gl;
    const shown: Crop = recipe.crop ?? FULL;
    const crop = options.wholeFrame ? FULL : shown;
    const [outW, outH] = options.plain
      ? [this.width, this.height]
      : outputSize({ ...recipe, crop }, this.width, this.height);
    if (this.canvas.width !== outW || this.canvas.height !== outH) {
      this.canvas.width = outW;
      this.canvas.height = outH;
    }
    gl.viewport(0, 0, outW, outH);
    const [tw, th] = turned(recipe, this.width, this.height);
    const theta = (recipe.straighten * Math.PI) / 180;
    const a = recipe.adjustments;
    const exposure = 2 ** (2 * a.exposure);
    const set2 = (name: string, x: number, y: number) => gl.uniform2f(this.#uniform(name), x, y);
    const set4 = (name: string, x: number, y: number, z: number, w: number) => gl.uniform4f(this.#uniform(name), x, y, z, w);
    gl.uniform1f(this.#uniform("uPlain"), options.plain ? 1 : 0);
    set2("uOut", outW, outH);
    set4("uCrop", crop.x, crop.y, crop.width, crop.height);
    set4("uShown", shown.x, shown.y, shown.width, shown.height);
    set2("uTurned", tw, th);
    set2("uSinCos", Math.sin(theta), Math.cos(theta));
    gl.uniform1f(this.#uniform("uTurns"), recipe.rotate % 4);
    set2("uFlip", recipe.flipHorizontal ? 1 : 0, recipe.flipVertical ? 1 : 0);
    gl.uniform3f(
      this.#uniform("uGains"),
      exposure * 2 ** (0.25 * a.warmth + 0.125 * a.tint),
      exposure * 2 ** (-0.25 * a.tint),
      exposure * 2 ** (-0.25 * a.warmth + 0.125 * a.tint),
    );
    set4("uTone", a.shadows, a.highlights, 1 + 0.75 * a.contrast, 1 + a.saturation);
    const [shownW, shownH] = outputSize({ ...recipe, crop: shown }, this.width, this.height);
    set2("uVignette", a.vignette, shownW / shownH);
    gl.uniform1f(this.#uniform("uOutside"), options.wholeFrame ? 1 : 0);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  dispose() {
    this.#gl.deleteTexture(this.#texture);
    this.#gl.deleteProgram(this.#program);
    this.#gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}

/** Fetch a picture as a bitmap for drawing, upright and without colour management. */
export async function loadBitmap(url: string, signal?: AbortSignal): Promise<ImageBitmap> {
  const response = await fetch(url, { signal });
  if (!response.ok) throw new Error(`The picture didn’t load (${response.status}).`);
  return createImageBitmap(await response.blob(), { imageOrientation: "none", colorSpaceConversion: "none", premultiplyAlpha: "none" });
}
