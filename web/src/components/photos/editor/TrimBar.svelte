<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Pause from "phosphor-svelte/lib/Pause";
  import Play from "phosphor-svelte/lib/Play";

  /**
   * A video, its poster showing until it plays, with the span it keeps
   * marked on a track below it. `trim` is
   * `{ startMs, endMs }` (null end runs to the end) or null for all of it;
   * dragging an end calls `onchange(trim)` and `oncommit()` when let go.
   * The video plays only the kept span.
   */
  let { src, poster = null, trim, onchange, oncommit } = $props();

  let video = $state();
  let duration = $state(0);
  let time = $state(0);
  let playing = $state(false);
  let track = $state();
  let drag = null;

  let start = $derived((trim?.startMs ?? 0) / 1000);
  let end = $derived(trim?.endMs != null ? trim.endMs / 1000 : duration);
  const pct = (seconds) => `${duration ? (seconds / duration) * 100 : 0}%`;
  const clock = (seconds) => {
    const s = Math.max(0, seconds);
    return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0")}`;
  };

  function loaded() {
    duration = video.duration || 0;
    video.currentTime = start;
  }

  function tick() {
    time = video.currentTime;
    if (time >= end - 0.02 && !video.paused) {
      video.pause();
      video.currentTime = start;
    }
  }

  function toggle() {
    if (!video) return;
    if (video.paused) {
      if (video.currentTime < start || video.currentTime >= end - 0.05) video.currentTime = start;
      void video.play();
    } else video.pause();
  }

  function set(which, seconds) {
    const MIN = 0.3;
    let next = { startMs: Math.round(start * 1000), endMs: Math.round(end * 1000) };
    if (which === "start") next.startMs = Math.round(Math.min(Math.max(0, seconds), end - MIN) * 1000);
    else next.endMs = Math.round(Math.max(Math.min(duration, seconds), start + MIN) * 1000);
    // Keeping everything is no trim at all.
    const whole = next.startMs <= 0 && next.endMs >= Math.floor(duration * 1000) - 1;
    onchange(whole ? null : { startMs: next.startMs, endMs: next.endMs >= Math.floor(duration * 1000) - 1 ? null : next.endMs });
    if (video) video.currentTime = which === "start" ? next.startMs / 1000 : next.endMs / 1000;
  }

  function down(event, which) {
    if (!duration || event.button !== 0) return;
    event.preventDefault();
    track.setPointerCapture(event.pointerId);
    video?.pause();
    drag = { which, id: event.pointerId };
  }
  function move(event) {
    if (!drag || event.pointerId !== drag.id) return;
    const box = track.getBoundingClientRect();
    set(drag.which, ((event.clientX - box.left) / box.width) * duration);
  }
  function up(event) {
    if (!drag || event.pointerId !== drag.id) return;
    drag = null;
    oncommit();
  }
  function key(event, which) {
    const by = event.shiftKey ? 1 : 0.1;
    const at = which === "start" ? start : end;
    if (event.key === "ArrowLeft") set(which, at - by);
    else if (event.key === "ArrowRight") set(which, at + by);
    else return;
    event.preventDefault();
    oncommit();
  }
</script>

<div class="trim">
  <!-- svelte-ignore a11y_media_has_caption -->
  <video bind:this={video} {src} poster={poster ?? undefined} playsinline preload="metadata" onloadedmetadata={loaded} ontimeupdate={tick} onplay={() => (playing = true)} onpause={() => (playing = false)} onclick={toggle}></video>
  <div class="controls">
    <button class="icon-btn solid" type="button" aria-label={playing ? "Pause" : "Play the kept part"} onclick={toggle}>
      {#if playing}<Pause weight="fill" />{:else}<Play weight="fill" />{/if}
    </button>
    <div class="track" bind:this={track} role="presentation" onpointermove={move} onpointerup={up} onpointercancel={up}>
      <span class="kept" style:left={pct(start)} style:width={`calc(${pct(end)} - ${pct(start)})`}></span>
      <span class="playhead" style:left={pct(time)} aria-hidden="true"></span>
      <span class="end start" style:left={pct(start)} role="slider" tabindex="0" aria-label="Start" aria-valuemin={0} aria-valuemax={Math.round(duration)} aria-valuenow={Math.round(start)} aria-valuetext={clock(start)} onpointerdown={(event) => down(event, "start")} onkeydown={(event) => key(event, "start")}></span>
      <span class="end finish" style:left={pct(end)} role="slider" tabindex="0" aria-label="End" aria-valuemin={0} aria-valuemax={Math.round(duration)} aria-valuenow={Math.round(end)} aria-valuetext={clock(end)} onpointerdown={(event) => down(event, "end")} onkeydown={(event) => key(event, "end")}></span>
    </div>
    <span class="times">{clock(start)} – {clock(end)} · {clock(end - start)}</span>
  </div>
</div>

<style>
  .trim { display: grid; grid-template-rows: minmax(0, 1fr) auto; gap: 14px; width: 100%; height: 100%; min-height: 0; }
  video { width: 100%; height: 100%; min-height: 0; object-fit: contain; background: #000; border-radius: var(--r-s); }
  .controls { display: flex; align-items: center; gap: 14px; }
  .track { position: relative; flex: 1; height: 44px; border-radius: 10px; background: var(--surface-2); touch-action: none; }
  .kept { position: absolute; top: 0; bottom: 0; border: 2px solid var(--accent); border-radius: 10px; background: var(--accent-soft); }
  .playhead { position: absolute; top: 4px; bottom: 4px; width: 2px; translate: -1px 0; background: var(--text); pointer-events: none; }
  .end { position: absolute; top: 0; bottom: 0; width: 22px; translate: -50% 0; cursor: ew-resize; display: grid; place-items: center; }
  .end::after { content: ""; width: 6px; height: 22px; border-radius: 3px; background: var(--accent); box-shadow: 0 1px 4px rgb(0 0 0 / 0.5); }
  .end:focus-visible { outline: 2px solid var(--focus); border-radius: 6px; }
  .times { font-variant-numeric: tabular-nums; font-size: 0.84rem; color: var(--text-2); white-space: nowrap; }
  @media (max-width: 759px) { .controls { flex-wrap: wrap; } .track { flex-basis: 100%; order: 3; } }
</style>
