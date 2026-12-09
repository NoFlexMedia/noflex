<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Play from "phosphor-svelte/lib/Play";
  import Radio from "phosphor-svelte/lib/Radio";
  import { music, playMusic, startRadio } from "$lib/music/player.svelte.js";
  import Cover from "./Cover.svelte";

  /** One of `musicMixes`: up to four albums' art as one square, and a tap plays it, a station or a fixed list. */
  let { mix } = $props();

  let art = $derived(mix.artwork.slice(0, 4));
  let busy = $derived(music.preparing === mix.key);
  const play = () => (mix.radio ? startRadio(mix.radio, { key: mix.key }) : playMusic({ works: mix.tracks }, { key: mix.key }));
</script>

<button class="mix" onclick={play} disabled={busy} aria-label="Play {mix.title}, {mix.subtitle}">
  <span class="art" class:quad={art.length >= 4}>
    {#if art.length >= 4}
      {#each art as album (album.id)}<Cover work={album} width={96} />{/each}
    {:else if art.length}
      <Cover work={art[0]} width={190} />
    {:else}
      <span class="blank"><Radio size={34} weight="light" /></span>
    {/if}
    <span class="go" class:busy>{#if busy}<span class="spinner sm"></span>{:else}<Play size={16} weight="fill" />{/if}</span>
  </span>
  <span class="caption"><strong>{mix.title}</strong><small>{mix.subtitle}</small></span>
</button>

<style>
  .mix { display: grid; gap: 10px; width: 100%; text-align: left; outline: none; }
  .art { position: relative; display: grid; aspect-ratio: 1; border-radius: var(--r); overflow: hidden; background: var(--surface-2); box-shadow: 0 8px 22px -14px rgb(0 0 0 / 0.9); transition: transform var(--t-lift) var(--ease-out), box-shadow 400ms var(--ease-out), scale var(--t-release) var(--ease-spring); }
  .art.quad { grid-template-columns: 1fr 1fr; }
  .art :global(.art) { border-radius: 0; }
  .blank { display: grid; place-items: center; color: var(--text-3); background: radial-gradient(120% 80% at 0% 0%, rgb(var(--ambient) / 0.5), transparent 60%), var(--surface-2); }
  .mix:hover .art, .mix:focus-visible .art { transform: translateY(var(--lift)); box-shadow: 0 26px 44px -18px rgb(0 0 0 / 0.95); }
  .mix:active .art { scale: var(--press); transition-duration: var(--t-lift), 400ms, var(--t-press); }
  .mix:focus-visible .art { outline: 2px solid var(--focus); outline-offset: 3px; }
  .go { position: absolute; right: 10px; bottom: 10px; display: grid; place-items: center; width: 40px; height: 40px; border-radius: 50%; background: rgb(255 255 255 / 0.92); color: #0b0c0f; opacity: 0; transform: scale(0.7); transition: opacity 260ms var(--ease-out), transform 360ms var(--ease-spring); }
  .go :global(svg) { margin-left: 2px; }
  .mix:hover .go, .mix:focus-visible .go, .go.busy { opacity: 1; transform: none; }
  .caption { display: grid; gap: 2px; padding: 0 2px; min-width: 0; }
  .caption strong { font-weight: 600; font-size: 0.92rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .caption small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  @media (hover: none) { .go { display: none; } }
</style>
