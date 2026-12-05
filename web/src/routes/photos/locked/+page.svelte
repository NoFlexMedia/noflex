<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import DotsThreeVertical from "phosphor-svelte/lib/DotsThreeVertical";
  import FileZip from "phosphor-svelte/lib/FileZip";
  import Key from "phosphor-svelte/lib/Key";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import Trash from "phosphor-svelte/lib/Trash";
  import UploadSimple from "phosphor-svelte/lib/UploadSimple";
  import { onDestroy } from "svelte";
  import { pushState, replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import {
    ChangeLockedFolderPassphraseStore,
    LockLockedFolderStore,
    LockedPhotosStore,
    MovePhotosOutOfLockedFolderStore,
    PhotoLockedFolderStore,
    ResetLockedFolderStore,
    SetUpLockedFolderStore,
    UnlockLockedFolderStore,
  } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { justify } from "$lib/photos/layout.js";
  import { ACCEPT, uploads } from "$lib/photos/upload.svelte.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Tile from "$components/photos/Tile.svelte";
  import UploadTray from "$components/photos/UploadTray.svelte";
  import Viewer from "$components/photos/Viewer.svelte";
  import { downloadPhotos } from "$components/photos/download.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";

  const RESET_PHRASE = "delete my locked photos";
  const MIN_CHARS = 6;

  let folder = $state(null);
  // Accounts that only sign in through a provider have no password to give.
  let passwordRequired = $state(true);
  let error = $state("");
  let assets = $state(null);
  let now = $state(Date.now());

  let until = $derived(folder?.unlockedUntil ? new Date(folder.unlockedUntil).getTime() : 0);
  let unlocked = $derived(until > now);

  async function load() {
    error = "";
    try {
      const data = await request(new PhotoLockedFolderStore());
      folder = data.photoLockedFolder;
      passwordRequired = data.accountDeletion.passwordRequired;
      if (folder.unlockedUntil) await loadAssets();
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    }
  }
  async function loadAssets() {
    try {
      assets = (await request(new LockedPhotosStore())).lockedPhotos;
    } catch {
      // Locked meanwhile: the clock says so on its next tick.
      folder = { ...folder, unlockedUntil: null };
    }
  }
  void load();

  // The folder locks itself when its time is up; what was shown goes with it.
  const ticker = setInterval(() => (now = Date.now()), 1000);
  $effect(() => {
    if (folder && !unlocked && assets) {
      assets = null;
      if (viewing) history.back();
    }
  });
  // Leaving locks it, so it's never left open behind another page.
  onDestroy(() => {
    clearInterval(ticker);
    if (until > Date.now()) void request(new LockLockedFolderStore()).catch(() => {});
  });

  let remaining = $derived.by(() => {
    const seconds = Math.max(0, Math.round((until - now) / 1000));
    return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
  });

  // ---- Setting up and unlocking ----
  let passphrase = $state("");
  let confirm = $state("");
  let busy = $state(false);
  let formError = $state("");

  async function setUp(event) {
    event.preventDefault();
    if (passphrase.length < MIN_CHARS) { formError = `Use at least ${MIN_CHARS} characters.`; return; }
    if (passphrase !== confirm) { formError = "The two don’t match."; return; }
    busy = true;
    formError = "";
    try {
      folder = (await request(new SetUpLockedFolderStore(), { passphrase })).setUpLockedFolder;
      assets = [];
    } catch (cause) {
      formError = cause instanceof Error ? cause.message : String(cause);
    } finally {
      busy = false;
      passphrase = confirm = "";
    }
  }

  async function unlock(event) {
    event.preventDefault();
    busy = true;
    formError = "";
    try {
      folder = (await request(new UnlockLockedFolderStore(), { passphrase })).unlockLockedFolder;
      now = Date.now();
      await loadAssets();
    } catch (cause) {
      formError = cause instanceof Error ? cause.message : String(cause);
    } finally {
      busy = false;
      passphrase = "";
    }
  }

  async function lockNow() {
    const data = await attempt(() => request(new LockLockedFolderStore()));
    if (data) folder = data.lockLockedFolder;
  }

  // ---- Changing the passphrase, and starting over ----
  let changeOpen = $state(false);
  let change = $state({ current: "", next: "", again: "" });
  let changeError = $state("");
  async function savePassphrase(event) {
    event.preventDefault();
    if (change.next.length < MIN_CHARS) { changeError = `Use at least ${MIN_CHARS} characters.`; return; }
    if (change.next !== change.again) { changeError = "The new ones don’t match."; return; }
    changeError = "";
    try {
      await request(new ChangeLockedFolderPassphraseStore(), { current: change.current, new: change.next });
      changeOpen = false;
      toast("Passphrase changed", "success");
    } catch (cause) {
      changeError = cause instanceof Error ? cause.message : String(cause);
    }
  }
  $effect(() => { if (changeOpen) { change = { current: "", next: "", again: "" }; changeError = ""; } });

  let resetOpen = $state(false);
  let typed = $state("");
  let password = $state("");
  $effect(() => { if (resetOpen) { typed = ""; password = ""; } });
  async function reset(event) {
    event.preventDefault();
    const data = await attempt(() => request(new ResetLockedFolderStore(), { confirmation: typed, password }), "Locked Folder deleted");
    if (!data) return;
    resetOpen = false;
    folder = data.resetLockedFolder;
    assets = null;
  }

  // ---- Adding, viewing and moving out ----
  let picker = $state();
  let refreshTimer;
  const stopListening = uploads.listen((event) => {
    if (event.kind !== "landed" || !event.locked) return;
    clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => { if (unlocked) void loadAssets(); }, 700);
  });
  function add(event) {
    const files = [...(event.currentTarget.files ?? [])];
    event.currentTarget.value = "";
    const ignored = uploads.add(files, { locked: true });
    if (ignored === files.length && files.length) toast("None of those are photos or videos NoFlex reads.", "error");
  }
  onDestroy(() => { clearTimeout(refreshTimer); stopListening(); });

  let viewing = $derived(page.state.photo ?? null);
  const openPhoto = (asset) => pushState("", { photo: asset.workId });
  const stepTo = (id) => replaceState("", { photo: id });
  const closePhoto = () => history.back();

  async function moveOut(id) {
    const index = assets.findIndex((asset) => asset.workId === id);
    const moved = await attempt(() => request(new MovePhotosOutOfLockedFolderStore(), { workIds: [id] }), "Moved back to your photos");
    if (!moved) return;
    const next = assets[index + 1] ?? assets[index - 1];
    assets = assets.filter((asset) => asset.workId !== id);
    if (next) stepTo(next.workId);
    else closePhoto();
  }

  let width = $state(0);
  let target = $derived(width >= 1100 ? 220 : width >= 640 ? 170 : 112);
  let layout = $derived(assets && width ? justify(assets, (asset) => asset.aspectRatio, width, target, 4) : null);
