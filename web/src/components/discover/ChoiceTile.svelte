<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { logoTile } from "$lib/discoverFilter.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";

  /**
   * One way into Discover. `genre`: the genre's name over a backdrop from a
   * title in it. `logo`: a studio's or network's logo in its own colours on
   * the tile its `tone` reads on, its name standing in until (or unless) the
   * logo loads. `icon`: a streaming service's own app icon, named beneath.
   */
  let { item, variant = "logo", href } = $props();
  let loaded = $state(false);
  let failed = $state(false);
  let src = $derived(item.imageUrl && !failed ? mediaUrl(item.imageUrl) : null);
</script>

<a class="tile {variant}" data-tile={variant === "logo" ? logoTile(item.tone) : null} {href} aria-label={item.name} title={variant === "genre" ? undefined : item.name}>
  <span class="face">
    {#if src}<img {src} alt="" loading="lazy" decoding="async" class:loaded onload={() => (loaded = true)} onerror={() => (failed = true)} />{/if}
    {#if variant === "genre"}
      <span class="name">{item.name}</span>
    {:else if variant === "logo" && (!src || !loaded)}
      <span class="stand-in" class:hidden={src && !failed}>{item.name}</span>
    {:else if variant === "icon" && !src}
      <span class="initial">{item.name.slice(0, 1)}</span>
    {/if}
  </span>
  {#if variant === "icon"}<span class="caption">{item.name}</span>{/if}
</a>

<style>
  .tile { display: grid; gap: 8px; outline: none; }
  .face { position: relative; display: grid; place-items: center; overflow: hidden; border-radius: var(--r); background: var(--surface); box-shadow: 0 1px 0 rgb(255 255 255 / 0.05) inset, 0 8px 22px -14px rgb(0 0 0 / 0.9); transition: transform var(--t-lift) var(--ease-out), box-shadow 400ms var(--ease-out), scale var(--t-release) var(--ease-spring), background var(--t); }
  .tile:hover .face { transform: translateY(var(--lift)); box-shadow: 0 1px 0 rgb(255 255 255 / 0.08) inset, 0 26px 44px -18px rgb(0 0 0 / 0.95); }
  .tile:active .face { scale: var(--press); transition-duration: var(--t-lift), 400ms, var(--t-press), var(--t); }
  .tile:focus-visible .face { outline: 2px solid var(--focus); outline-offset: 3px; }
  img { opacity: 0; transition: opacity 360ms var(--ease-out); }
  img.loaded { opacity: 1; }

  .genre .face { aspect-ratio: 16 / 9; }
  .genre img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  /* The scrim keeps the name readable on any backdrop without tinting it. */
  .genre .face::after { content: ""; position: absolute; inset: 0; background: linear-gradient(to top, rgb(7 8 11 / 0.88), rgb(7 8 11 / 0.2) 62%, transparent); }
  .genre .name { position: absolute; left: 14px; right: 14px; bottom: 11px; z-index: 1; font-size: 1.02rem; font-weight: 650; letter-spacing: -0.01em; text-shadow: 0 1px 12px rgb(0 0 0 / 0.6); }

  .logo .face { aspect-ratio: 16 / 9; border: 1px solid var(--line); }
  .logo:hover .face { background: var(--surface-2); }
  [data-tile="light"] .face { background: var(--logo-light); border-color: transparent; }
  [data-tile="light"]:hover .face { background: var(--logo-light-hover); }
  [data-tile="mid"] .face { background: var(--logo-mid); border-color: transparent; }
  [data-tile="mid"]:hover .face { background: var(--logo-mid-hover); }
  [data-tile="light"] .stand-in, [data-tile="mid"] .stand-in { color: var(--logo-ink); }
  .logo img { position: absolute; inset: 20% 16%; width: 68%; height: 60%; object-fit: contain; }
  .stand-in { position: absolute; inset: 0; display: grid; place-items: center; padding: 10px; font-weight: 650; font-size: 0.95rem; text-align: center; color: var(--text-2); }
  .stand-in.hidden { visibility: hidden; }

  .icon .face { aspect-ratio: 1; border-radius: 22%; }
  .icon img { width: 100%; height: 100%; object-fit: cover; }
  .initial { font-size: 1.6rem; font-weight: 700; color: var(--text-3); }
  .caption { padding: 0 2px; font-size: 0.8rem; font-weight: 550; color: var(--text-2); text-align: center; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
</style>
