<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import Brain from "phosphor-svelte/lib/Brain";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import FileZip from "phosphor-svelte/lib/FileZip";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import Images from "phosphor-svelte/lib/Images";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import ShareNetwork from "phosphor-svelte/lib/ShareNetwork";
  import ShieldCheck from "phosphor-svelte/lib/ShieldCheck";
  import { graphql, PhotoAnalysisStore, PhotoConversionLiveStore, PhotoConversionStore, PhotoLockedFolderStore, PhotoSharingStore } from "$houdini";
  import { bytes } from "$lib/format.js";
  import { failure, fetchQuery, request } from "$lib/graphql.js";
  import { followSubscription } from "$lib/live.js";
  import { remember, remembered } from "$lib/photos/privacy.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import DownloadStep from "$components/photos/DownloadStep.svelte";
  import EncryptionChoice from "$components/photos/EncryptionChoice.svelte";
  import VideoEncodingChoice from "$components/photos/VideoEncodingChoice.svelte";
  import PassphraseDialog from "$components/photos/PassphraseDialog.svelte";
  import TakeoutImport from "$components/photos/TakeoutImport.svelte";
  import { downloadPhotos } from "$components/photos/download.js";
  import Segmented from "$components/ui/Segmented.svelte";

  /**
   * Account → Photos: everything about the viewer's library in one place,
   * reached from the account menu, Photos' sidebar group and hub, and the
   * palette. Without a library of their own it keeps to what still applies:
   * starting one, what downloads leave out, and sharing.
   */

  const settings = graphql(`
    query PhotoSettings @cache(policy: NetworkOnly) {
      photoLibrary { ...PhotoLibraryFields }
      photoPolicy { userId canCreateLibrary allowOriginal allowPregeneratedPreviews requireEncryption }
    }
  `);
  const update = graphql(`
    mutation SavePhotoLibrary($name: String!, $input: PhotoLibrarySettingsInput!) {
      renamePhotoLibrary(name: $name) { libraryId }
      updatePhotoLibrary(input: $input) { ...PhotoLibraryFields }
    }
  `);

  $effect(() => { void fetchQuery(settings); });
  let library = $derived($settings.data?.photoLibrary ?? null);
  let policy = $derived($settings.data?.photoPolicy ?? null);
  let loadError = $derived(!$settings.data ? failure($settings) : "");

  // ---- The library: its name, storage and encryption, saved together ----
  let form = $state(null);
  let saving = $state(false);
  $effect(() => {
    if (!library) return;
    form = {
      name: library.library?.name ?? "Photos",
      fidelity: library.defaultFidelity,
      grace: library.originalGraceDays != null ? String(library.originalGraceDays) : "",
      pregenerate: library.pregeneratePreviews,
      encrypted: library.encrypted,
      format: library.saverFormat,
      size: library.saverMaxSize,
      video: library.videoEncoding,
      effort: library.videoEffort,
    };
  });

  // A change of encryption converts every file on the server, a photo at a
  // time; while this tab is open its progress is asked after.
  let conversion = $state(null);
  let encryptedNow = $state(true);
  $effect(() => {
    if (!library) return;
    conversion = library.conversion;
    encryptedNow = library.encrypted;
  });
  $effect(() => {
    if (!conversion) return;
    const live = new PhotoConversionLiveStore();
    return followSubscription(
      live,
      (data) => {
        const next = data?.photoConversion;
        if (!next) return;
        conversion = next.conversion;
        encryptedNow = next.encrypted;
      },
      async () => {
        const result = await request(new PhotoConversionStore(), {}).catch(() => null);
        const now = result?.photoLibrary;
        if (!now) return;
        conversion = now.conversion;
        encryptedNow = now.encrypted;
      },
      2000,
    );
  });

  const FIDELITY = [
    { value: "OPTIMIZED", label: "Storage saver" },
    { value: "ORIGINAL", label: "Original" },
  ];

  const FORMATS = [
    { value: "AVIF", label: "AVIF" },
    { value: "JPEG", label: "JPEG" },
  ];
  const SIZES = [
    { value: "MP_16", label: "16 MP" },
    { value: "MP_24", label: "24 MP" },
    { value: "MP_50", label: "50 MP" },
    { value: "MP_100", label: "100 MP" },
    { value: "FULL", label: "Full" },
  ];

  // An AVIF copy has at most 88 MP, which the server's encoder takes.
  function sizeNote({ format, size }) {
    const most = size === "FULL" ? Infinity : Number(size.slice(3));
    if (format === "AVIF" && most > 88) return "Larger photos are scaled down to 88 megapixels, the most an AVIF copy has.";
    return most === Infinity ? "Copies keep every pixel." : `Larger photos are scaled down to ${most} megapixels.`;
  }

  async function save(event) {
    event.preventDefault();
    saving = true;
    const result = await attempt(
      () => update.mutate({
        name: form.name.trim() || "Photos",
        input: {
          defaultFidelity: form.fidelity,
          originalGraceDays: form.grace === "" ? null : Number(form.grace),
          pregeneratePreviews: form.pregenerate,
          encrypted: form.encrypted || !!policy?.requireEncryption,
          saverFormat: form.format,
          saverMaxSize: form.size,
          // Sent only when changed, so a library that never chose keeps
          // following what the server recommends.
          videoEncoding: form.video !== library.videoEncoding ? form.video : null,
          videoEffort: form.effort !== library.videoEffort ? form.effort : null,
        },
      }),
      "Photos settings saved",
    );
    saving = false;
    if (result) await fetchQuery(settings);
  }

  let used = $derived(library ? library.usage.storedBytes + library.usage.reservedBytes : 0);

  // ---- What downloads leave out, remembered on this device ----
  let download = $state(remembered("download"));
  let exportChoice = $state(remembered("export"));
  const keep = (kind, choice) => remember(kind, { location: choice.location || choice.details, details: choice.details });

  // ---- Locked Folder, sharing and smart features ----
  let locked = $state(null);
  let passphraseOpen = $state(false);
  let sharing = $state(null);
  let analysis = $state(null);
  $effect(() => {
    if (!library) return;
    request(new PhotoLockedFolderStore()).then((data) => (locked = data.photoLockedFolder)).catch(() => {});
    request(new PhotoAnalysisStore()).then((data) => (analysis = data.photoAnalysis)).catch(() => {});
  });
  $effect(() => {
    request(new PhotoSharingStore(), {}, { policy: "CacheOrNetwork" }).then((data) => (sharing = data.photoPartners)).catch(() => {});
  });
  let outgoing = $derived(sharing?.outgoing ?? null);
  let incoming = $derived(sharing?.incoming ?? []);

  const SMART = { SEMANTIC: "Searching by what’s in a photo", FACES: "Finding faces", PETS: "Finding pets", TEXT: "Reading text", LABELS: "Labelling photos", PLACES: "Naming places", DUPLICATES: "Finding duplicates" };
  function smartState(row) {
    if (!row.available) return row.downloading ? "Getting ready" : "Not set up on this server";
    if (row.pending) return `Reading: ${(row.analysed + row.failed).toLocaleString()} of ${(row.analysed + row.failed + row.pending).toLocaleString()}`;
    return row.failed ? `On · ${row.failed.toLocaleString()} couldn’t be read` : "On";
  }

  let takeoutOpen = $state(false);
  const exportAll = () => void attempt(() => downloadPhotos({ library: true }));
