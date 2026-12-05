<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import Plus from "phosphor-svelte/lib/Plus";
  import Images from "phosphor-svelte/lib/Images";
  import { CreatePhotoAlbumStore, PhotoAlbumsStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { addToAlbum } from "$lib/photos/actions.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";

  /**
   * Put `ids` (photos of the viewer's own) in an album they own or
   * contribute to, or in a new one. `ondone(album)` follows.
   */
  let { open = $bindable(false), ids = [], ondone = null } = $props();

  let albums = $state(null);
  let error = $state("");
  let title = $state("");
  let busy = $state(false);

  $effect(() => {
    if (!open) return;
    title = "";
    error = "";
    request(new PhotoAlbumsStore(), {}, { policy: "CacheAndNetwork" })
      .then((data) => { albums = data.photoAlbums.filter((album) => album.access !== "VIEWER"); })
      .catch((cause) => { error = cause.message; });
  });

  async function done(album, added) {
    open = false;
    toast(`Added to ${album.title}`, "success", { label: "Open", run: () => goto(`/photos/albums/${album.id}`) });
    ondone?.(album, added);
  }

  async function choose(album) {
    busy = true;
    const result = await attempt(() => addToAlbum(album.id, ids));
    busy = false;
    if (result) done(result, ids);
  }

  async function create(event) {
    event.preventDefault();
    busy = true;
    const made = await attempt(async () => (await request(new CreatePhotoAlbumStore(), { input: { title: title.trim(), workIds: ids } })).createPhotoAlbum);
    busy = false;
    if (made) done(made, ids);
  }
</script>

<Dialog bind:open title="Add to an album" description={`${ids.length} ${ids.length === 1 ? "photo" : "photos"}. Only your own go in; anyone the album is shared with sees them, through its links too.`} width={460}>
  <form class="new" onsubmit={create}>
    <label class="field grow">New album<input bind:value={title} maxlength="200" placeholder="Name it" required /></label>
    <button class="btn primary" disabled={busy || !title.trim()}><Plus size={18} />Create</button>
  </form>
  {#if error}
    <p class="error" role="alert">{error}</p>
  {:else if albums === null}
    <div class="stack" aria-busy="true">{#each Array(3) as _}<div class="skeleton row"></div>{/each}</div>
  {:else if albums.length}
    <ul class="albums">
      {#each albums as album (album.id)}
        <li>
          <button type="button" disabled={busy} onclick={() => choose(album)}>
            <span class="cover">
              {#if album.cover?.thumbhash}<canvas use:thumbhash={album.cover.thumbhash} aria-hidden="true"></canvas>{/if}
              {#if album.cover?.thumbUrl}<img src={mediaUrl(album.cover.thumbUrl)} alt="" />{:else if !album.cover}<Images size={18} />{/if}
            </span>
            <span class="text"><strong>{album.title}</strong><small>{album.itemCount} {album.itemCount === 1 ? "item" : "items"}{album.access === "CONTRIBUTOR" ? ` · ${album.owner?.name ?? "someone"}’s` : ""}</small></span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</Dialog>

<style>
  .new { display: flex; gap: 10px; align-items: flex-end; margin-bottom: 18px; }
  .grow { flex: 1; }
  .albums { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; max-height: 46vh; overflow-y: auto; }
  .albums button { display: flex; align-items: center; gap: 12px; width: 100%; padding: 8px; border-radius: var(--r-s); text-align: left; transition: background var(--t-fast); }
  .albums button:hover:not(:disabled) { background: var(--surface-2); }
  .cover { position: relative; display: grid; place-items: center; width: 48px; height: 48px; border-radius: var(--r-xs); overflow: hidden; background: var(--surface-2); color: var(--text-3); flex: none; }
  .cover canvas, .cover img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .text { display: grid; gap: 2px; min-width: 0; }
  .text strong { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .text small { color: var(--text-3); font-size: 0.8rem; }
  .skeleton.row { height: 60px; border-radius: var(--r-s); }
  .error { color: var(--danger); }
</style>
