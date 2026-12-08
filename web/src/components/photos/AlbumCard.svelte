<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DotsThreeVertical from "phosphor-svelte/lib/DotsThreeVertical";
  import Images from "phosphor-svelte/lib/Images";
  import UsersThree from "phosphor-svelte/lib/UsersThree";
  import { cardMenu, MenuPress, openCardMenu } from "$lib/photos/cardMenu.svelte.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { mediaUrl } from "$lib/tokens.js";
  import Badge from "$components/ui/Badge.svelte";
  import Chip from "$components/ui/Chip.svelte";

  /**
   * `album` is a `PhotoAlbumCard`. Its kebab, a right click or a long press
   * open its quick actions (`CardMenu`); `onchanged()` follows one that
   * changes the list, as deleting or leaving it does.
   */
  let { album, onchanged = null } = $props();
  let loaded = $state(false);
  let shared = $derived(album.access !== "OWNER");
  // New since they last looked: a count, or "New" for one shared with them they've never opened.
  // How many are new since the viewer last looked; 0 when a shared album was never opened, which is new as a whole.
  let fresh = $derived(album.unread?.count ? album.unread.count : shared && album.unread && !album.unread.lastSeenAt ? 0 : null);

  let card = $state();
  let link = $state();
  let more = $state();
  let menuOpen = $derived(cardMenu.open && cardMenu.request?.card === card);
  const press = new MenuPress((anchor, sheet) => openCardMenu({ album, onchanged, card, anchor: anchor ?? more, returnTo: sheet ? link : more ?? link, sheet }));
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="card" bind:this={card} oncontextmenu={press.contextMenu} onpointerdown={press.down} onpointermove={press.move} onpointerup={press.end} onpointercancel={press.end} ontouchend={press.touchEnd}>
  <a class="hit" href={`/photos/albums/${album.id}`} data-sveltekit-preload-data="hover" bind:this={link} onclick={press.click}>
    <span class="cover">
      {#if album.cover?.thumbhash}<canvas use:thumbhash={album.cover.thumbhash} aria-hidden="true"></canvas>{/if}
      {#if album.cover?.thumbUrl}<img src={mediaUrl(album.cover.thumbUrl)} alt="" loading="lazy" class:loaded onload={() => (loaded = true)} />{:else if !album.cover}<span class="none"><Images size={28} /></span>{/if}
      {#if album.memberCount || shared}<span class="shared" title="Shared"><UsersThree size={14} /></span>{/if}
      {#if fresh != null}<span class="fresh" title="New since you last looked">{#if fresh}<Badge count={fresh} label="{fresh} new" />{:else}<Chip label="New" tone="progress" solid />{/if}</span>{/if}
    </span>
    <strong>{album.title}</strong>
    <small>{album.itemCount} {album.itemCount === 1 ? "item" : "items"}{shared ? ` · ${album.owner?.name ?? "Shared"}` : ""}</small>
  </a>
  <!-- Over the cover, beside the link rather than in it. -->
  <div class="over">
    <button class="more" type="button" bind:this={more} aria-label="More for {album.title}" aria-haspopup="menu" aria-expanded={menuOpen} onclick={() => openCardMenu({ album, onchanged, card, anchor: more, returnTo: more, sheet: false })}><DotsThreeVertical size={18} weight="bold" /></button>
  </div>
</div>

<style>
  .card { position: relative; min-width: 0; }
  .hit { display: grid; gap: 6px; min-width: 0; outline: none; }
  .cover { position: relative; aspect-ratio: 1; border-radius: var(--r); overflow: hidden; background: var(--surface-2); transition: transform var(--t) var(--ease-out), box-shadow var(--t) var(--ease-out); }
  .hit:hover .cover { transform: translateY(-2px); }
  .hit:active .cover { transform: scale(0.98); }
  .hit:focus-visible .cover { outline: 2px solid var(--focus); outline-offset: 3px; }
  .cover canvas, .cover img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  img { opacity: 0; transition: opacity 260ms var(--ease-out); }
  img.loaded { opacity: 1; }
  .none { position: absolute; inset: 0; display: grid; place-items: center; color: var(--text-3); }
  .shared { position: absolute; right: 8px; bottom: 8px; display: grid; place-items: center; width: 26px; height: 26px; border-radius: 50%; background: rgb(0 0 0 / 0.5); color: #fff; backdrop-filter: blur(6px); }
  .fresh { position: absolute; left: 8px; top: 8px; display: flex; animation: fresh-in 420ms var(--ease-spring); }
  @keyframes fresh-in { from { scale: 0.6; opacity: 0; } }
  strong { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  small { color: var(--text-3); font-size: 0.8rem; margin-top: -4px; }
  /* The kebab sits over the cover, which is square whatever the card's width. */
  .over { position: absolute; top: 0; left: 0; right: 0; aspect-ratio: 1; pointer-events: none; }
  .over > * { pointer-events: auto; }
  /* Shown on hover, as a poster's is, and for keys. */
  .more {
    position: absolute;
    top: 8px;
    right: 8px;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    background: rgb(7 8 11 / 0.62);
    backdrop-filter: blur(10px);
    color: var(--text);
    opacity: 0;
    transform: scale(0.8);
    transition: opacity 220ms var(--ease-out), transform 320ms var(--ease-spring), background var(--t);
  }
  .card:hover .more, .card:has(:focus-visible) .more, .more[aria-expanded="true"] { opacity: 1; transform: none; }
  .more:hover, .more[aria-expanded="true"] { background: rgb(7 8 11 / 0.86); }
  .more:active { transform: scale(0.9); }
  /* Touch has the long press instead: the system's callout and a text selection would fight it. */
  @media (hover: none) {
    .more { display: none; }
    .card { -webkit-touch-callout: none; user-select: none; -webkit-user-select: none; }
  }
  @media (prefers-reduced-motion: reduce) { .fresh { animation: none; } }
</style>
