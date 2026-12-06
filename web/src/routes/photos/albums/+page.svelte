<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Plus from "phosphor-svelte/lib/Plus";
  import SquaresFour from "phosphor-svelte/lib/SquaresFour";
  import { goto } from "$app/navigation";
  import { CreatePhotoAlbumStore } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AlbumCard from "$components/photos/AlbumCard.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import Dialog from "$components/ui/Dialog.svelte";

  let { data } = $props();
  let store = $derived(data.albums);
  let result = $derived($store);
  let albums = $derived(result.data?.photoAlbums ?? null);
  let error = $derived(failure(result));
  let mine = $derived(albums?.filter((album) => album.access === "OWNER") ?? []);
  let shared = $derived(albums?.filter((album) => album.access !== "OWNER") ?? []);
  // Without a library of their own there's nothing to fill an album with: only what others share.
  let own = $derived(!!app.photos.libraryId);

  let creating = $state(false);
  let title = $state("");
  let busy = $state(false);
  async function create(event) {
    event.preventDefault();
    busy = true;
    const made = await attempt(async () => (await request(new CreatePhotoAlbumStore(), { input: { title: title.trim() } })).createPhotoAlbum);
    busy = false;
    if (made) { creating = false; title = ""; goto(`/photos/albums/${made.id}`); }
  }
</script>

<svelte:head><title>Albums · Photos · NoFlex</title></svelte:head>

<div class="page">
  <PhotosHeader title="Albums" back="phone" subtitle={albums ? `${albums.length} ${albums.length === 1 ? "album" : "albums"}` : null}>
    {#snippet actions()}{#if own}<button class="btn primary" type="button" onclick={() => (creating = true)}><Plus size={18} />New album</button>{/if}{/snippet}
  </PhotosHeader>
  {#if error && !albums}
    <State kind="error" title="Albums couldn’t load" message={error} action={() => refetch(store)} />
  {:else if !albums}
    <div class="grid" aria-busy="true">{#each Array(6) as _}<div class="skeleton tile"></div>{/each}</div>
  {:else if !albums.length}
    {#if own}
      <State icon={SquaresFour} title="No albums yet" message="Gather photos for a trip or a person, then share the album with people on this server or by link.">
        <button class="btn sm" type="button" onclick={() => (creating = true)}><Plus size={16} />New album</button>
      </State>
    {:else}
      <State icon={SquaresFour} title="No albums yet" message="Albums people on this server share with you show up here." />
    {/if}
  {:else}
    {#if mine.length}<section><h2>Yours</h2><div class="grid stagger">{#each mine as album, i (album.id)}<div style:--i={i}><AlbumCard {album} onchanged={() => refetch(store)} /></div>{/each}</div></section>{/if}
    {#if shared.length}<section><h2>Shared with you</h2><div class="grid stagger">{#each shared as album, i (album.id)}<div style:--i={i}><AlbumCard {album} onchanged={() => refetch(store)} /></div>{/each}</div></section>{/if}
  {/if}
</div>

<Dialog bind:open={creating} title="New album" width={420}>
  <form id="new-album" onsubmit={create}><label class="field">Name<input bind:value={title} maxlength="200" required placeholder="Summer 2026" /></label></form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (creating = false)}>Cancel</button>
    <button class="btn primary" form="new-album" disabled={busy || !title.trim()}>Create</button>
  {/snippet}
</Dialog>

<style>
  section + section { margin-top: 36px; }
  h2 { font-size: 1.05rem; font-weight: 650; margin-bottom: 14px; }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(180px, 1fr)); gap: 22px 18px; }
  .skeleton.tile { aspect-ratio: 1; border-radius: var(--r); }
  @media (max-width: 759px) { .grid { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px 12px; } }
</style>
