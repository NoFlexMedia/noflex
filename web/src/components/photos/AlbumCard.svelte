<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Images from "phosphor-svelte/lib/Images";
  import UsersThree from "phosphor-svelte/lib/UsersThree";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { mediaUrl } from "$lib/tokens.js";

  /** `album` is a `PhotoAlbumCard`. */
  let { album } = $props();
  let loaded = $state(false);
  let shared = $derived(album.access !== "OWNER");
  // New since they last looked: a count, or "New" for one shared with them they've never opened.
  let fresh = $derived(album.unread?.count ? `${album.unread.count > 99 ? "99+" : album.unread.count} new` : shared && album.unread && !album.unread.lastSeenAt ? "New" : null);
</script>

<a class="card" href={`/photos/albums/${album.id}`} data-sveltekit-preload-data="hover">
  <span class="cover">
    {#if album.cover?.thumbhash}<canvas use:thumbhash={album.cover.thumbhash} aria-hidden="true"></canvas>{/if}
    {#if album.cover?.thumbUrl}<img src={mediaUrl(album.cover.thumbUrl)} alt="" loading="lazy" class:loaded onload={() => (loaded = true)} />{:else if !album.cover}<span class="none"><Images size={28} /></span>{/if}
    {#if album.memberCount || shared}<span class="shared" title="Shared"><UsersThree size={14} /></span>{/if}
    {#if fresh}<span class="fresh" title="New since you last looked">{fresh}</span>{/if}
  </span>
  <strong>{album.title}</strong>
  <small>{album.itemCount} {album.itemCount === 1 ? "item" : "items"}{shared ? ` · ${album.owner?.name ?? "Shared"}` : ""}</small>
</a>

<style>
  .card { display: grid; gap: 6px; min-width: 0; }
  .cover { position: relative; aspect-ratio: 1; border-radius: var(--r); overflow: hidden; background: var(--surface-2); transition: transform var(--t) var(--ease-out); }
  .card:hover .cover { transform: translateY(-2px); }
  .card:active .cover { transform: scale(0.98); }
  .cover canvas, .cover img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  img { opacity: 0; transition: opacity 260ms var(--ease-out); }
  img.loaded { opacity: 1; }
  .none { position: absolute; inset: 0; display: grid; place-items: center; color: var(--text-3); }
  .shared { position: absolute; right: 8px; bottom: 8px; display: grid; place-items: center; width: 26px; height: 26px; border-radius: 50%; background: rgb(0 0 0 / 0.5); color: #fff; backdrop-filter: blur(6px); }
  .fresh { position: absolute; left: 8px; top: 8px; height: 22px; padding: 0 9px; border-radius: 999px; background: var(--accent); color: var(--accent-ink); font-size: 0.72rem; font-weight: 700; line-height: 22px; box-shadow: var(--shadow-1); animation: fresh-in 420ms var(--ease-spring); }
  @keyframes fresh-in { from { scale: 0.6; opacity: 0; } }
  @media (prefers-reduced-motion: reduce) { .fresh { animation: none; } }
  strong { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  small { color: var(--text-3); font-size: 0.8rem; margin-top: -4px; }
</style>