</script>

<svelte:head><title>Locked Folder · Photos · NoFlex</title></svelte:head>

<input class="picker" type="file" multiple accept={ACCEPT} bind:this={picker} onchange={add} tabindex="-1" aria-hidden="true" />

<div class="page">
  <a class="back" href="/photos"><ArrowLeft size={16} />Photos</a>
  {#if error}
    <State kind="error" title="The Locked Folder couldn’t load" message={error} action={load} />
  {:else if !folder}
    <div class="stack" aria-busy="true"><div class="skeleton head"></div></div>
  {:else if !folder.setUp}
    <section class="intro fade-up">
      <span class="glyph"><LockSimple size={28} /></span>
      <h1>Locked Folder</h1>
      <p>Photos you move here are sealed under a passphrase only you know. They leave your timeline, search and everywhere else, and show only here, while you’ve unlocked it.</p>
      <p class="warn"><strong>Nobody can recover the passphrase</strong>, administrators included. Forget it and the only way back in is to delete everything in the folder.</p>
      <form class="form" onsubmit={setUp}>
        <label class="field">Passphrase<input type="password" autocomplete="new-password" bind:value={passphrase} minlength={MIN_CHARS} required /></label>
        <label class="field">Again<input type="password" autocomplete="new-password" bind:value={confirm} required /></label>
        {#if formError}<p class="error" role="alert">{formError}</p>{/if}
        <button class="btn primary" disabled={busy}>{#if busy}<span class="spinner sm"></span>{/if}Set up Locked Folder</button>
      </form>
      <small>It protects these photos from someone with the server’s disks and from its administrators browsing them. It can’t protect them from whoever runs the server changing it to watch while you’ve unlocked it.</small>
    </section>
  {:else if !unlocked}
    <section class="intro fade-up">
      <span class="glyph"><LockSimple size={28} /></span>
      <h1>Locked Folder</h1>
      <p>Enter your passphrase to see what’s in it. It stays unlocked on this device for ten minutes, or until you leave.</p>
      <form class="form" onsubmit={unlock}>
        <!-- svelte-ignore a11y_autofocus -->
        <label class="field">Passphrase<input type="password" autocomplete="current-password" bind:value={passphrase} required autofocus /></label>
        {#if formError}<p class="error" role="alert">{formError}</p>{/if}
        <button class="btn primary" disabled={busy || !passphrase}>{#if busy}<span class="spinner sm"></span>{/if}Unlock</button>
      </form>
      <button class="link" type="button" onclick={() => (resetOpen = true)}>Forgot your passphrase?</button>
    </section>
  {:else}
    <header class="page-head">
      <div>
        <h1>Locked Folder</h1>
        <p>{assets?.length ?? 0} {assets?.length === 1 ? "item" : "items"} · locks in <span class="clock">{remaining}</span></p>
      </div>
      <div class="actions">
        <button class="btn" type="button" onclick={() => picker.click()}><UploadSimple size={18} />Add</button>
        <button class="btn primary" type="button" onclick={lockNow}><LockSimple size={18} />Lock now</button>
        <Menu width={240}>
          {#snippet trigger(props)}<button {...props} class="icon-btn" type="button" aria-label="More"><DotsThreeVertical /></button>{/snippet}
          <MenuItem icon={FileZip} disabled={!assets?.length} onSelect={() => attempt(() => downloadPhotos({ workIds: assets.map((a) => a.workId) }))}>Download all as zip</MenuItem>
          <MenuItem icon={Key} onSelect={() => (changeOpen = true)}>Change passphrase…</MenuItem>
          <MenuItem icon={Trash} danger onSelect={() => (resetOpen = true)}>Delete Locked Folder…</MenuItem>
        </Menu>
      </div>
    </header>
    {#if assets && !assets.length}
      <State icon={LockSimple} title="Nothing locked away yet" message="Add photos here, or open one in your timeline and choose Move to Locked Folder.">
        <button class="btn sm" type="button" onclick={() => picker.click()}><UploadSimple size={16} />Add</button>
      </State>
    {:else}
      <div class="grid" bind:clientWidth={width} style:height="{layout?.height ?? 0}px">
        {#if layout}
          {#each layout.rows as row, index (index)}
            {#each row.tiles as tile (tile.item.workId)}
              <div class="cell" style:top="{row.y}px" style:left="{tile.x}px" style:width="{tile.width}px" style:height="{row.height}px">
                <Tile asset={tile.item} label="Locked photo" onopen={openPhoto} />
              </div>
            {/each}
          {/each}
        {/if}
      </div>
    {/if}
  {/if}
</div>

{#if viewing && assets}
  <Viewer {assets} id={viewing} locked onclose={closePhoto} onstep={stepTo} onmove={moveOut} />
{/if}

<UploadTray />

<Dialog bind:open={changeOpen} title="Change passphrase" description="What’s in the folder stays as it is." width={420}>
  <form id="change-passphrase" class="form" onsubmit={savePassphrase}>
    <label class="field">Current passphrase<input type="password" autocomplete="current-password" bind:value={change.current} required /></label>
    <label class="field">New passphrase<input type="password" autocomplete="new-password" bind:value={change.next} minlength={MIN_CHARS} required /></label>
    <label class="field">New passphrase again<input type="password" autocomplete="new-password" bind:value={change.again} required /></label>
    {#if changeError}<p class="error" role="alert">{changeError}</p>{/if}
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (changeOpen = false)}>Cancel</button>
    <button class="btn primary" form="change-passphrase">Change</button>
  {/snippet}
</Dialog>

<Dialog bind:open={resetOpen} title="Delete Locked Folder" description="Everything in it is deleted for good, and you set it up again with a new passphrase." width={440}>
  <form id="reset-folder" class="form" onsubmit={reset}>
    <label class="field">Type <strong class="phrase">{RESET_PHRASE}</strong> to confirm<input bind:value={typed} autocomplete="off" spellcheck="false" required /></label>
    {#if passwordRequired}
      <label class="field">Your account password<input type="password" autocomplete="current-password" bind:value={password} required /></label>
    {/if}
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (resetOpen = false)}>Cancel</button>
    <button class="btn danger" form="reset-folder" disabled={typed.trim() !== RESET_PHRASE || (passwordRequired && !password)}>Delete everything in it</button>
  {/snippet}
</Dialog>

<style>
  .picker { display: none; }
  .back { display: inline-flex; align-items: center; gap: 6px; color: var(--text-3); font-size: 0.86rem; font-weight: 600; margin-bottom: 14px; }
  .back:hover { color: var(--text); }
  .skeleton.head { height: 64px; width: 280px; border-radius: 12px; }
  .intro { display: grid; justify-items: start; gap: 14px; max-width: 520px; margin: clamp(16px, 6vh, 72px) auto 0; }
  .intro .glyph { display: grid; place-items: center; width: 60px; height: 60px; border-radius: 18px; background: var(--accent-soft); color: var(--accent); }
  .intro h1 { font-size: clamp(1.8rem, 3vw, 2.4rem); }
  .intro p { color: var(--text-2); line-height: 1.55; }
  .intro .warn { padding: 12px 14px; border-radius: var(--r); background: var(--danger-soft); color: var(--text); font-size: 0.92rem; }
  .intro small { color: var(--text-3); line-height: 1.5; }
  .form { display: grid; gap: 14px; width: 100%; }
  .form .btn { justify-self: start; }
  .error { color: var(--danger); font-size: 0.88rem; }
  .link { color: var(--accent); font-weight: 600; font-size: 0.9rem; }
  .clock { font-variant-numeric: tabular-nums; }
  .phrase { color: var(--text); font-weight: 650; }
  .grid { position: relative; }
  .cell { position: absolute; }
</style>
