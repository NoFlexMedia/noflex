<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ClockCounterClockwise from "phosphor-svelte/lib/ClockCounterClockwise";
  import DotsThree from "phosphor-svelte/lib/DotsThree";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import ImagesSquare from "phosphor-svelte/lib/ImagesSquare";
  import LinkSimple from "phosphor-svelte/lib/LinkSimple";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Plus from "phosphor-svelte/lib/Plus";
  import SignOut from "phosphor-svelte/lib/SignOut";
  import Trash from "phosphor-svelte/lib/Trash";
  import UploadSimple from "phosphor-svelte/lib/UploadSimple";
  import UsersThree from "phosphor-svelte/lib/UsersThree";
  import { onDestroy } from "svelte";
  import { goto } from "$app/navigation";
  import { DeletePhotoAlbumStore, PhotoAlbumActivityStore, RemovePhotoAlbumMemberStore, UpdatePhotoAlbumStore } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { addToAlbum } from "$lib/photos/actions.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { Timeline } from "$lib/photos/timeline.svelte.js";
  import { ACCEPT, uploads } from "$lib/photos/upload.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { attempt, confirmAction, toast } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AlbumFidelity from "$components/photos/AlbumFidelity.svelte";
  import LinkSheet from "$components/photos/LinkSheet.svelte";
  import MembersSheet from "$components/photos/MembersSheet.svelte";
  import ScopeView from "$components/photos/ScopeView.svelte";
  import UploadTray from "$components/photos/UploadTray.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";

  let { data } = $props();
  let store = $derived(data.album);
  let result = $derived($store);
  let album = $derived(result.data?.photoAlbum ?? null);
  let error = $derived(failure(result));
  let owner = $derived(album?.access === "OWNER");
  let canAdd = $derived(album && album.access !== "VIEWER");

  // The album's photos, a new timeline for each album.
  let timeline = $state(null);
  $effect(() => {
    const next = new Timeline({ album: data.id });
    timeline = next;
    next.refresh().catch(() => {});
    return () => next.dispose();
  });
  const reload = () => Promise.all([refetch(store), timeline?.refresh()]);
  const names = $derived(new Map([[album?.owner?.id, album?.owner?.name], ...(album?.members ?? []).map((m) => [m.userId, m.name])]));
  const ownerName = (id) => (id === app.viewer?.id ? null : names.get(id) ?? "Someone");

  // ---- Uploading straight into it: the photos land in the uploader's own library ----
  let picker = $state();
  let landedIds = [];
  let landedTimer;
  $effect(() => {
    const albumId = data.id;
    uploads.onLanded = (workId) => {
      if (workId) landedIds.push(workId);
      clearTimeout(landedTimer);
      landedTimer = setTimeout(async () => {
        const ids = landedIds.splice(0);
        if (ids.length && (await attempt(() => addToAlbum(albumId, ids)))) await reload();
      }, 700);
    };
    return () => { clearTimeout(landedTimer); uploads.onLanded = null; };
  });
  function picked(event) {
    const files = [...(event.currentTarget.files ?? [])];
    event.currentTarget.value = "";
    if (files.length && uploads.add(files) === files.length) toast("None of those are photos or videos NoFlex reads.", "error");
  }

  // ---- Sheets ----
  let membersOpen = $state(false);
  let fidelityOpen = $state(false);
  let linksOpen = $state(false);
  let activityOpen = $state(false);
  let activity = $state(null);
  $effect(() => {
    if (!activityOpen) return;
    activity = null;
    request(new PhotoAlbumActivityStore(), { id: data.id })
      .then((value) => { activity = value.photoAlbum?.activity ?? []; })
      .catch((cause) => { activity = []; toast(cause.message, "error"); });
  });

  let editing = $state(false);
  let form = $state({ title: "", description: "" });
  function startEdit() {
    form = { title: album.title, description: album.description ?? "" };
    editing = true;
  }
  async function save(event) {
    event.preventDefault();
    const saved = await attempt(() => request(new UpdatePhotoAlbumStore(), { id: album.id, input: { title: form.title, description: form.description || null, coverWorkId: album.coverWorkId } }), "Album saved");
    if (saved) { editing = false; await refetch(store); }
  }
  async function remove() {
    const ok = await confirmAction({ title: `Delete “${album.title}”?`, message: "The album goes for everyone it’s shared with, with its links. The photos stay in their owners’ libraries.", confirmLabel: "Delete album", danger: true });
    if (ok && (await attempt(() => request(new DeletePhotoAlbumStore(), { id: album.id }), "Album deleted"))) goto("/photos/albums");
  }
  async function leave() {
    const ok = await confirmAction({ title: `Leave “${album.title}”?`, message: "You stop seeing it, and any photos you added leave it. They stay in your library.", confirmLabel: "Leave", danger: true });
    if (ok && (await attempt(() => request(new RemovePhotoAlbumMemberStore(), { id: album.id, userId: app.viewer.id }), "You left the album"))) goto("/photos/albums");
  }

  const ago = (value) => new Date(value).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  const said = (entry) => {
    const who = entry.actor?.name ?? "Someone";
    if (entry.kind === "ADDED") return `${who} added ${entry.itemCount} ${entry.itemCount === 1 ? "photo" : "photos"}`;
    if (entry.kind === "JOINED") return `${who} joined`;
    return `${who} left`;
  };
  onDestroy(() => clearTimeout(landedTimer));