</script>

{#if loadError}
  <State kind="error" title="Photos settings didn’t load" message={loadError} action={() => fetchQuery(settings)} />
{:else if !$settings.data}
  <div class="grid" aria-busy="true">{#each Array(3) as _}<div class="panel"><div class="skeleton block"></div></div>{/each}</div>
{:else}
  <div class="grid stagger">
    {#if library && form}
      <form class="panel" style:--i={0} onsubmit={save}>
        <header class="panel-head">
          <span class="panel-icon"><Images size={19} /></span>
          <div><h2>Your library</h2><p>These apply across your whole library</p></div>
        </header>
        <div class="library">
          <label class="field">Name<input bind:value={form.name} maxlength="100" required /></label>
          <div class="usage">
            <span><strong>{used ? bytes(used) : "0 B"}</strong>{library.quotaBytes != null ? ` of ${bytes(library.quotaBytes)} used` : " used"}</span>
            {#if library.quotaBytes}<span class="meter"><span style:width="{Math.min(100, (used / library.quotaBytes) * 100)}%"></span></span>{/if}
            {#if library.usage.optimizedBytes}<small>{bytes(library.usage.originalBytes)} of originals, {bytes(library.usage.optimizedBytes)} kept with the storage saver</small>{/if}
          </div>
        </div>
        <fieldset>
          <legend>Storage</legend>
          <div class="field">
            New photos are kept as
            <Segmented bind:value={form.fidelity} items={policy?.allowOriginal ? FIDELITY : FIDELITY.slice(0, 1)} label="New photos are kept as" />
            <small>{form.fidelity === "ORIGINAL" ? "Exactly as uploaded, at full size." : "As a copy that looks the same, often smaller and shown everywhere; the original goes after the grace period."}{#if !policy?.allowOriginal} Your administrator keeps originals off.{/if}</small>
          </div>
          {#if form.fidelity === "OPTIMIZED"}
            <div class="field">
              Copies are made as
              <Segmented bind:value={form.format} items={FORMATS} label="Copies are made as" />
              <small>{form.format === "AVIF" ? "Smaller at the same quality, and shown by every current browser and phone." : "Opens anywhere, for about a sixth more space."}</small>
            </div>
            <div class="field">
              Largest copy
              <Segmented bind:value={form.size} items={SIZES} label="Largest copy" size="sm" />
              <small>{sizeNote(form)}</small>
            </div>
            <div class="field">
              Videos are made as
              <VideoEncodingChoice choices={library.videoChoices} bind:value={form.video} bind:effort={form.effort} />
            </div>
            <p class="note saver">These apply to copies made from now on; ones already made stay as they are. RAW files always keep their originals. HEIC, JPEG XL and TIFF photos are converted so every device can show them; other photos keep their originals when a copy would save little.</p>
            <label class="field">Keep originals for<span class="suffix"><input type="number" min="0" max={library.maxOriginalGraceDays} step="1" inputmode="numeric" bind:value={form.grace} placeholder={String(library.maxOriginalGraceDays)} /><span>days</span></span><small>Time to change your mind and keep one at full size, up to {library.maxOriginalGraceDays} days.</small></label>
          {/if}
          <label class="toggle">
            <input type="checkbox" class="switch" bind:checked={form.pregenerate} disabled={!policy?.allowPregeneratedPreviews} />
            <span><strong>Make previews ahead of time</strong><small>{policy?.allowPregeneratedPreviews ? "Opening a photo is instant, for a little more disk." : "Your administrator has previews made when first opened."}</small></span>
          </label>
        </fieldset>
        <fieldset>
          <legend>On the server’s disk</legend>
          <EncryptionChoice bind:checked={form.encrypted} required={policy?.requireEncryption} />
          {#if conversion}
            <div class="converting" role="status">
              <span><span class="spinner sm"></span>{encryptedNow ? "Encrypting" : "Decrypting"} your photos: {(conversion.total - conversion.remaining).toLocaleString()} of {conversion.total.toLocaleString()} files</span>
              <span class="meter"><span style:width="{conversion.total ? ((conversion.total - conversion.remaining) / conversion.total) * 100 : 0}%"></span></span>
              <small>Every photo stays viewable meanwhile, and new ones arrive {encryptedNow ? "encrypted" : "unencrypted"}.</small>
            </div>
          {:else if library.encrypted !== form.encrypted}
            <small class="note">Saving {form.encrypted ? "encrypts" : "decrypts"} every photo already here, in the background.</small>
          {/if}
        </fieldset>
        <div class="form-actions"><button class="btn primary" disabled={saving}>{#if saving}<span class="spinner sm"></span>{/if}Save</button></div>
      </form>
    {:else if app.photos.canCreate || policy?.canCreateLibrary}
      <section class="panel" style:--i={0}>
        <header class="panel-head">
          <span class="panel-icon"><Images size={19} /></span>
          <div><h2>Your library</h2><p>You can keep your photos on this server</p></div>
        </header>
        <p class="note">Back up your phone and upload from the web into a library only you can see. Its settings show here once it’s made.</p>
        <div class="form-actions"><a class="btn primary sm" href="/photos">Start my library<ArrowRight size={15} /></a></div>
      </section>
    {/if}

    <div class="quick" style:--i={1}>
      <section class="panel">
        <header class="panel-head">
          <span class="panel-icon"><ShieldCheck size={19} /></span>
          <div><h2>Privacy</h2><p>What leaves with your photos, on this device</p></div>
        </header>
        <div class="toggles">
          <label class="toggle">
            <input type="checkbox" class="switch" bind:checked={download.location} disabled={download.details} onchange={() => keep("download", download)} />
            <span><strong>Remove location when downloading</strong><small>Where a photo was taken is left out of what you save or share as a file.</small></span>
          </label>
          <label class="toggle">
            <input type="checkbox" class="switch" bind:checked={download.details} onchange={() => keep("download", download)} />
            <span><strong>Remove all other details too</strong><small>Camera, dates and descriptions go as well.</small></span>
          </label>
          {#if library}
            <label class="toggle">
              <input type="checkbox" class="switch" checked={!exportChoice.location} onchange={(event) => { exportChoice = { location: !event.currentTarget.checked, details: false }; keep("export", exportChoice); }} />
              <span><strong>Keep location in a library export</strong><small>An export is a backup, so it keeps everything unless you say.</small></span>
            </label>
          {/if}
        </div>
        <p class="aside">Each download still asks, starting from these. Albums and partner sharing leave location out unless you turn it on for each.</p>
      </section>

      <section class="panel">
        <header class="panel-head">
          <span class="panel-icon"><ShareNetwork size={19} /></span>
          <div><h2>Sharing</h2><p>Your partner, and who shares with you</p></div>
        </header>
        <ul class="facts">
          {#if library}<li>{outgoing ? `${outgoing.partner?.name ?? "Someone"} sees ${outgoing.peopleOnly ? "photos of some people" : "your photos"}${outgoing.shareLocation ? ", with location" : ""}` : "You don’t share your library with anyone."}</li>{/if}
          {#each incoming as share (share.ownerId)}<li>{share.owner?.name ?? "Someone"} shares their photos with you{share.inTimeline ? ", in your timeline" : ""}</li>{/each}
          {#if !library && !incoming.length}<li>Nobody shares a library with you.</li>{/if}
        </ul>
        <div class="form-actions"><a class="btn sm" href="/photos/sharing">Manage sharing<ArrowRight size={15} /></a></div>
      </section>
    </div>

    {#if library}
      <div class="quick" style:--i={2}>
        <section class="panel">
          <header class="panel-head">
            <span class="panel-icon"><LockSimple size={19} /></span>
            <div><h2>Locked Folder</h2><p>{locked?.setUp ? "Set up, behind your passphrase" : "Not set up"}</p></div>
          </header>
          <p class="note">Photos you move there leave your timeline, search and everything else, sealed under a passphrase only you know.</p>
          <div class="form-actions">
            {#if locked?.setUp}<button class="btn ghost sm" type="button" onclick={() => (passphraseOpen = true)}>Change passphrase</button>{/if}
            <a class="btn sm" href="/photos/locked">{locked?.setUp ? "Open" : "Set up"}<ArrowRight size={15} /></a>
          </div>
        </section>

        <section class="panel">
          <header class="panel-head">
            <span class="panel-icon"><HardDrives size={19} /></span>
            <div><h2>Backup and import</h2><p>Take everything with you, or bring it in</p></div>
          </header>
          <div class="rows">
            <div class="line">
              <span><strong>Export your library</strong><small>Every photo and video as one zip, with albums, edits and favorites, laid out like Google Takeout.</small></span>
              <button class="btn sm" type="button" onclick={exportAll}><DownloadSimple size={15} />Export</button>
            </div>
            <div class="line">
              <span><strong>Import from Google Takeout</strong><small>Your Google Photos library, with its dates, places, favorites and albums.</small></span>
              <button class="btn sm" type="button" onclick={() => (takeoutOpen = true)}><FileZip size={15} />Import</button>
            </div>
          </div>
        </section>
      </div>

      {#if analysis?.length}
        <section class="panel" style:--i={3}>
          <header class="panel-head">
            <span class="panel-icon"><Brain size={19} /></span>
            <div><h2>Smart features</h2><p>Done on this server, by models your administrator installs</p></div>
          </header>
          <ul class="smart">
            {#each analysis as row (row.kind)}
              <li class:off={!row.available}><span>{SMART[row.kind] ?? row.kind}</span><small>{smartState(row)}</small></li>
            {/each}
          </ul>
        </section>
      {/if}
    {/if}
  </div>

  <PassphraseDialog bind:open={passphraseOpen} />
  {#if library}<TakeoutImport bind:open={takeoutOpen} />{/if}
  <DownloadStep />
{/if}

<style>
  .grid { display: grid; gap: 18px; }
  .quick { display: flex; flex-wrap: wrap; gap: 18px; }
  .quick > .panel { flex: 1 1 320px; display: flex; flex-direction: column; }
  .quick .form-actions { margin-top: auto; padding-top: 14px; }
  .skeleton.block { height: 120px; border-radius: var(--r); }
  form.panel { display: grid; gap: 22px; }
  form.panel .panel-head { margin-bottom: 0; }
  .library { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 280px), 1fr)); gap: 18px 28px; align-items: end; }
  fieldset { display: grid; gap: 16px; margin: 0; padding: 0; border: 0; min-width: 0; max-width: 640px; }
  legend { padding: 0; margin-bottom: 10px; font-size: 0.72rem; font-weight: 600; letter-spacing: 0.14em; text-transform: uppercase; color: var(--text-3); }
  .usage { display: grid; gap: 8px; color: var(--text-2); font-size: 0.9rem; padding-bottom: 4px; }
  .usage strong { color: var(--text); }
  .usage small, .converting small, .note, .aside { color: var(--text-3); font-size: 0.82rem; }
  .note { color: var(--text-2); font-size: 0.9rem; }
  .note.saver { margin: 0; color: var(--text-3); font-size: 0.82rem; }
  .aside { margin-top: 12px; }
  .meter { display: block; height: 6px; border-radius: 6px; background: var(--surface-2); overflow: hidden; }
  .meter span { display: block; height: 100%; background: var(--accent); transition: width var(--t) var(--ease-out); }
  .converting { display: grid; gap: 8px; color: var(--text-2); font-size: 0.86rem; }
  .converting > span:first-child { display: inline-flex; align-items: center; gap: 8px; color: var(--text); }
  .toggles { display: grid; gap: 14px; }
  .toggle { display: flex; align-items: flex-start; gap: 12px; cursor: pointer; }
  .toggle span { display: grid; gap: 2px; }
  .toggle strong { font-size: 0.9rem; font-weight: 600; }
  .toggle small { color: var(--text-3); font-size: 0.8rem; }
  .suffix { position: relative; display: block; }
  .suffix span { position: absolute; right: 13px; top: 50%; translate: 0 -50%; color: var(--text-3); font-size: 0.84rem; pointer-events: none; }
  .suffix input { padding-right: 52px !important; }
  .form-actions { display: flex; justify-content: flex-end; gap: 8px; flex-wrap: wrap; }
  .facts { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; color: var(--text-2); font-size: 0.9rem; }
  .rows { display: grid; gap: 16px; }
  .line { display: flex; align-items: center; gap: 14px; }
  .line > span { display: grid; gap: 2px; flex: 1; }
  .line strong { font-size: 0.9rem; font-weight: 600; }
  .line small { color: var(--text-3); font-size: 0.8rem; }
  .smart { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 260px), 1fr)); gap: 10px 24px; margin: 0; padding: 0; list-style: none; }
  .smart li { display: grid; gap: 2px; padding: 10px 12px; border-radius: var(--r); background: var(--surface-2); }
  .smart span { font-size: 0.9rem; font-weight: 600; }
  .smart small { color: var(--text-3); font-size: 0.8rem; }
  .smart li.off span { color: var(--text-3); }
</style>
