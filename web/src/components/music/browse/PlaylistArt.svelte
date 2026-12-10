<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Playlist from "phosphor-svelte/lib/Playlist";
  import { sized } from "$lib/images.js";
  import { mediaUrl } from "$lib/tokens.js";
  import Cover from "./Cover.svelte";

  /**
   * A playlist's art, square, for cards, rows and its page: the cover the
   * server makes (`coverUrl`, a mosaic of its first albums' covers), else the
   * art of the tracks it's given (a list kept on the device has no cover),
   * else a placeholder. `width` is the CSS width it's drawn at.
   */
  let { playlist, width = 190, icon = 34 } = $props();

  let art = $derived((playlist?.items?.nodes ?? []).map((item) => item.work).filter(Boolean).slice(0, 4));
  let failed = $state(null);
  let cover = $derived(playlist?.coverUrl && failed !== playlist.coverUrl ? playlist.coverUrl : null);
</script>

<span class="playlist-art" class:quad={!cover && art.length >= 4}>
  {#if cover}
    <img src={mediaUrl(sized(cover, width))} srcset="{mediaUrl(sized(cover, width * 2))} 2x" alt="" loading="lazy" decoding="async" onerror={() => (failed = cover)} />
  {:else if art.length >= 4}
    {#each art as work (work.id)}<Cover {work} width={Math.round(width / 2)} round={false} />{/each}
  {:else if art.length}
    <Cover work={art[0]} {width} round={false} />
  {:else}
    <span class="blank"><Playlist size={icon} weight="light" /></span>
  {/if}
</span>

<style>
  .playlist-art { position: relative; display: grid; width: 100%; aspect-ratio: 1; overflow: hidden; background: var(--surface-2); border-radius: inherit; }
  .playlist-art.quad { grid-template-columns: 1fr 1fr; }
  .playlist-art :global(.art) { border-radius: 0; }
  img { width: 100%; height: 100%; object-fit: cover; }
  .blank { display: grid; place-items: center; color: var(--text-3); }
</style>
