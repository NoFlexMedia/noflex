<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The docked music bar (DESIGN.md Music): the art, title and artist, play or
     pause and next, with a hairline of progress along its top edge. It sits at
     the foot of the sidebar's column, or above the phone bar; a tap (or a swipe
     up) opens Now playing. The sidebar collapsed to a rail keeps just the art. -->
<script>
  import Pause from "phosphor-svelte/lib/Pause";
  import Play from "phosphor-svelte/lib/Play";
  import SkipForward from "phosphor-svelte/lib/SkipForward";
  import { music, next, toggle } from "$lib/music/player.svelte.js";
  import { sidebar } from "$lib/ui.svelte.js";
  import Art from "./Art.svelte";

  /** `sidebar`: in the sidebar's column; `phone`: over the phone bar. */
  let { placement = "sidebar" } = $props();

  let track = $derived(music.current?.track);
  let progress = $derived(music.durationMs ? Math.min(1, music.positionMs / music.durationMs) : 0);
  let rail = $derived(placement === "sidebar" && sidebar.collapsed);
  let artist = $derived(track?.musicTrack?.artistCredit ?? "");

  function open() { music.expanded = true; }

  // A swipe up opens Now playing, as a tap does.
  let startY = null;
  function down(event) { if (event.pointerType !== "mouse") startY = event.clientY; }
  function move(event) {
    if (startY == null) return;
    if (startY - event.clientY > 36) { startY = null; open(); }
  }
  const up = () => (startY = null);
</script>

{#if track}
  <div class="bar {placement}" class:rail class:hidden={music.expanded} role="region" aria-label="Music: {track.title}" onpointerdown={down} onpointermove={move} onpointerup={up} onpointercancel={up}>
    <span class="line" aria-hidden="true"><span style:transform="scaleX({progress})"></span></span>
    <button class="who" onclick={open} aria-label="Open Now playing: {track.title}{artist ? ` by ${artist}` : ''}">
      <span class="thumb">
        {#key music.current?.itemId}<Art work={track} size={rail ? 44 : 40} />{/key}
        {#if rail}<span class="state" aria-hidden="true">{#if music.playing}<Pause size={16} weight="fill" />{:else}<Play size={16} weight="fill" />{/if}</span>{/if}
      </span>
      {#if !rail}
        <span class="what">
          {#key music.current?.itemId}<strong>{track.title}</strong>{/key}
          <small>{music.remote ? music.output : artist}</small>
        </span>
      {/if}
    </button>
    {#if !rail}
      <div class="controls">
        <button class="icon-btn sm play" aria-label={music.playing ? "Pause" : "Play"} onclick={toggle}>
          {#if music.waiting && music.playing}<span class="spinner sm"></span>{:else if music.playing}<Pause size={18} weight="fill" />{:else}<Play size={18} weight="fill" />{/if}
        </button>
        <button class="icon-btn sm" aria-label="Next track" onclick={next}><SkipForward size={18} weight="fill" /></button>
      </div>
    {/if}
  </div>
{/if}

<style>
  .bar { position: relative; display: flex; align-items: center; gap: 6px; padding: 8px 6px 8px 8px; border-radius: var(--r); background: var(--surface-2); border: 1px solid var(--line); overflow: hidden; transition: opacity var(--t), transform var(--t) var(--ease-out); touch-action: pan-x; }
  .bar.hidden { opacity: 0; pointer-events: none; transform: translateY(10px); }
  .line { position: absolute; left: 0; right: 0; top: 0; height: 2px; background: rgb(255 255 255 / 0.06); }
  .line span { display: block; height: 100%; background: var(--accent); transform-origin: left; transition: transform 300ms linear; }
  .who { display: flex; align-items: center; gap: 10px; flex: 1; min-width: 0; text-align: left; border-radius: var(--r-s); transition: transform var(--t-release) var(--ease-spring); }
  .who:active { transform: scale(var(--press)); transition-duration: var(--t-press); }
  .thumb { position: relative; flex: none; width: 40px; height: 40px; border-radius: var(--r-xs); overflow: hidden; box-shadow: var(--shadow-1); }
  .what { display: grid; min-width: 0; }
  .what strong { font-size: 0.86rem; font-weight: 650; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; animation: swap var(--t) var(--ease-out); }
  .what small { color: var(--text-3); font-size: 0.76rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  @keyframes swap { from { opacity: 0; } }
  .controls { display: flex; align-items: center; flex: none; }
  .play { color: var(--text); }

  .rail { justify-content: center; padding: 8px 0; background: transparent; border-color: transparent; }
  .rail .thumb { width: 44px; height: 44px; }
  .state { position: absolute; inset: 0; display: grid; place-items: center; background: rgb(0 0 0 / 0.42); color: var(--text); opacity: 0; transition: opacity var(--t); }
  .rail .who:hover .state, .rail .who:focus-visible .state { opacity: 1; }

  .phone { position: fixed; z-index: 44; left: 8px; right: 8px; bottom: calc(66px + env(safe-area-inset-bottom)); background: var(--bg-overlay); backdrop-filter: blur(22px) saturate(1.4); box-shadow: var(--shadow-2); }
  .phone .thumb { width: 42px; height: 42px; }
  @media (min-width: 760px) { .phone { display: none; } }
</style>
