<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Music's transport (DESIGN.md Music): play or pause, next and previous,
     shared by the docked bar and Now playing so they answer alike. A press
     sinks on the spring; play and pause turn into each other; a skip nudges
     its arrows the way it went; buffering turns into a spinner. All of it on
     transform and opacity, and still under reduced motion. -->
<script>
  import { scale } from "svelte/transition";
  import { backOut } from "svelte/easing";
  import Pause from "phosphor-svelte/lib/Pause";
  import Play from "phosphor-svelte/lib/Play";
  import SkipBack from "phosphor-svelte/lib/SkipBack";
  import SkipForward from "phosphor-svelte/lib/SkipForward";
  import { music, next, previous, toggle } from "$lib/music/player.svelte.js";
  import { motionMs } from "$lib/ui.svelte.js";

  /** `kind`: "play" (play or pause), "next" or "previous". `size`: "sm" (the bar), "lg" (Now playing's skips) or "hero" (Now playing's play). */
  let { kind = "play", size = "sm" } = $props();

  const ICON = { sm: 18, lg: 26, hero: 30 };
  let nudged = $state(0);
  let busy = $derived(kind === "play" && music.waiting && music.playing);
  let label = $derived(kind === "play" ? (music.playing ? "Pause" : "Play") : kind === "next" ? "Next track" : "Previous track");

  function press() {
    if (kind === "play") toggle();
    else {
      nudged++;
      if (kind === "next") next();
      else previous();
    }
  }
  const swap = { start: 0.4, duration: motionMs(260), easing: backOut };
</script>

<button class="transport {size} {kind}" aria-label={label} onclick={press}>
  {#if kind === "play"}
    <span class="stack">
      {#if busy}<span class="spinner" class:sm={size === "sm"} transition:scale={swap}></span>
      {:else if music.playing}<span class="glyph" transition:scale={swap}><Pause size={ICON[size]} weight="fill" /></span>
      {:else}<span class="glyph play-glyph" transition:scale={swap}><Play size={ICON[size]} weight="fill" /></span>{/if}
    </span>
  {:else}
    {#key nudged}<span class="glyph" class:nudge={nudged > 0}>{#if kind === "next"}<SkipForward size={ICON[size]} weight="fill" />{:else}<SkipBack size={ICON[size]} weight="fill" />{/if}</span>{/key}
  {/if}
</button>

<style>
  .transport { position: relative; display: grid; place-items: center; flex: none; border-radius: 50%; color: var(--text); transition: background var(--t) var(--ease-out), color var(--t), transform var(--t-release) var(--ease-spring), box-shadow var(--t) var(--ease-out); }
  .transport:active { transform: scale(var(--press-small)); transition-duration: var(--t), var(--t), var(--t-press), var(--t); }
  .transport:focus-visible { outline: 2px solid var(--focus); outline-offset: 3px; }
  .sm { width: 32px; height: 32px; }
  .sm:hover, .lg:hover { background: var(--surface-2); }
  .lg { width: 54px; height: 54px; }
  .hero { width: 74px; height: 74px; background: var(--text); color: var(--bg); box-shadow: 0 10px 30px -12px rgb(0 0 0 / 0.8); }
  .hero:hover { background: var(--accent); color: var(--accent-ink); transform: scale(1.04); box-shadow: 0 14px 36px -12px rgb(212 255 90 / 0.35); }
  .hero:active { transform: scale(var(--press-small)); }
  .stack { display: grid; place-items: center; }
  .stack > * { grid-area: 1 / 1; display: grid; place-items: center; }
  /* The triangle's weight sits left of its box; nudge it to look centred. */
  .play-glyph { translate: 1px 0; }
  .glyph { display: grid; place-items: center; }
  .next .nudge { animation: forward 360ms var(--ease-spring); }
  .previous .nudge { animation: back 360ms var(--ease-spring); }
  @keyframes forward { 40% { transform: translateX(5px); } }
  @keyframes back { 40% { transform: translateX(-5px); } }
  @media (prefers-reduced-motion: reduce) {
    .nudge { animation: none !important; }
    .hero:hover { transform: none; }
  }
</style>
