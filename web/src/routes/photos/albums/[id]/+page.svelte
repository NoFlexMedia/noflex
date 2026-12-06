<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ChatsCircle from "phosphor-svelte/lib/ChatsCircle";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import Heart from "phosphor-svelte/lib/Heart";
  import ImagesSquare from "phosphor-svelte/lib/ImagesSquare";
  import LinkSimple from "phosphor-svelte/lib/LinkSimple";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Plus from "phosphor-svelte/lib/Plus";
  import SignOut from "phosphor-svelte/lib/SignOut";
  import Trash from "phosphor-svelte/lib/Trash";
  import UploadSimple from "phosphor-svelte/lib/UploadSimple";
  import UsersThree from "phosphor-svelte/lib/UsersThree";
  import { onDestroy, untrack } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import { goto, pushState } from "$app/navigation";
  import { DeletePhotoAlbumStore, MarkPhotoAlbumSeenStore, PhotoAlbumFeedStore, PhotoAlbumFeedUpdatesStore, RemovePhotoAlbumMemberStore, UpdatePhotoAlbumStore } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { LiveQuery } from "$lib/liveQuery.svelte.js";
  import { Thread } from "$lib/photos/social.svelte.js";
  import { Timeline } from "$lib/photos/timeline.svelte.js";
  import { ACCEPT, uploads } from "$lib/photos/upload.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { attempt, confirmAction, toast } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AlbumFidelity from "$components/photos/AlbumFidelity.svelte";
  import LinkSheet from "$components/photos/LinkSheet.svelte";
  import MembersSheet from "$components/photos/MembersSheet.svelte";
  import { downloadAlbum } from "$components/photos/download.js";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import ScopeView from "$components/photos/ScopeView.svelte";
  import AlbumPanel from "$components/photos/social/AlbumPanel.svelte";
  import LikeButton from "$components/photos/social/LikeButton.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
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
  // The queue adds each to the album it was sent into; this only redraws.
  let picker = $state();
  $effect(() => {
    const albumId = data.id;
    return uploads.listen((event) => {
      if (event.kind === "added" && event.albumId === albumId) void reload();
    });
  });
  function picked(event) {
    const files = [...(event.currentTarget.files ?? [])];
    event.currentTarget.value = "";
    if (files.length && uploads.add(files, { albumId: data.id }) === files.length) toast("None of those are photos or videos NoFlex reads.", "error");
  }

  // ---- Sheets ----
  let membersOpen = $state(false);
  let fidelityOpen = $state(false);
  let linksOpen = $state(false);

  // ---- Likes, comments and activity: pushed as they happen ----
  let feed = $state(null);
  $effect(() => {
    const next = new LiveQuery(new PhotoAlbumFeedStore(), [new PhotoAlbumFeedUpdatesStore()], 20000);
    feed = next;
    return next.start({ id: data.id });
  });
  let entries = $derived(feed?.data?.photoAlbumActivity ?? null);
  let albumThread = $derived(new Thread(data.id));
  // The album's likes, read again with each change to its activity.
  $effect(() => {
    void entries;
    const thread = albumThread;
    untrack(() => thread.load());
  });

  // What was new when the album was opened, then what came while the panel was shut.
  const wide = new MediaQuery("min-width: 1100px");
  const phone = new MediaQuery("max-width: 759px");
  let panelOpen = $state(false);
  let since = $state(null);
  let unreadAtOpen = $state(0);
  let countedFrom = $state(Date.now());
  let firstLook = $state(null);
  $effect(() => {
    if (!album || firstLook === album.id) return;
    firstLook = album.id;
    since = album.unread?.since ?? null;
    unreadAtOpen = album.unread?.count ?? 0;
    countedFrom = Date.now();
    panelOpen = wide.current && (album.memberCount > 0 || album.access !== "OWNER");
  });
  const byOthersAfter = (at) => (entries ?? []).filter((entry) => entry.actor?.id !== app.viewer?.id && Date.parse(entry.at) > at).length;
  let unseen = $derived(panelOpen ? 0 : unreadAtOpen + byOthersAfter(countedFrom));
  $effect(() => {
    if (panelOpen) untrack(() => { unreadAtOpen = 0; countedFrom = Date.now(); });
  });
  // Looking at the album is seeing what's new in it, for the Albums list.
  let seenTimer;
  let albumId = $derived(album?.id ?? null);
  $effect(() => {
    if (!albumId || !entries) return;
    const id = albumId;
    clearTimeout(seenTimer);
    seenTimer = setTimeout(() => { if (!document.hidden) request(new MarkPhotoAlbumSeenStore(), { id }).catch(() => {}); }, 1200);
  });
  let social = $derived({ albumId: data.id, changed: entries });
  function openPhoto(workId) {
    if (!wide.current) panelOpen = false;
    pushState("", { photo: workId });
  }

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

  onDestroy(() => clearTimeout(seenTimer));