</script>

<svelte:head><title>{album?.title ?? "Album"} · Photos · NoFlex</title></svelte:head>

<input class="picker" type="file" multiple accept={ACCEPT} bind:this={picker} onchange={picked} tabindex="-1" aria-hidden="true" />

<div class="page">
  {#if error && !album}
    <State kind="error" title="This album couldn’t load" message={error} action={() => refetch(store)} />
  {:else if result.data && !album}
    <State icon={ImagesSquare} title="This album isn’t here" message="It was deleted, or it isn’t shared with you any more.">
      <a class="btn sm" href="/photos/albums">All albums</a>
    </State>
  {:else if !album}
    <div class="stack" aria-busy="true"><div class="skeleton head"></div><div class="skeleton grid"></div></div>
  {:else}
    <header class="page-head">
      <div>
        <h1>{album.title}</h1>
        <p>{album.itemCount} {album.itemCount === 1 ? "item" : "items"}{owner ? "" : ` · ${album.owner?.name ?? "Someone"}’s`}{album.memberCount ? ` · shared with ${album.memberCount}` : ""}</p>
        {#if album.description}<p class="description">{album.description}</p>{/if}
      </div>
      <div class="actions">
        {#if canAdd}
          <a class="btn primary" href={`/photos?addTo=${album.id}`}><Plus size={18} />Add photos</a>
          {#if app.photos.libraryId}<button class="icon-btn solid" type="button" aria-label="Upload into this album" title="Upload into this album" onclick={() => picker.click()}><UploadSimple /></button>{/if}
        {/if}
        <button class="icon-btn solid" type="button" aria-label="Shared with" title="Shared with" onclick={() => (membersOpen = true)}><UsersThree /></button>
        {#if owner}<button class="icon-btn solid" type="button" aria-label="Share by link" title="Share by link" onclick={() => (linksOpen = true)}><LinkSimple /></button>{/if}
        <button class="icon-btn solid" type="button" aria-label="Activity" title="Activity" onclick={() => (activityOpen = true)}><ClockCounterClockwise /></button>
        <Menu width={220}>
          {#snippet trigger(props)}<button {...props} class="icon-btn solid" aria-label="More"><DotsThree weight="bold" /></button>{/snippet}
          {#if owner}
            <MenuItem icon={PencilSimple} onSelect={startEdit}>Rename or describe…</MenuItem>
            <MenuItem icon={HardDrives} onSelect={() => (fidelityOpen = true)}>Keep photos as…</MenuItem>
            <MenuItem icon={Trash} danger onSelect={remove}>Delete album</MenuItem>
          {:else}
            <MenuItem icon={SignOut} danger onSelect={leave}>Leave album</MenuItem>
          {/if}
        </Menu>
      </div>
    </header>
    {#if timeline?.loaded && !timeline.months.length}
      <State icon={ImagesSquare} title="Nothing in it yet" message={canAdd ? "Add photos from your timeline, or upload some straight in. They stay in your library, on your storage." : "Its owner hasn’t added anything yet."}>
        {#if canAdd}<a class="btn sm" href={`/photos?addTo=${album.id}`}><Plus size={16} />Add photos</a>{/if}
      </State>
    {:else if timeline}
      {#key timeline}<ScopeView {timeline} kind="album" {album} {ownerName} onchanged={() => refetch(store)} />{/key}
    {/if}
  {/if}
</div>

{#if album}
  <MembersSheet bind:open={membersOpen} {album} onchanged={() => refetch(store)} />
  {#if owner}<AlbumFidelity bind:open={fidelityOpen} {album} onsaved={() => refetch(store)} />{/if}
  <LinkSheet bind:open={linksOpen} albumId={album.id} links={album.links} onchanged={() => refetch(store)} />
{/if}

<Dialog bind:open={activityOpen} title="Activity" description="Who added what, and who came and went." variant="sheet" width={420}>
  {#if activity === null}
    <div class="stack" aria-busy="true">{#each Array(4) as _}<div class="skeleton line"></div>{/each}</div>
  {:else if !activity.length}
    <p class="quiet">Nothing yet.</p>
  {:else}
    <ol class="activity">
      {#each activity as entry (entry.id)}
        <li>
          <span class="avatar" aria-hidden="true">{(entry.actor?.name ?? "?").slice(0, 1).toUpperCase()}</span>
          <div>
            <p>{said(entry)}</p>
            <small>{ago(entry.at)}</small>
            {#if entry.items.length}
              <span class="thumbs">
                {#each entry.items as item (item.workId)}
                  <span class="thumb">{#if item.thumbhash}<canvas use:thumbhash={item.thumbhash} aria-hidden="true"></canvas>{/if}{#if item.thumbUrl}<img src={mediaUrl(item.thumbUrl)} alt="" loading="lazy" />{/if}</span>
                {/each}
              </span>
            {/if}
          </div>
        </li>
      {/each}
    </ol>
  {/if}
</Dialog>

<Dialog bind:open={editing} title="Album" width={460}>
  <form id="album-edit" class="form" onsubmit={save}>
    <label class="field">Name<input bind:value={form.title} maxlength="200" required /></label>
    <label class="field">Description<textarea bind:value={form.description} maxlength="2000"></textarea></label>
  </form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (editing = false)}>Cancel</button>
    <button class="btn primary" form="album-edit">Save</button>
  {/snippet}
</Dialog>

<UploadTray />

<style>
  .picker { display: none; }
  .description { white-space: pre-line; max-width: 70ch; }
  .skeleton.head { height: 64px; width: 280px; border-radius: 12px; }
  .skeleton.grid { height: 60vh; border-radius: 12px; }
  .skeleton.line { height: 52px; border-radius: 10px; }
  .form { display: grid; gap: 16px; }
  .quiet { color: var(--text-3); }
  .activity { list-style: none; margin: 0; padding: 0; display: grid; gap: 18px; }
  .activity li { display: flex; gap: 12px; }
  .activity p { font-weight: 550; }
  .activity small { color: var(--text-3); font-size: 0.8rem; }
  .thumbs { display: flex; gap: 4px; margin-top: 8px; flex-wrap: wrap; }
  .thumb { position: relative; width: 52px; height: 52px; border-radius: 6px; overflow: hidden; background: var(--surface-2); }
  .thumb canvas, .thumb img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
</style>
