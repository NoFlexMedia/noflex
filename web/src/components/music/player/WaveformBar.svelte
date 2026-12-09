<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Music's seek bar (DESIGN.md Music): the playing track's waveform, its
     peaks the outline and its RMS the body, mirrored about the middle. What's
     played is the accent, what's buffered a dimmer white, the rest quieter
     still. A hover shows the time under the pointer; a drag scrubs, the
     played part following it, and letting go seeks there. Until the server
     has read the waveform (or for a track it has none for) it's a plain bar
     that works the same. `compact` is the docked bar's strip along its top
     edge, which takes a pointer only where there's hover. -->
<script>
  import { timecode } from "$format";
  import { music, seek } from "$lib/music/player.svelte.js";

  let { compact = false } = $props();

  const BINS = 200;
  const HEIGHT = 40;

  let bar = $state();
  /** The pointer over the bar, 0 to 1, or null. */
  let hover = $state(null);
  /** A drag under way: where it is, 0 to 1. */
  let scrub = $state(null);

  let duration = $derived(Math.max(0, music.durationMs));
  let played = $derived(scrub ?? (duration ? Math.min(1, music.positionMs / duration) : 0));
  let buffered = $derived(duration ? Math.min(1, Math.max(played, music.bufferedMs / duration)) : 0);
  let wave = $derived(music.waveform?.peaks?.length === BINS && music.waveform?.rms?.length === BINS ? music.waveform : null);

  /** Bars as one path: each bin a bar of `values`' height about the middle, never thinner than a hairline. */
  function bars(values) {
    let path = "";
    for (let index = 0; index < BINS; index++) {
      const height = Math.max(1.2, (values[index] / 255) * HEIGHT);
      path += `M${index + 0.16} ${((HEIGHT - height) / 2).toFixed(2)}h0.68v${height.toFixed(2)}h-0.68Z`;
    }
    return path;
  }
  let peaks = $derived(wave ? bars(wave.peaks) : "");
  let body = $derived(wave ? bars(wave.rms) : "");
  // The plain bar: a thin line through the middle, or the strip's whole hairline.
  let plain = $derived(compact ? `M0 0h${BINS}v${HEIGHT}h-${BINS}Z` : `M0 ${HEIGHT / 2 - 2}h${BINS}v4h-${BINS}Z`);

  const at = (event) => {
    const box = bar.getBoundingClientRect();
    return Math.min(1, Math.max(0, (event.clientX - box.left) / box.width));
  };
  function down(event) {
    if (!duration || event.button > 0) return;
    if (compact && event.pointerType !== "mouse") return;
    event.preventDefault();
    event.stopPropagation();
    bar.setPointerCapture(event.pointerId);
    scrub = at(event);
  }
  function move(event) {
    if (compact && event.pointerType !== "mouse") return;
    const where = at(event);
    if (scrub != null) scrub = where;
    if (event.pointerType === "mouse" || scrub != null) hover = where;
  }
  function up(event) {
    if (scrub == null) return;
    event.stopPropagation();
    seek(scrub * duration);
    scrub = null;
    if (event.pointerType !== "mouse") hover = null;
  }
  function cancel() { scrub = null; hover = null; }
  function keys(event) {
    if (!duration) return;
    const step = { ArrowLeft: -5_000, ArrowRight: 5_000, PageDown: -30_000, PageUp: 30_000 }[event.key];
    if (step != null) seek(music.positionMs + step);
    else if (event.key === "Home") seek(0);
    else if (event.key === "End") seek(duration);
    else return;
    event.preventDefault();
    event.stopPropagation();
  }
  let tip = $derived(hover != null ? hover : scrub);
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
  class="wave"
  class:compact
  class:scrubbing={scrub != null}
  class:drawn={!!wave}
  bind:this={bar}
  role="slider"
  tabindex={compact ? -1 : 0}
  aria-label="Position"
  aria-valuemin="0"
  aria-valuemax={Math.round(duration / 1000)}
  aria-valuenow={Math.round((played * duration) / 1000)}
  aria-valuetext="{timecode(played * duration)} of {timecode(duration)}"
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={cancel}
  onpointerleave={() => { if (scrub == null) hover = null; }}
  onkeydown={keys}
>
  {#each [["rest", 1], ["buffered", buffered], ["played", played]] as [layer, upTo] (layer)}
    <span class="layer {layer}" style:clip-path="inset(0 {((1 - upTo) * 100).toFixed(3)}% 0 0)">
      {#key wave}
        <svg viewBox="0 0 {BINS} {HEIGHT}" preserveAspectRatio="none" aria-hidden="true">
          {#if wave}<path d={peaks} class="peaks" /><path d={body} class="body" />{:else}<path d={plain} class="body" />{/if}
        </svg>
      {/key}
    </span>
  {/each}
  {#if tip != null && duration}
    <span class="cursor" style:left="{tip * 100}%" aria-hidden="true"></span>
    {#if !compact}<span class="time tabular" style:left="{tip * 100}%" aria-hidden="true">{timecode(tip * duration)}</span>{/if}
  {/if}
</div>

<style>
  .wave { position: relative; width: 100%; height: 40px; cursor: pointer; touch-action: pan-y; outline: none; border-radius: var(--r-xs); }
  .wave:focus-visible { box-shadow: 0 0 0 2px var(--focus); }
  .layer { position: absolute; inset: 0; transition: clip-path 300ms linear; }
  .scrubbing .layer { transition: none; }
  svg { display: block; width: 100%; height: 100%; }
  .drawn svg { animation: rise 520ms var(--ease-out); transform-origin: center; }
  @keyframes rise { from { transform: scaleY(0.15); opacity: 0.4; } }
  .rest .body { fill: rgb(255 255 255 / 0.2); }
  .rest .peaks { fill: rgb(255 255 255 / 0.09); }
  .buffered .body { fill: rgb(255 255 255 / 0.38); }
  .buffered .peaks { fill: rgb(255 255 255 / 0.16); }
  .played .body { fill: var(--accent); }
  .played .peaks { fill: var(--accent); opacity: 0.42; }
  .cursor { position: absolute; top: -2px; bottom: -2px; width: 2px; margin-left: -1px; border-radius: 1px; background: var(--text); pointer-events: none; }
  .time { position: absolute; bottom: calc(100% + 8px); translate: -50% 0; padding: 3px 8px; border-radius: var(--r-xs); background: var(--surface-3); color: var(--text); font-size: 0.76rem; font-weight: 600; white-space: nowrap; pointer-events: none; box-shadow: var(--shadow-1); }

  .compact { height: 10px; border-radius: 0; cursor: default; }
  .compact:not(.drawn) .layer { top: 0; bottom: auto; height: 2px; }
  @media (hover: hover) { .compact { cursor: pointer; } }
  @media (hover: none) { .compact { pointer-events: none; } }
  @media (prefers-reduced-motion: reduce) {
    .layer { transition: none; }
    .drawn svg { animation: none; }
  }
</style>
