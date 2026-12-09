<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- A track's, album's or artist's favorite (DESIGN.md Music): a heart that
     fills in the accent and pops as it does, with a ring bursting from it;
     un-favoriting just empties it. Kept for the server while it's away, as
     the shared menu's favorite is. -->
<script>
  import Heart from "phosphor-svelte/lib/Heart";
  import { offline } from "$lib/music/offline/offline.svelte.js";

  /** `work` carries `userData.favorite`; `size` is the icon's. */
  let { work, size = 22, class: className = "" } = $props();

  // Its own copy, so it answers at once; a newer work (the next track) resets it.
  let on = $state(false);
  let popped = $state(0);
  $effect(() => { on = !!work?.userData?.favorite; });

  function press() {
    if (!work) return;
    on = !on;
    if (on) popped++;
    void offline.setFavorite(work, on);
  }
</script>

<button class="heart {className}" class:on aria-pressed={on} aria-label={on ? "Remove from favorites" : "Add to favorites"} title={on ? "Favorite" : "Add to favorites"} onclick={press}>
  {#key popped}<span class="icon" class:pop={popped > 0 && on}><Heart {size} weight={on ? "fill" : "regular"} /></span>{#if popped > 0 && on}<span class="burst" aria-hidden="true"></span>{/if}{/key}
</button>

<style>
  .heart { position: relative; display: grid; place-items: center; flex: none; width: 44px; height: 44px; border-radius: 50%; color: var(--text-2); transition: background var(--t) var(--ease-out), color var(--t), transform var(--t-release) var(--ease-spring); }
  .heart:hover { background: var(--surface-2); color: var(--text); }
  .heart:active { transform: scale(var(--press-small)); transition-duration: var(--t), var(--t), var(--t-press); }
  .heart:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .on, .on:hover { color: var(--accent); }
  .icon { display: grid; place-items: center; }
  .pop { animation: pop 520ms var(--ease-spring); }
  @keyframes pop { 0% { transform: scale(0.6); } 45% { transform: scale(1.32); } 100% { transform: scale(1); } }
  .burst { position: absolute; inset: 6px; border-radius: 50%; border: 2px solid var(--accent); opacity: 0; pointer-events: none; animation: burst 560ms var(--ease-out); }
  @keyframes burst { 0% { transform: scale(0.5); opacity: 0.8; } 100% { transform: scale(1.5); opacity: 0; } }
  @media (prefers-reduced-motion: reduce) {
    .pop, .burst { animation: none; }
    .burst { display: none; }
  }
</style>
