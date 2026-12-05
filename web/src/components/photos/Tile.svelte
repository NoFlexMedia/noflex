<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Play from "phosphor-svelte/lib/Play";
  import Aperture from "phosphor-svelte/lib/Aperture";
  import Heart from "phosphor-svelte/lib/Heart";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { mediaUrl } from "$lib/tokens.js";

  /** `asset` is a `PhotoTile`. */
  let { asset, label, onopen } = $props();
  let loaded = $state(false);
  let src = $derived(asset.thumbUrl ? mediaUrl(asset.thumbUrl) : null);
  $effect(() => { src; loaded = false; });
</script>

<button class="tile" type="button" aria-label={label} onclick={() => onopen(asset)} data-photo={asset.workId}>
  {#if asset.thumbhash}<canvas class="hash" use:thumbhash={asset.thumbhash} aria-hidden="true"></canvas>{/if}
  {#if src}
    <img {src} alt="" loading="lazy" decoding="async" draggable="false" class:loaded onload={() => (loaded = true)} />
  {:else if !asset.thumbhash}
    <span class="pending" aria-hidden="true"></span>
  {/if}
  {#if asset.media === "VIDEO"}<span class="badge" aria-hidden="true"><Play size={14} weight="fill" /></span>
  {:else if asset.hasMotion}<span class="badge" aria-hidden="true"><Aperture size={14} weight="bold" /></span>{/if}
  {#if asset.favorite}<span class="fav" aria-hidden="true"><Heart size={14} weight="fill" /></span>{/if}
</button>

<style>
  .tile { position: relative; display: block; width: 100%; height: 100%; padding: 0; border: 0; overflow: hidden; background: var(--surface-2); cursor: zoom-in; border-radius: 2px; }
  .tile:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; z-index: 1; }
  .hash, img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  img { opacity: 0; transition: opacity 260ms var(--ease-out), transform var(--t) var(--ease-out); }
  img.loaded { opacity: 1; }
  .tile:hover img { transform: scale(1.025); }
  .pending { position: absolute; inset: 0; background: linear-gradient(110deg, transparent 30%, rgb(255 255 255 / 0.05) 50%, transparent 70%) var(--surface-2); background-size: 200% 100%; animation: sheen 1.4s linear infinite; }
  @keyframes sheen { to { background-position: -200% 0; } }
  .badge, .fav { position: absolute; top: 6px; display: grid; place-items: center; width: 22px; height: 22px; border-radius: 50%; background: rgb(0 0 0 / 0.45); color: #fff; backdrop-filter: blur(6px); }
  .badge { right: 6px; }
  .fav { left: 6px; color: var(--danger); }
  @media (prefers-reduced-motion: reduce) { .pending { animation: none; } img { transition: none; } }
</style>
