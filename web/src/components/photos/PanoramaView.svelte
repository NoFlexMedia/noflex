<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  /**
   * A panorama or photo sphere seen from inside: `src` is the picture,
   * taken as equirectangular. A 2:1 picture is the whole sphere; a wider
   * one wraps all the way round and covers less up and down, a narrower one
   * covers less of the way round. Drag to look about, scroll or pinch to
   * zoom, arrow keys to turn.
   */
  let { src, label = "Panorama" } = $props();

  const VERTEX = "attribute vec2 a; void main() { gl_Position = vec4(a, 0.0, 1.0); }";
  const FRAGMENT = `
precision highp float;
uniform sampler2D uImage;
uniform vec2 uSize;
uniform vec2 uLook;
uniform float uFov;
uniform vec2 uSpan;
const float PI = 3.141592653589793;
void main() {
  vec2 ndc = gl_FragCoord.xy / uSize * 2.0 - 1.0;
  float t = tan(uFov * 0.5);
  vec3 dir = normalize(vec3(ndc.x * t * uSize.x / uSize.y, ndc.y * t, -1.0));
  float cp = cos(uLook.y), sp = sin(uLook.y);
  dir = vec3(dir.x, dir.y * cp - dir.z * sp, dir.y * sp + dir.z * cp);
  float cy = cos(uLook.x), sy = sin(uLook.x);
  dir = vec3(dir.x * cy - dir.z * sy, dir.y, dir.x * sy + dir.z * cy);
  float lon = atan(dir.x, -dir.z);
  float lat = asin(clamp(dir.y, -1.0, 1.0));
  vec2 uv = vec2(0.5 + lon / uSpan.x, 0.5 - lat / uSpan.y);
  if (uSpan.x >= 2.0 * PI - 0.001) uv.x = fract(uv.x);
  if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) { gl_FragColor = vec4(0.0, 0.0, 0.0, 1.0); return; }
  gl_FragColor = vec4(texture2D(uImage, uv).rgb, 1.0);
}`;

  let canvas = $state();
  let width = $state(0);
  let height = $state(0);
  let ready = $state(false);
  let failure = $state("");
  let view = { yaw: 0, pitch: 0, fov: (75 * Math.PI) / 180 };
  let span = [2 * Math.PI, Math.PI];
  let gl = null;
  let uniforms = {};
  let frame = 0;

  function draw() {
    frame = 0;
    if (!gl || !ready) return;
    const ratio = Math.min(window.devicePixelRatio || 1, 2);
    const w = Math.max(1, Math.round(width * ratio)), h = Math.max(1, Math.round(height * ratio));
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
    gl.viewport(0, 0, w, h);
    gl.uniform2f(uniforms.size, w, h);
    gl.uniform2f(uniforms.look, view.yaw, view.pitch);
    gl.uniform1f(uniforms.fov, view.fov);
    gl.uniform2f(uniforms.span, span[0], span[1]);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }
  const redraw = () => { if (!frame) frame = requestAnimationFrame(draw); };

  /** Keep the view on the picture: up and down always, round only when it doesn't wrap. */
  function settle() {
    const halfV = view.fov / 2;
    const maxPitch = Math.max(0, span[1] / 2 - halfV * 0.6);
    view.pitch = Math.max(-maxPitch, Math.min(maxPitch, view.pitch));
    if (span[0] < 2 * Math.PI - 0.001) {
      const maxYaw = Math.max(0, span[0] / 2 - halfV * 0.6);
      view.yaw = Math.max(-maxYaw, Math.min(maxYaw, view.yaw));
    }
    redraw();
  }

  $effect(() => {
    if (!canvas) return;
    const controller = new AbortController();
    gl = canvas.getContext("webgl", { antialias: false });
    if (!gl) { failure = "This browser can’t draw panoramas."; return; }
    const shader = (type, source) => {
      const made = gl.createShader(type);
      gl.shaderSource(made, source);
      gl.compileShader(made);
      return made;
    };
    const program = gl.createProgram();
    gl.attachShader(program, shader(gl.VERTEX_SHADER, VERTEX));
    gl.attachShader(program, shader(gl.FRAGMENT_SHADER, FRAGMENT));
    gl.linkProgram(program);
    gl.useProgram(program);
    const buffer = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const at = gl.getAttribLocation(program, "a");
    gl.enableVertexAttribArray(at);
    gl.vertexAttribPointer(at, 2, gl.FLOAT, false, 0, 0);
    uniforms = {
      size: gl.getUniformLocation(program, "uSize"),
      look: gl.getUniformLocation(program, "uLook"),
      fov: gl.getUniformLocation(program, "uFov"),
      span: gl.getUniformLocation(program, "uSpan"),
    };
    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    const largest = gl.getParameter(gl.MAX_TEXTURE_SIZE);
    (async () => {
      const response = await fetch(src, { signal: controller.signal });
      if (!response.ok) throw new Error(`The panorama didn’t load (${response.status}).`);
      const blob = await response.blob();
      let bitmap = await createImageBitmap(blob);
      if (bitmap.width > largest || bitmap.height > largest) {
        // Past what the GPU takes: shrink to fit, keeping its shape.
        const scale = largest / Math.max(bitmap.width, bitmap.height);
        const [w, h] = [Math.floor(bitmap.width * scale), Math.floor(bitmap.height * scale)];
        bitmap.close();
        bitmap = await createImageBitmap(blob, { resizeWidth: w, resizeHeight: h, resizeQuality: "high" });
      }
      if (controller.signal.aborted) return bitmap.close();
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB, gl.RGB, gl.UNSIGNED_BYTE, bitmap);
      const aspect = bitmap.width / bitmap.height;
      span = aspect >= 2 ? [2 * Math.PI, (2 * Math.PI) / aspect] : [Math.PI * aspect, Math.PI];
      bitmap.close();
      ready = true;
      settle();
    })().catch((cause) => { if (!controller.signal.aborted) failure = cause.message; });
    return () => {
      controller.abort();
      cancelAnimationFrame(frame);
      frame = 0;
      gl?.getExtension("WEBGL_lose_context")?.loseContext();
      gl = null;
    };
  });

  $effect(() => { width; height; redraw(); });

  // ---- Looking about ----
  const pointers = new Map();
  let pinch = null;
  function down(event) {
    canvas.setPointerCapture(event.pointerId);
    pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    if (pointers.size === 2) {
      const [a, b] = [...pointers.values()];
      pinch = { distance: Math.hypot(a.x - b.x, a.y - b.y), fov: view.fov };
    }
  }
  function move(event) {
    const last = pointers.get(event.pointerId);
    if (!last) return;
    const now = { x: event.clientX, y: event.clientY };
    pointers.set(event.pointerId, now);
    if (pinch && pointers.size === 2) {
      const [a, b] = [...pointers.values()];
      zoomTo(pinch.fov * (pinch.distance / Math.max(1, Math.hypot(a.x - b.x, a.y - b.y))));
      return;
    }
    // A drag across the whole height turns by the field of view: what's under the finger stays under it.
    const perPixel = view.fov / Math.max(1, height);
    view.yaw -= (now.x - last.x) * perPixel;
    view.pitch += (now.y - last.y) * perPixel;
    settle();
  }
  function up(event) {
    pointers.delete(event.pointerId);
    if (pointers.size < 2) pinch = null;
  }
  function zoomTo(fov) {
    view.fov = Math.max((25 * Math.PI) / 180, Math.min((100 * Math.PI) / 180, fov));
    settle();
  }
  function wheel(event) {
    event.preventDefault();
    zoomTo(view.fov * Math.exp(event.deltaY * 0.0015));
  }
  function key(event) {
    const step = view.fov / 8;
    if (event.key === "ArrowLeft") view.yaw -= step;
    else if (event.key === "ArrowRight") view.yaw += step;
    else if (event.key === "ArrowUp") view.pitch += step;
    else if (event.key === "ArrowDown") view.pitch -= step;
    else if (event.key === "+" || event.key === "=") return zoomTo(view.fov * 0.85);
    else if (event.key === "-") return zoomTo(view.fov / 0.85);
    else return;
    // Arrows look about here instead of stepping to the next photo.
    event.preventDefault();
    event.stopPropagation();
    settle();
  }
</script>

<div class="pano" bind:clientWidth={width} bind:clientHeight={height}>
  <canvas
    bind:this={canvas}
    class:ready
    tabindex="0"
    aria-label={`${label}: drag to look around`}
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={up}
    onwheel={wheel}
    onkeydown={key}
  ></canvas>
  {#if failure}<p class="error" role="alert">{failure}</p>{:else if !ready}<div class="loading" aria-busy="true"><span class="spinner"></span></div>{/if}
</div>

<style>
  .pano { position: absolute; inset: 0; }
  canvas { display: block; width: 100%; height: 100%; touch-action: none; cursor: grab; opacity: 0; transition: opacity 260ms var(--ease-out); outline: none; }
  canvas:active { cursor: grabbing; }
  canvas.ready { opacity: 1; }
  .loading, .error { position: absolute; inset: 0; display: grid; place-items: center; color: var(--text-2); pointer-events: none; }
</style>
