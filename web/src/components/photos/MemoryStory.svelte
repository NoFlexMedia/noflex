<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import Pause from "phosphor-svelte/lib/Pause";
  import Play from "phosphor-svelte/lib/Play";
  import X from "phosphor-svelte/lib/X";
  import { untrack } from "svelte";
  import { modal } from "$lib/modal.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { prefersReducedMotion } from "$lib/ui.svelte.js";

  /**
   * Memories as stories, from `memories[start]`: each photo shows for a few
   * seconds under a progress bar, then the next, and the next memory after
   * the last. Tap the right of the screen to go on, the left to go back;
   * hold anywhere to pause. `onhide(memory)` hides one.
   */
  let { memories, start, subtitle, onclose, onhide } = $props();

  const SHOW_MS = 5000;
  const HOLD_MS = 220;
  let which = $state(untrack(() => start));
  let step = $state(0);
  let progress = $state(0);
  let paused = $state(false);
  let held = $state(false);
  let loaded = $state(false);

  let memory = $derived(memories[Math.min(which, memories.length - 1)]);
  let asset = $derived(memory?.assets[step] ?? null);
  // A video shows as its poster frame.
  const stillOf = (item) => item.posterUrl ?? item.thumbUrl;
  // The day it was taken where it was taken, when the camera said, as the timeline groups it.
  const takenDay = (item) => {
    const at = new Date(item.takenAt);
    if (item.takenOffsetMinutes == null) return at.toLocaleDateString(undefined, { dateStyle: "long" });
    return new Date(at.getTime() + item.takenOffsetMinutes * 60_000).toLocaleDateString(undefined, { dateStyle: "long", timeZone: "UTC" });
  };
  let picture = $derived(asset ? stillOf(asset) : null);

  // Start each photo over, once it's shown.
  $effect(() => {
    picture;
    loaded = false;
    progress = 0;
  });

  // The clock runs while the photo is shown and nothing holds it.
  $effect(() => {
    if (!loaded || paused || held) return;
    let last = performance.now();
    let frame = requestAnimationFrame(function tick(now) {
      progress = Math.min(1, progress + (now - last) / SHOW_MS);
      last = now;
      if (progress >= 1) next();
      else frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  });

  // The next photo starts loading while this one shows.
  $effect(() => {
    const following = memory?.assets[step + 1] ?? memories[which + 1]?.assets[0];
    const url = following && stillOf(following);
    if (url) new Image().src = mediaUrl(url);
  });

  function next() {
    if (!memory) return onclose();
    if (step < memory.assets.length - 1) step += 1;
    else if (which < memories.length - 1) { which += 1; step = 0; }
    else onclose();
  }
  function back() {
    if (step > 0) step -= 1;
    else if (which > 0) { which -= 1; step = memories[which].assets.length - 1; }
    else progress = 0;
  }

  // A short tap steps; a press held past a moment pauses until let go.
  let press = null;
  function down(event) {
    if (event.button !== 0) return;
    const timer = setTimeout(() => (held = true), HOLD_MS);
    press = { x: event.clientX, timer };
  }
  function up(event) {
    if (!press) return;
    clearTimeout(press.timer);
    const wasHeld = held;
    held = false;
    const { x } = press;
    press = null;
    if (wasHeld) return;
    const box = event.currentTarget.getBoundingClientRect();
    if (x - box.left < box.width / 3) back();
    else next();
  }
  function cancelPress() {
    if (press) clearTimeout(press.timer);
    press = null;
    held = false;
  }

  function keydown(event) {
    if (event.key === "Escape") onclose();
    else if (event.key === "ArrowRight") next();
    else if (event.key === "ArrowLeft") back();
    else if (event.key === " ") paused = !paused;
    else return;
    event.preventDefault();
  }

  function hide() {
    const gone = memory;
    if (memories.length <= 1) onclose();
    else if (which >= memories.length - 1) { which -= 1; step = 0; }
    else step = 0;
    onhide(gone);
  }

  // The page under the story stays where it was.
  $effect(() => {
    document.documentElement.classList.add("photo-viewing");
    return () => document.documentElement.classList.remove("photo-viewing");
  });

  const still = prefersReducedMotion();
</script>

<svelte:window onkeydown={keydown} />

{#if memory}
  <div class="story" role="dialog" aria-modal="true" aria-label={`${memory.title}, ${subtitle(memory)}`} use:modal>
    <div class="bars" aria-hidden="true">
      {#each memory.assets as item, index (item.workId)}
        <span class="bar"><span class="fill" style:transform="scaleX({index < step ? 1 : index === step ? progress : 0})"></span></span>
      {/each}
    </div>
    <header>
      <div class="title"><strong>{memory.title}</strong><span>{subtitle(memory)}</span></div>
      <button class="icon-btn" type="button" aria-label={paused ? "Play" : "Pause"} onclick={() => (paused = !paused)}>{#if paused}<Play weight="fill" />{:else}<Pause weight="fill" />{/if}</button>
      <button class="icon-btn" type="button" aria-label="Hide this memory" title="Hide this memory" onclick={hide}><EyeSlash /></button>
      <button class="icon-btn" type="button" aria-label="Close" onclick={onclose}><X /></button>
    </header>
    <div class="stage" role="presentation" onpointerdown={down} onpointerup={up} onpointercancel={cancelPress} onpointerleave={cancelPress}>
      {#key asset?.workId}
        <div class="photo" class:moving={!still && loaded} class:paused={paused || held}>
          {#if asset?.thumbhash}<canvas use:thumbhash={asset.thumbhash} aria-hidden="true"></canvas>{/if}
          {#if picture}<img src={mediaUrl(picture)} alt="" draggable="false" class:loaded onload={() => (loaded = true)} onerror={() => (loaded = true)} />{/if}
        </div>
      {/key}
      {#if asset}
        <span class="when">{takenDay(asset)}</span>
      {/if}
    </div>
  </div>
{/if}

<style>
  .story:focus { outline: none; }
  .story { position: fixed; inset: 0; z-index: 92; display: grid; grid-template-rows: auto auto minmax(0, 1fr); background: #000; color: #fff; animation: story-in 220ms var(--ease-out); }
  @keyframes story-in { from { opacity: 0; transform: scale(0.98); } }
  .bars { display: flex; gap: 4px; padding: 10px 12px 0; }
  .bar { flex: 1; height: 3px; border-radius: 2px; background: rgb(255 255 255 / 0.3); overflow: hidden; }
  .fill { display: block; height: 100%; background: #fff; transform-origin: left; }
  header { display: flex; align-items: center; gap: 4px; padding: 8px 8px 8px 16px; }
  .title { flex: 1; display: grid; gap: 2px; min-width: 0; }
  .title strong { font-size: 1.05rem; }
  .title span { font-size: 0.82rem; opacity: 0.75; }
  header .icon-btn { color: #fff; }
  .stage { position: relative; overflow: hidden; touch-action: none; user-select: none; cursor: pointer; }
  .photo { position: absolute; inset: 0; }
  .photo canvas, .photo img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; }
  .photo canvas { object-fit: cover; filter: blur(24px); opacity: 0.5; }
  .photo img { opacity: 0; transition: opacity 260ms var(--ease-out); }
  .photo img.loaded { opacity: 1; }
  /* A slow push in, as a slideshow does. */
  .photo.moving img { animation: drift 5s linear forwards; }
  .photo.paused img { animation-play-state: paused; }
  @keyframes drift { from { transform: scale(1); } to { transform: scale(1.06); } }
  .when { position: absolute; left: 16px; bottom: max(16px, env(safe-area-inset-bottom)); padding: 4px 10px; border-radius: 999px; background: rgb(0 0 0 / 0.45); font-size: 0.82rem; pointer-events: none; }
  @media (prefers-reduced-motion: reduce) { .story { animation: none; } }
</style>