</script>

<svelte:head><title>{album?.title ?? "Album"} · Photos · NoFlex</title></svelte:head>

<input class="picker" type="file" multiple accept={ACCEPT} bind:this={picker} onchange={picked} tabindex="-1" aria-hidden="true" />

<div class="page" class:paneled={wide.current && panelOpen && album}>
  <div class="main">
  {#if error && !album}
    <State kind="error" title="This album couldn’t load" message={error} action={() => refetch(store)} />
  {:else if result.data && !album}
    <State icon={ImagesSquare} title="This album isn’t here" message="It was deleted, or it isn’t shared with you any more.">
      <a class="btn sm" href="/photos/albums">All albums</a>
    </State>
  {:else if !album}
    <div class="stack" aria-busy="true"><div class="skeleton head"></div><div class="skeleton grid"></div></div>
  {:else}
    <PhotosHeader back title={album.title} subtitle={`${album.itemCount} ${album.itemCount === 1 ? "item" : "items"}${owner ? "" : ` · ${album.owner?.name ?? "Someone"}’s`}${album.memberCount ? ` · shared with ${album.memberCount}` : ""}`}>
      {#snippet cover()}{#if album.cover?.thumbUrl}<img class="album-cover" src={mediaUrl(album.cover.thumbUrl)} alt="" />{/if}{/snippet}
      {#snippet details()}{#if album.description}<p class="description">{album.description}</p>{/if}{/snippet}
      {#snippet actions()}
        {#if canAdd}
          <a class="btn primary" href={`/photos?addTo=${album.id}`}><Plus size={18} />Add photos</a>
          {#if app.photos.libraryId && !phone.current}<button class="icon-btn solid" type="button" aria-label="Upload into this album" title="Upload into this album" onclick={() => picker.click()}><UploadSimple /></button>{/if}
        {/if}
        {#if !phone.current}
          <button class="icon-btn solid" type="button" aria-label="Shared with" title="Shared with" onclick={() => (membersOpen = true)}><UsersThree /></button>
          {#if owner}<button class="icon-btn solid" type="button" aria-label="Share by link" title="Share by link" onclick={() => (linksOpen = true)}><LinkSimple /></button>{/if}
          <LikeButton thread={albumThread} solid />
        {/if}
        <button class="icon-btn solid panel-toggle" type="button" aria-label={unseen ? `Activity and comments, ${unseen} new` : "Activity and comments"} title="Activity and comments" aria-pressed={panelOpen} onclick={() => (panelOpen = !panelOpen)}>
          <ChatsCircle />
          {#if unseen}<span class="unseen">{unseen > 99 ? "99+" : unseen}</span>{/if}
        </button>
      {/snippet}
      {#snippet menu()}
        <!-- A phone keeps its row to one line: sharing, liking and uploading are in here there. -->
        {#if phone.current}
          {#if canAdd && app.photos.libraryId}<MenuItem icon={UploadSimple} onSelect={() => picker.click()}>Upload into this album</MenuItem>{/if}
          <MenuItem icon={UsersThree} onSelect={() => (membersOpen = true)}>Shared with</MenuItem>
          {#if owner}<MenuItem icon={LinkSimple} onSelect={() => (linksOpen = true)}>Share by link</MenuItem>{/if}
          {#if albumThread.likes}<MenuItem icon={Heart} onSelect={() => albumThread.toggleLike()}>{albumThread.likes.liked ? "Unlike" : "Like"}</MenuItem>{/if}
        {/if}
        {#if album.itemCount}<MenuItem icon={DownloadSimple} onSelect={() => attempt(() => downloadAlbum(album.id))}>Download</MenuItem>{/if}
        {#if owner}
          <MenuItem icon={PencilSimple} onSelect={startEdit}>Rename or describe…</MenuItem>
          <MenuItem icon={HardDrives} onSelect={() => (fidelityOpen = true)}>Keep photos as…</MenuItem>
          <MenuItem icon={Trash} danger onSelect={remove}>Delete album</MenuItem>
        {:else}
          <MenuItem icon={SignOut} danger onSelect={leave}>Leave album</MenuItem>
        {/if}
      {/snippet}
    </PhotosHeader>
    {#if timeline?.loaded && !timeline.months.length}
      <State icon={ImagesSquare} title="Nothing in it yet" message={canAdd ? "Add photos from your timeline, or upload some straight in. They stay in your library, on your storage." : "Its owner hasn’t added anything yet."}>
        {#if canAdd}<a class="btn sm" href={`/photos?addTo=${album.id}`}><Plus size={16} />Add photos</a>{/if}
      </State>
    {:else if timeline}
      {#key timeline}<ScopeView {timeline} kind="album" {album} {ownerName} {social} onchanged={() => refetch(store)} />{/key}
    {/if}
  {/if}
  </div>
  {#if wide.current && panelOpen && album}
    <aside class="side">
      <AlbumPanel feed={entries} error={feed?.error} likes={albumThread} {since} onopen={openPhoto} onretry={() => feed?.refresh()} />
    </aside>
  {/if}
</div>

{#if album}
  <MembersSheet bind:open={membersOpen} {album} onchanged={() => refetch(store)} />
  {#if owner}<AlbumFidelity bind:open={fidelityOpen} {album} onsaved={() => refetch(store)} />{/if}
  <LinkSheet bind:open={linksOpen} albumId={album.id} links={album.links} onchanged={() => refetch(store)} />
{/if}

{#if album && !wide.current}
  <Dialog bind:open={panelOpen} title="Activity" description="Likes, comments, and who added what." variant="sheet" width={440}>
    <div class="sheet-panel"><AlbumPanel feed={entries} error={feed?.error} likes={albumThread} {since} onopen={openPhoto} onretry={() => feed?.refresh()} heading={false} /></div>
  </Dialog>
{/if}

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

<style>
  .picker { display: none; }
  .description { white-space: pre-line; max-width: 70ch; }
  .album-cover { width: 64px; height: 64px; border-radius: var(--r); object-fit: cover; background: var(--surface-2); }
  @media (max-width: 759px) { .album-cover { display: none; } }
  .skeleton.head { height: 64px; width: 280px; border-radius: 12px; }
  .skeleton.grid { height: 60vh; border-radius: 12px; }
  .form { display: grid; gap: 16px; }
  .page.paneled { display: grid; grid-template-columns: minmax(0, 1fr) 380px; gap: 28px; align-items: start; }
  .main { min-width: 0; }
  .side { position: sticky; top: calc(var(--topbar-h) + 12px); height: min(calc(100dvh - 170px), 900px); padding: 18px 16px 16px; border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); animation: side-in var(--t) var(--ease-out); }
  @keyframes side-in { from { opacity: 0; translate: 16px 0; } }
  .sheet-panel { height: calc(100dvh - 150px); }
  .panel-toggle { position: relative; }
  .unseen { position: absolute; top: -3px; right: -3px; min-width: 18px; height: 18px; padding: 0 5px; border-radius: 999px; background: var(--accent); color: var(--accent-ink); font-size: 0.68rem; font-weight: 700; line-height: 18px; text-align: center; }
  @media (prefers-reduced-motion: reduce) { .side { animation: none; } }
</style>
