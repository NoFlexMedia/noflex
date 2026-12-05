<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CloudArrowUp from "phosphor-svelte/lib/CloudArrowUp";
  import FileZip from "phosphor-svelte/lib/FileZip";
  import FolderSimplePlus from "phosphor-svelte/lib/FolderSimplePlus";
  import GearSix from "phosphor-svelte/lib/GearSix";
  import Images from "phosphor-svelte/lib/Images";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import UploadSimple from "phosphor-svelte/lib/UploadSimple";
  import { onDestroy, untrack } from "svelte";
  import { goto, pushState, replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import { MovePhotosToLockedFolderStore, PhotoLockedFolderStore, graphql } from "$houdini";
  import { bytes } from "$lib/format.js";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { Timeline } from "$lib/photos/timeline.svelte.js";
  import { ACCEPT, filesFromDrop, uploads } from "$lib/photos/upload.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import LibrarySettings from "$components/photos/LibrarySettings.svelte";
  import TakeoutImport from "$components/photos/TakeoutImport.svelte";
  import UnlockDialog from "$components/photos/UnlockDialog.svelte";
  import { downloadPhotos } from "$components/photos/download.js";
  import TimelineView from "$components/photos/Timeline.svelte";
  import UploadTray from "$components/photos/UploadTray.svelte";
  import Viewer from "$components/photos/Viewer.svelte";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";

  let { data } = $props();
  let home = $derived(data.home);
  let result = $derived($home);
  let library = $derived(result.data?.photoLibrary ?? null);
  let policy = $derived(result.data?.photoPolicy ?? null);
  let error = $derived(failure(result));

  const timeline = new Timeline();
  $effect(() => {
    const rows = result.data?.photoTimeline;
    if (rows) untrack(() => timeline.setMonths(rows));
  });
  onDestroy(() => timeline.dispose());
  let total = $derived(timeline.months.reduce((sum, month) => sum + month.count, 0));

  // Uploads that land redraw the timeline and the usage, a moment after the last of a burst.
  let landedTimer;
  uploads.onLanded = () => {
    clearTimeout(landedTimer);
    landedTimer = setTimeout(() => refetch(home), 700);
  };
  onDestroy(() => { clearTimeout(landedTimer); uploads.onLanded = null; });

  // ---- Creating the library ----
  const create = graphql(`
    mutation CreateMyPhotoLibrary($name: String!) { createPhotoLibrary(name: $name) { libraryId } }
  `);
  let name = $state("Photos");
  let creating = $state(false);
  async function createLibrary(event) {
    event.preventDefault();
    creating = true;
    const made = await attempt(() => create.mutate({ name: name.trim() || "Photos" }));
    creating = false;
    if (!made) return;
    app.photos = { ...app.photos, libraryId: made.data.createPhotoLibrary.libraryId };
    await refetch(home);
  }

  // ---- Uploading ----
  let filePicker = $state();
  let folderPicker = $state();
  function queue(files) {
    if (!library) return;
    const list = [...files];
    const ignored = uploads.add(list);
    if (ignored && ignored === list.length) toast("None of those are photos or videos NoFlex reads.", "error");
    else if (ignored) toast(`Left out ${ignored} ${ignored === 1 ? "file that isn’t a photo or video" : "files that aren’t photos or videos"}.`);
  }
  function picked(event) {
    queue(event.currentTarget.files ?? []);
    event.currentTarget.value = "";
  }

  let dragDepth = $state(0);
  const carriesFiles = (event) => event.dataTransfer?.types.includes("Files");
  function dragenter(event) { if (library && carriesFiles(event)) { event.preventDefault(); dragDepth++; } }
  function dragleave(event) { if (library && carriesFiles(event)) dragDepth = Math.max(0, dragDepth - 1); }
  function dragover(event) { if (library && carriesFiles(event)) { event.preventDefault(); event.dataTransfer.dropEffect = "copy"; } }
  async function drop(event) {
    if (!library || !carriesFiles(event)) return;
    event.preventDefault();
    dragDepth = 0;
    queue(await filesFromDrop(event.dataTransfer));
  }

  // ---- Viewing: a history entry of its own, so Back closes it ----
  let viewing = $derived(page.state.photo ?? null);
  const openPhoto = (asset) => pushState("", { photo: asset.workId });
  const stepTo = (id) => replaceState("", { photo: id });
  const closePhoto = () => history.back();

  // ---- Moving one into the Locked Folder, unlocking it first if need be ----
  let viewerElement = $state(null);
  let unlockOpen = $state(false);
  let pendingMove = null;
  async function moveToLocked(id) {
    const folder = await attempt(() => request(new PhotoLockedFolderStore()));
    if (!folder) return;
    const state = folder.photoLockedFolder;
    if (!state.setUp) {
      toast("Set up your Locked Folder first.", "info", { label: "Set up", run: () => goto("/photos/locked") });
      return;
    }
    if (!state.unlockedUntil) {
      pendingMove = id;
      unlockOpen = true;
      return;
    }
    await finishMove(id);
  }
  async function finishMove(id) {
    const assets = timeline.assets;
    const index = assets.findIndex((asset) => asset.workId === id);
    const moved = await attempt(() => request(new MovePhotosToLockedFolderStore(), { workIds: [id] }), "Moved to your Locked Folder");
    if (!moved) return;
    const month = assets[index]?.takenMonth;
    const next = assets[index + 1] ?? assets[index - 1];
    if (next) stepTo(next.workId);
    else closePhoto();
    await timeline.refresh();
    if (month) await timeline.load(month, true);
    void refetch(home);
  }

  let settingsOpen = $state(false);
  let takeoutOpen = $state(false);
  let used = $derived(library ? library.usage.storedBytes + library.usage.reservedBytes : 0);
</script>

<svelte:window ondragenter={dragenter} ondragleave={dragleave} ondragover={dragover} ondrop={drop} />
<svelte:head><title>Photos · NoFlex</title></svelte:head>

<input class="picker" type="file" multiple accept={ACCEPT} bind:this={filePicker} onchange={picked} tabindex="-1" aria-hidden="true" />
<input class="picker" type="file" multiple webkitdirectory bind:this={folderPicker} onchange={picked} tabindex="-1" aria-hidden="true" />

<div class="page">
  {#if error && !result.data}
    <State kind="error" title="Photos couldn’t load" message={error} action={() => refetch(home)} />
  {:else if !result.data}
    <div class="stack" aria-busy="true"><div class="skeleton head"></div><div class="skeleton grid"></div></div>
  {:else if !library}
    {#if app.photos.canCreate || policy?.canCreateLibrary}
      <section class="welcome fade-up">
        <span class="glyph"><Images size={28} /></span>
        <h1>Your photos, on your server</h1>
        <p>Back up your phone and upload from here. Your library is yours alone: nobody else on this server can see it, administrators included, and it’s encrypted on disk.</p>
        <form class="row" onsubmit={createLibrary}>
          <label class="field name">Library name<input bind:value={name} maxlength="100" required /></label>
          <button class="btn primary" disabled={creating}>{#if creating}<span class="spinner sm"></span>{/if}Start my library</button>
        </form>
      </section>
    {:else}
      <State icon={LockSimple} title="Photos isn’t on for you yet" message="An administrator chooses who can keep a Photos library on this server. Ask them to turn it on for your account." />
    {/if}
  {:else}
    <header class="page-head">
      <div>
        <h1>Photos</h1>
        <p>{total} {total === 1 ? "photo or video" : "photos and videos"} · {used ? bytes(used) : "0 B"}{#if library.quotaBytes != null}{` of ${bytes(library.quotaBytes)}`}{/if}</p>
      </div>
      <div class="actions">
        <Menu width={230}>
          {#snippet trigger(props)}<button {...props} class="btn primary"><UploadSimple size={18} />Upload</button>{/snippet}
          <MenuItem icon={CloudArrowUp} onSelect={() => filePicker.click()}>Photos and videos…</MenuItem>
          <MenuItem icon={FolderSimplePlus} onSelect={() => folderPicker.click()}>A whole folder…</MenuItem>
          <MenuItem icon={FileZip} onSelect={() => (takeoutOpen = true)}>From Google Takeout…</MenuItem>
        </Menu>
        <a class="icon-btn" href="/photos/locked" aria-label="Locked Folder"><LockSimple /></a>
        <button class="icon-btn" type="button" aria-label="Photos settings" onclick={() => (settingsOpen = true)}><GearSix /></button>
      </div>
    </header>

    {#if timeline.loaded && !timeline.months.length}
      <State icon={Images} title="Nothing here yet" message="Drop photos and videos anywhere on this page, or upload a folder of them. Your phone can back up here too, from the NoFlex app.">
        <button class="btn sm" type="button" onclick={() => filePicker.click()}><UploadSimple size={16} />Upload</button>
      </State>
    {:else}
      <TimelineView {timeline} onopen={openPhoto} ondownload={(month) => attempt(() => downloadPhotos({ month }))} />
    {/if}
  {/if}
</div>

{#if dragDepth > 0}
  <div class="drop" aria-hidden="true"><div><CloudArrowUp size={40} /><strong>Drop to upload</strong><span>Photos, videos and whole folders</span></div></div>
{/if}

{#if viewing}
  <Viewer assets={timeline.assets} id={viewing} onclose={closePhoto} onstep={stepTo} onmove={moveToLocked} bind:element={viewerElement} />
{/if}

<UploadTray />
<LibrarySettings bind:open={settingsOpen} {library} {policy} onsaved={() => refetch(home)} />
<TakeoutImport bind:open={takeoutOpen} onimported={() => refetch(home)} />
<UnlockDialog bind:open={unlockOpen} portal={viewerElement} reason="Unlock it to move this photo there." onunlocked={() => { const id = pendingMove; pendingMove = null; if (id) void finishMove(id); }} />

<style>
  .picker { display: none; }
  .skeleton.head { height: 64px; width: 280px; border-radius: 12px; }
  .skeleton.grid { height: 60vh; border-radius: 12px; }
  .welcome { display: grid; justify-items: start; gap: 14px; max-width: 560px; margin: clamp(24px, 8vh, 96px) auto 0; }
  .welcome .glyph { display: grid; place-items: center; width: 60px; height: 60px; border-radius: 18px; background: var(--accent-soft); color: var(--accent); }
  .welcome h1 { font-size: clamp(1.8rem, 3vw, 2.4rem); }
  .welcome p { color: var(--text-2); line-height: 1.55; }
  .welcome form { align-items: flex-end; margin-top: 8px; width: 100%; }
  .welcome .name { flex: 1; min-width: 200px; }
  .drop { position: fixed; inset: 0; z-index: 80; display: grid; place-items: center; background: rgb(7 8 11 / 0.72); backdrop-filter: blur(6px); pointer-events: none; animation: drop-in 160ms var(--ease-out); }
  .drop > div { display: grid; justify-items: center; gap: 8px; padding: 40px 56px; border-radius: var(--r-xl); border: 2px dashed var(--accent); color: var(--accent); }
  .drop strong { font-size: 1.2rem; color: var(--text); }
  .drop span { color: var(--text-2); font-size: 0.9rem; }
  @keyframes drop-in { from { opacity: 0; } }
</style>
