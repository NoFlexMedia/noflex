<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowSquareOut from "phosphor-svelte/lib/ArrowSquareOut";
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import Copy from "phosphor-svelte/lib/Copy";
  import FastForward from "phosphor-svelte/lib/FastForward";
  import FileVideo from "phosphor-svelte/lib/FileVideo";
  import FolderSimple from "phosphor-svelte/lib/FolderSimple";
  import ImageIcon from "phosphor-svelte/lib/ImageIcon";
  import Lock from "phosphor-svelte/lib/Lock";
  import LockOpen from "phosphor-svelte/lib/LockOpen";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import MicrophoneStage from "phosphor-svelte/lib/MicrophoneStage";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Plus from "phosphor-svelte/lib/Plus";
  import Trash from "phosphor-svelte/lib/Trash";
  import VinylRecord from "phosphor-svelte/lib/VinylRecord";
  import X from "phosphor-svelte/lib/X";
  import { goto } from "$app/navigation";
  import { cache, graphql } from "$houdini";
  import { timecode, titleCase } from "$format";
  import { webUrl } from "$lib/api.js";
  import { parseTimecode } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { credits as providerCredits, ensureCredits } from "$lib/requests.svelte.js";
  import { ask, attempt, toast } from "$lib/ui.svelte.js";
  import { ago } from "$components/account/relative.js";
  import ProviderLogo from "$components/ProviderLogo.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Select from "$components/ui/Select.svelte";
  import Tip from "$components/ui/Tip.svelte";
  import ArtworkPicker, { PICKABLE } from "./ArtworkPicker.svelte";
  import ChapterEditor from "$components/books/ChapterEditor.svelte";

  /** Edits land in the cache by themselves; `onremoved` follows an edition or file removal. */
  let { open = $bindable(false), work, edition = null, media = null, onremoved } = $props();

  const metadataSearch = graphql(`
    query MetadataSearch($query: String!, $kind: WorkKind!, $year: Int) @cache(policy: NetworkOnly) {
      searchMetadata(query: $query, kind: $kind, year: $year) { externalId { namespace value label } title year confidence provider }
      providerAttributions { provider name logoUrl }
    }
  `);
  const workFolder = graphql(`
    query WorkFolder($id: ID!) @cache(policy: NetworkOnly) { workFolder(id: $id) }
  `);
  const identifyWork = graphql(`
    mutation IdentifyWork($id: ID!, $provider: String!, $externalId: ExternalIdInput!) {
      identifyWork(workId: $id, provider: $provider, externalId: $externalId) { ...WorkPage }
    }
  `);
  const refreshMetadata = graphql(`
    mutation RefreshMetadata($id: ID!, $force: Boolean!) {
      refreshMetadata(workId: $id, force: $force) { ...WorkPage }
    }
  `);
  const updateWork = graphql(`
    mutation UpdateWorkFields($id: ID!, $fields: WorkFieldsInput!) {
      updateWorkFields(workId: $id, fields: $fields) { ...WorkFull }
    }
  `);
  const lockField = graphql(`
    mutation LockWorkField($id: ID!, $field: WorkField!, $locked: Boolean!) {
      setWorkFieldLock(workId: $id, field: $field, locked: $locked) { ...WorkFull }
    }
  `);
  const deleteWork = graphql(`
    mutation DeleteWork($id: ID!, $files: Boolean!) { deleteWork(id: $id, deleteFile: $files) }
  `);
  const deleteEdition = graphql(`
    mutation DeleteEdition($id: ID!, $files: Boolean!) { deleteEdition(id: $id, deleteFile: $files) }
  `);
  const setSegments = graphql(`
    mutation SetEditionSegments($id: ID!, $segments: [SegmentInput!]!, $without: [SegmentKind!]!) {
      setEditionSegments(editionId: $id, segments: $segments, without: $without) { ...EditionFull }
    }
  `);
  const fetchSegments = graphql(`
    mutation FetchEditionSegments($id: ID!) { fetchEditionSegments(editionId: $id) { ...EditionFull } }
  `);
  const detectSegments = graphql(`
    mutation DetectEditionSegments($id: ID!) { detectEditionSegments(editionId: $id) { ...EditionFull } }
  `);
  const deleteMedia = graphql(`
    mutation DeleteMediaFile($id: ID!, $files: Boolean!) { deleteMediaFile(id: $id, deleteFile: $files) }
  `);
  const musicDetails = graphql(`
    query MusicEditDetails($id: ID!) @cache(policy: NetworkOnly) {
      work(id: $id) {
        id
        musicAlbum { albumType label catalogNumber artistCredit }
        musicTrack { artistCredit artists { role artist { id title } } }
      }
    }
  `);
  const updateMusicAlbum = graphql(`
    mutation UpdateMusicAlbum($id: ID!, $fields: MusicAlbumFieldsInput!) {
      updateMusicAlbum(workId: $id, fields: $fields) { ...WorkFull parentId musicAlbum { albumType label catalogNumber artistCredit } }
    }
  `);
  const setTrackArtists = graphql(`
    mutation SetTrackArtists($id: ID!, $artists: [TrackArtistInput!]!) {
      setTrackArtists(workId: $id, artists: $artists) { ...WorkFull musicTrack { artistCredit artists { role artist { id title } } } }
    }
  `);

  const FIELDS = [["title", "Title"], ["sortTitle", "Sort title"], ["originalTitle", "Original title"], ["year", "Year"], ["releaseDate", "Release date"], ["communityRating", "Rating"], ["tagline", "Tagline"]];
  // The lock for each field, which sits beside it; the rest have no field here.
  const lockOf = (key) => key.replace(/[A-Z]/g, (c) => `_${c}`).toUpperCase();
  const LOCKS = ["GENRES", "STUDIOS", "PEOPLE", "PARENTAL_RATING"];
  // Picking artwork locks its kind; these unlock it for refreshes again.
  let locks = $derived([...LOCKS, ...(["BOOK", "AUDIO_BOOK"].includes(work.kind) ? ["SERIES"] : []), ...(PICKABLE[work.kind] ?? ["PRIMARY"]).map((kind) => `${kind}_IMAGE`)]);

  // What the title was found as: the chosen file, or for a series or season the folder its files share.
  // A lock or an edit hands over a new `work`; only another title asks again.
  let workId = $derived(work.id);
  let folder = $state(null);
  $effect(() => {
    folder = null;
    if (!open || media) return;
    const id = workId;
    request(workFolder, { id }).then((result) => { if (workId === id) folder = result?.workFolder ?? null; }, () => {});
  });
  let onDisk = $derived.by(() => {
    const path = media?.path ?? folder;
    if (!path) return null;
    const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
    return { path, file: !!media, name: path.slice(cut + 1) || path, parent: cut > 0 ? path.slice(0, cut) : path.slice(0, cut + 1) };
  });

  async function copyPath() {
    try {
      await navigator.clipboard.writeText(onDisk.path);
      toast("Path copied", "success");
    } catch {
      toast("Couldn’t reach the clipboard — select the path and copy it instead", "error");
    }
  }

  const KINDS = [{ value: "RECAP", label: "Recap" }, { value: "INTRO", label: "Intro" }, { value: "CREDITS", label: "Credits" }, { value: "PREVIEW", label: "Preview" }];
  const SOURCES = { MANUAL: "set by hand", CHAPTER: "chapter title", REMOTE: "provider", AUDIO: "shared audio", VIDEO: "picture" };
  // When marker providers were last asked about this edition, and what they said.
  let lastFetch = $derived(edition?.segmentFetch);
  $effect(() => { if (open && lastFetch?.provider) ensureCredits(); });
  let fetchedFrom = $derived(lastFetch?.provider ? lastFetch.providerName ?? providerCredits.byProvider[lastFetch.provider]?.name ?? lastFetch.provider : null);
  const OUTCOME = { FOUND: "had markers", UNKNOWN: "had none", FAILED: "couldn’t be asked" };
  // Tenths where an edge has them: detected edges rarely fall on a whole second.
  const clock = (ms) => (ms % 1000 >= 100 ? `${timecode(ms)}.${Math.floor((ms % 1000) / 100)}` : timecode(ms));
  const asRow = (segment) => ({ kind: segment.kind, start: clock(segment.startMs), end: clock(segment.endMs), source: segment.source, from: segment });
  let rows = $state([]);
  $effect(() => { rows = (edition?.segments ?? []).map(asRow); });

  let query = $state("");
  let year = $state("");
  let matches = $state([]);
  let credits = $state(new Map());
  let searching = $state(false);
  let busy = $state("");

  async function search(event) {
    event.preventDefault();
    searching = true;
    const result = await attempt(() => request(metadataSearch, { query: query || work.title, kind: work.kind, year: year ? Number(year) : work.year }));
    matches = result?.searchMetadata ?? [];
    credits = new Map((result?.providerAttributions ?? []).map((credit) => [credit.provider, credit]));
    searching = false;
  }

  async function identify(match) {
    busy = "identify";
    const result = await attempt(() => identifyWork.mutate({ id: work.id, provider: match.provider, externalId: { namespace: match.externalId.namespace, value: match.externalId.value } }), `Matched to “${match.title}”`);
    busy = "";
    if (result) matches = [];
  }

  async function refresh(force) {
    busy = force ? "force" : "refresh";
    await attempt(() => refreshMetadata.mutate({ id: work.id, force }), "Metadata refreshed");
    busy = "";
  }

  async function save(event) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const fields = {};
    for (const [key, value] of form.entries()) {
      const original = key === "overview" ? work.overview : work[key];
      if (value === "" || String(original ?? "") === value) continue;
      fields[key] = key === "year" || key === "communityRating" ? Number(value) : value;
    }
    if (!Object.keys(fields).length) return;
    busy = "save";
    await attempt(() => updateWork.mutate({ id: work.id, fields }), "Saved — edited fields are now locked");
    busy = "";
  }

  // ---- music: an album's release and a track's performers -------------------------------
  const RELEASE_TYPES = [["ALBUM", "Album"], ["EP", "EP"], ["SINGLE", "Single"], ["LIVE", "Live"], ["COMPILATION", "Compilation"], ["SOUNDTRACK", "Soundtrack"], ["REMIX", "Remix"], ["OTHER", "Other"]].map(([value, label]) => ({ value, label }));
  const ROLES = [{ value: "MAIN", label: "Main" }, { value: "FEATURED", label: "Featured" }];
  let music = $state(null);
  let release = $state({ albumType: "ALBUM", albumArtist: "", label: "", catalogNumber: "" });
  let performers = $state([]);
  $effect(() => {
    music = null;
    if (!open || !["ALBUM", "TRACK"].includes(work.kind)) return;
    const id = workId;
    request(musicDetails, { id }).then((result) => {
      if (workId !== id || !result?.work) return;
      music = result.work;
      const album = music.musicAlbum;
      if (album) release = { albumType: album.albumType, albumArtist: album.artistCredit, label: album.label ?? "", catalogNumber: album.catalogNumber ?? "" };
      performers = (music.musicTrack?.artists ?? []).map((credit) => ({ name: credit.artist.title, role: credit.role }));
    }, () => {});
  });

  async function saveRelease(event) {
    event.preventDefault();
    const was = music?.musicAlbum;
    if (!was) return;
    const fields = {};
    if (release.albumType !== was.albumType) fields.albumType = release.albumType;
    if (release.albumArtist.trim() && release.albumArtist.trim() !== was.artistCredit) fields.albumArtist = release.albumArtist.trim();
    if (release.label.trim() !== (was.label ?? "")) fields.label = release.label.trim();
    if (release.catalogNumber.trim() !== (was.catalogNumber ?? "")) fields.catalogNumber = release.catalogNumber.trim();
    if (!Object.keys(fields).length) return;
    busy = "release";
    const result = await attempt(() => updateMusicAlbum.mutate({ id: work.id, fields }), "Saved — edited fields are now locked");
    if (result?.updateMusicAlbum) music = { ...music, musicAlbum: result.updateMusicAlbum.musicAlbum };
    busy = "";
  }

  async function savePerformers(event) {
    event.preventDefault();
    const artists = performers.filter((each) => each.name.trim()).map((each) => ({ name: each.name.trim(), role: each.role }));
    if (!artists.length) return toast("A track needs someone performing it");
    busy = "performers";
    await attempt(() => setTrackArtists.mutate({ id: work.id, artists }), "Saved — the credits are now locked");
    busy = "";
  }

  async function saveSegments(event) {
    event.preventDefault();
    const untouched = (row) => row.from && row.kind === row.from.kind && row.start === clock(row.from.startMs) && row.end === clock(row.from.endMs);
    const shown = edition.segments;
    // Saving replaces every segment set by hand, so a kind goes along when it's edited, added or
    // removed, or was already set by hand. The rest stay detection's.
    const changed = new Set([
      ...rows.filter((row) => !untouched(row)).map((row) => row.kind),
      ...shown.filter((s) => s.source === "MANUAL" || !rows.some((row) => row.from?.kind === s.kind && row.from.startMs === s.startMs)).map((s) => s.kind),
    ]);
    const segments = [];
    for (const row of rows.filter((row) => changed.has(row.kind))) {
      const [startMs, endMs] = untouched(row) ? [row.from.startMs, row.from.endMs] : [parseTimecode(row.start), parseTimecode(row.end)];
      if (startMs == null || endMs == null || endMs <= startMs) return toast(`Check the ${row.kind.toLowerCase()}'s times: start before end, like 1:05`);
      segments.push({ kind: row.kind, startMs, endMs });
    }
    // A kind that showed and was removed is one the edition has none of, whatever detection says.
    const without = [...changed].filter((kind) => !segments.some((s) => s.kind === kind));
    busy = "segments";
    await attempt(() => setSegments.mutate({ id: edition.id, segments, without }), "Segments saved");
    busy = "";
  }

  async function detectAgain() {
    busy = "detect";
    await attempt(() => detectSegments.mutate({ id: edition.id }), "Detecting again in the background");
    busy = "";
  }

  async function askProviders() {
    busy = "fetch";
    await attempt(() => fetchSegments.mutate({ id: edition.id }), "Asking marker providers again in the background");
    busy = "";
  }

  async function useDetection() {
    busy = "segments";
    await attempt(() => setSegments.mutate({ id: edition.id, segments: [], without: [] }), "Back to what detection finds");
    busy = "";
  }

  async function toggleLock(field) {
    await attempt(() => lockField.mutate({ id: work.id, field, locked: !work.lockedFields.includes(field) }));
  }

  async function remove(kind) {
    const label = { work: `“${work.title}”`, edition: `the “${edition?.name}” edition`, media: `part ${(media?.partIndex ?? 0) + 1} of this edition` }[kind];
    const answer = await ask({ title: `Delete ${label}?`, message: "Database-only removals reappear on the next scan while the files stay on disk.", option: "Also delete the files from disk", confirmLabel: "Delete", danger: true });
    if (!answer.confirmed) return;
    const [mutation, id] = { work: [deleteWork, work.id], edition: [deleteEdition, edition?.id], media: [deleteMedia, media?.id] }[kind];
    const result = await attempt(() => mutation.mutate({ id, files: answer.option }), "Deleted");
    if (!result) return;
    open = false;
    if (kind === "work") {
      await goto(work.parentId ? `/works/${work.parentId}` : `/libraries/${work.libraryId}`, { replaceState: true });
      cache.get("Work", { id }).delete();
    } else onremoved();
  }
</script>

<Dialog bind:open title="Manage “{work.title}”" description="Metadata, matching and files. Changes apply for everyone on this server." variant="sheet" width={560}>
  <section>
    <h3><MagnifyingGlass size={16} />Identify</h3>
    {#if onDisk}
      <div class="on-disk" aria-label={onDisk.file ? "File" : "Folder"}>
        {#if onDisk.file}<FileVideo size={18} />{:else}<FolderSimple size={18} />{/if}
        <span class="where">
          <strong>{onDisk.name}</strong>
          {#if onDisk.parent}<small dir="rtl" title={onDisk.path}><bdi>{onDisk.parent}</bdi></small>{/if}
        </span>
        <Tip text="Copy path">{#snippet children(tip)}<button {...tip} type="button" class="icon-btn sm" aria-label="Copy path" onclick={copyPath}><Copy size={16} /></button>{/snippet}</Tip>
      </div>
    {/if}
    {#if work.externalIds?.length}
      <!-- Named and linked as the server describes each id, whichever provider it's from. -->
      <ul class="ids" aria-label="Known as">
        {#each work.externalIds as id (id.namespace + ":" + id.value)}
          {@const href = webUrl(id.url)}
          <li>{#if href}<Chip label={id.label ?? id.namespace} detail={id.value} icon={ArrowSquareOut} look="outline" size="regular" {href} target="_blank" rel="noopener noreferrer" />{:else}<Chip label={id.label ?? id.namespace} detail={id.value} look="outline" size="regular" />{/if}</li>
        {/each}
      </ul>
    {/if}
    <form class="identify" onsubmit={search}>
      <label class="field">Title<input bind:value={query} placeholder={work.title} /></label>
      <label class="field">Year<input bind:value={year} type="number" placeholder={work.year ?? "Any"} /></label>
      <button class="btn outline" disabled={searching}>{#if searching}<span class="spinner sm"></span>{/if}Search</button>
    </form>
    {#if matches.length}
      <ul class="matches stagger">
        {#each matches as match, index}
          {@const credit = credits.get(match.provider)}
          <li style:--i={index}>
            <button onclick={() => identify(match)} disabled={busy === "identify"}>
              <span class="match"><strong>{match.title}</strong><small>{#if credit?.logoUrl}<ProviderLogo {credit} height={16} />{:else}{credit?.name ?? match.externalId.label} ·{/if} {match.externalId.value}</small></span>
              <span class="conf"><span>{match.year ?? "—"}</span><Chip label="{Math.round(match.confidence * 100)}%" tone={match.confidence >= 0.85 ? "success" : "neutral"} /></span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="row">
      <button class="btn sm" onclick={() => refresh(false)} disabled={!!busy}>{#if busy === "refresh"}<span class="spinner sm"></span>{:else}<ArrowsClockwise size={15} />{/if}Refresh metadata</button>
      <button class="btn sm ghost" onclick={() => refresh(true)} disabled={!!busy}>{#if busy === "force"}<span class="spinner sm"></span>{/if}Force full refresh</button>
    </div>
  </section>

  <section>
    <h3><ImageIcon size={16} />Artwork</h3>
    <p class="hint">Choose from every image provider on this server. A pick stays through refreshes until you unlock it below.</p>
    {#key work.id}<ArtworkPicker {work} />{/key}
  </section>

  <section>
    <h3><PencilSimple size={16} />Edit details</h3>
    <p class="hint">Saving locks what you changed, so refreshes leave it alone.</p>
    <!-- Keyed on the title alone, so toggling a lock mid-edit keeps what's typed. -->
    {#key work.id}
      <form class="fields" onsubmit={save}>
        {#each FIELDS as [key, label]}
          <div class="field">
            <span class="label">
              <label for="edit-{key}">{label}</label>{@render lockToggle(lockOf(key), label)}
            </span>
            <input id="edit-{key}" name={key} value={work[key] ?? ""} inputmode={key === "year" || key === "communityRating" ? "decimal" : undefined} />
          </div>
        {/each}
        <div class="field full">
          <span class="label"><label for="edit-overview">Overview</label>{@render lockToggle("OVERVIEW", "Overview")}</span>
          <textarea id="edit-overview" name="overview" rows="5" value={work.overview ?? ""}></textarea>
        </div>
        <div class="form-actions full"><button class="btn primary sm" disabled={busy === "save"}>{#if busy === "save"}<span class="spinner sm"></span>{/if}Save changes</button></div>
      </form>
    {/key}
  </section>

  {#if music?.musicAlbum}
    <section>
      <h3><VinylRecord size={16} />Release</h3>
      <p class="hint">What the files’ tags say of the album. Saving locks what you changed, so rescans leave it alone.</p>
      <form class="fields" onsubmit={saveRelease}>
        <div class="field">
          <span class="label"><span>Release type</span>{@render lockToggle("ALBUM_TYPE", "Release type")}</span>
          <Select bind:value={release.albumType} items={RELEASE_TYPES} label="Release type" />
        </div>
        <div class="field">
          <span class="label"><label for="edit-album-artist">Album artist</label>{@render lockToggle("ALBUM_ARTIST", "Album artist")}</span>
          <input id="edit-album-artist" bind:value={release.albumArtist} autocomplete="off" />
        </div>
        <div class="field">
          <span class="label"><label for="edit-label">Label</label>{@render lockToggle("LABEL", "Label")}</span>
          <input id="edit-label" bind:value={release.label} autocomplete="off" />
        </div>
        <div class="field">
          <span class="label"><label for="edit-catalog">Catalogue number</label>{@render lockToggle("CATALOG_NUMBER", "Catalogue number")}</span>
          <input id="edit-catalog" bind:value={release.catalogNumber} autocomplete="off" />
        </div>
        <div class="form-actions full"><button class="btn primary sm" disabled={busy === "release"}>{#if busy === "release"}<span class="spinner sm"></span>{/if}Save release</button></div>
      </form>
    </section>
  {:else if music?.musicTrack}
    <section>
      <h3><MicrophoneStage size={16} />Artists</h3>
      <p class="hint">Who performs it, in credit order. Saving locks the credits, so rescans leave them alone.</p>
      <form class="segments" onsubmit={savePerformers}>
        {#each performers as performer, index}
          <div class="credit">
            <input class="input" bind:value={performer.name} aria-label="Artist" autocomplete="off" />
            <Select bind:value={performer.role} items={ROLES} label="Credited as" />
            <button type="button" class="btn ghost sm icon" aria-label="Remove {performer.name || 'artist'}" onclick={() => performers.splice(index, 1)}><X size={15} /></button>
          </div>
        {/each}
        <div class="row">
          <button type="button" class="btn ghost sm" onclick={() => performers.push({ name: "", role: performers.length ? "FEATURED" : "MAIN" })}><Plus size={15} />Add</button>
          <button class="btn primary sm" disabled={!!busy}>{#if busy === "performers"}<span class="spinner sm"></span>{/if}Save</button>
          <span class="field">{@render lockToggle("ARTISTS", "Artists")}</span>
        </div>
      </form>
    </section>
  {/if}

  {#if edition && work.kind === "AUDIO_BOOK"}
    <ChapterEditor {edition} {work} />
  {:else if edition && work.kind !== "BOOK"}
    <section>
      <h3><FastForward size={16} />Skippable parts</h3>
      <p class="hint">What players offer to skip in the “{edition.name}” edition. Intros and credits come from marker providers, from audio a series' episodes share and from chapter titles; what you save here wins over all of them.</p>
      <div class="fetch">
        <p>
          {#if !lastFetch}Marker providers haven’t been asked about it yet.
          {:else}{fetchedFrom ?? "Marker providers"} {OUTCOME[lastFetch.outcome]} {ago(lastFetch.fetchedAt)}{#if lastFetch.failures > 1} ({lastFetch.failures} times in a row){/if}; asked again {ago(lastFetch.nextFetchAt)}.{/if}
          {#if lastFetch?.message}<small class="why">{lastFetch.message}</small>{/if}
        </p>
        <button type="button" class="btn sm ghost" onclick={askProviders} disabled={!!busy}>{#if busy === "fetch"}<span class="spinner sm"></span>{:else}<ArrowsClockwise size={15} />{/if}Ask providers again</button>
      </div>
      <form class="segments" onsubmit={saveSegments}>
        {#each rows as row, index}
          <div class="segment">
            <Select bind:value={row.kind} items={KINDS} label="Part" />
            <input class="input" bind:value={row.start} aria-label="Starts at" inputmode="decimal" />
            <input class="input" bind:value={row.end} aria-label="Ends at" inputmode="decimal" />
            <small>{row.source ? SOURCES[row.source] : "new"}</small>
            <button type="button" class="btn ghost sm icon" aria-label="Remove" onclick={() => rows.splice(index, 1)}><X size={15} /></button>
          </div>
        {:else}
          <p class="hint">None found yet. Episodes are compared once their neighbours are scanned.</p>
        {/each}
        <div class="row">
          <button type="button" class="btn ghost sm" onclick={() => rows.push({ kind: "INTRO", start: "0:00", end: "1:00", source: null })}><Plus size={15} />Add</button>
          <button class="btn primary sm" disabled={!!busy}>{#if busy === "segments"}<span class="spinner sm"></span>{/if}Save</button>
          <button type="button" class="btn sm" onclick={detectAgain} disabled={!!busy}>{#if busy === "detect"}<span class="spinner sm"></span>{:else}<ArrowsClockwise size={15} />{/if}Detect again</button>
          <button type="button" class="btn sm ghost" onclick={useDetection} disabled={!!busy}>Use detection</button>
        </div>
      </form>
    </section>
  {/if}

  <section>
    <h3><Lock size={16} />More locks</h3>
    <p class="hint">For what has no field above. Locked fields are never overwritten by provider refreshes.</p>
    <div class="locks">
      {#each locks as field}
        <Chip label={titleCase(field)} icon={work.lockedFields.includes(field) ? Lock : LockOpen} size="regular" selected={work.lockedFields.includes(field)} onclick={() => toggleLock(field)} />
      {/each}
    </div>
  </section>

  <section class="danger">
    <h3><Trash size={16} />Remove</h3>
    <div class="row">
      <button class="btn danger sm" onclick={() => remove("work")}>Delete title</button>
      {#if edition}<button class="btn danger sm" onclick={() => remove("edition")}>Delete edition</button>{/if}
      {#if media}<button class="btn danger sm" onclick={() => remove("media")}>Delete media file</button>{/if}
    </div>
  </section>
</Dialog>

{#snippet lockToggle(field, label)}
  {@const locked = work.lockedFields.includes(field)}
  <Tip text={locked ? "Refreshes leave this alone. Unlock to let them update it." : "Lock to keep refreshes from changing this"}>
    {#snippet children(tip)}
      <button {...tip} type="button" class="lock" class:on={locked} aria-pressed={locked} aria-label="Lock {label.toLowerCase()}" onclick={() => toggleLock(field)}>
        {#if locked}<Lock size={13} weight="fill" />Locked{:else}<LockOpen size={14} />{/if}
      </button>
    {/snippet}
  </Tip>
{/snippet}

<style>
  section { display: grid; gap: 14px; padding: 22px 0; border-top: 1px solid var(--line); }
  section:first-child { border-top: 0; padding-top: 4px; }
  h3 { display: flex; align-items: center; gap: 9px; font-size: 0.95rem; }
  h3 :global(svg) { color: var(--text-3); }
  .identify { display: grid; grid-template-columns: 1fr 96px auto; gap: 10px; align-items: end; }
  .matches { display: grid; gap: 4px; }
  .matches button { display: flex; justify-content: space-between; align-items: center; gap: 12px; width: 100%; padding: 11px 13px; border-radius: 12px; background: var(--surface); text-align: left; transition: background var(--t); }
  .matches button:hover { background: var(--surface-3); }
  .matches span:first-child { display: grid; }
  .matches small { display: flex; align-items: center; flex-wrap: wrap; gap: 4px 8px; margin-top: 2px; color: var(--text-3); font-size: 0.8rem; }
  .conf { display: flex; gap: 12px; align-items: center; color: var(--text-2); font-size: 0.86rem; }
  .fields { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .fields .full { grid-column: 1 / -1; }
  .field .label { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-height: 24px; }
  .lock { display: inline-flex; align-items: center; gap: 5px; height: 24px; min-width: 28px; justify-content: center; padding: 0 7px; margin: -4px 0; border-radius: 99px; font-size: 0.74rem; font-weight: 600; color: var(--text-3); opacity: 0.6; transition: opacity var(--t), color var(--t), background var(--t); }
  .field:hover .lock, .field:focus-within .lock, .lock:focus-visible { opacity: 1; }
  .lock:hover { color: var(--text); background: var(--surface-2); }
  .lock:active { transform: scale(0.94); }
  .lock.on { opacity: 1; color: var(--accent); background: var(--accent-soft); }
  @media (hover: none) { .lock { opacity: 1; } }
  .ids { display: flex; flex-wrap: wrap; gap: 6px; }
  .ids li { display: flex; min-width: 0; max-width: 100%; }
  .on-disk { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 12px; padding: 10px 8px 10px 13px; border-radius: 12px; background: var(--surface); color: var(--text-3); }
  .where { display: grid; gap: 2px; min-width: 0; }
  .where strong { color: var(--text); font-size: 0.9rem; font-weight: 600; overflow-wrap: anywhere; user-select: text; }
  /* Right to left so a long folder loses its start, keeping the folders nearest the file. */
  .where small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; text-align: left; font-size: 0.8rem; user-select: text; }
  .hint { color: var(--text-3); font-size: 0.86rem; margin-top: -6px; }
  .locks { display: flex; flex-wrap: wrap; gap: 6px; }
  .segments { display: grid; gap: 8px; }
  .segment { display: grid; grid-template-columns: 130px 1fr 1fr 96px auto; gap: 8px; align-items: center; }
  .segment small { color: var(--text-3); font-size: 0.8rem; }
  .credit { display: grid; grid-template-columns: 1fr 140px auto; gap: 8px; align-items: center; }
  .segment input { font-variant-numeric: tabular-nums; }
  @media (max-width: 520px) { .identify, .fields { grid-template-columns: 1fr; } .segment { grid-template-columns: 1fr 1fr; } .segment small { display: none; } }
  .fetch { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; margin-bottom: 10px; padding: 10px 12px; border-radius: var(--r-s); background: var(--surface); font-size: 0.86rem; color: var(--text-2); }
  .fetch p { flex: 1 1 240px; display: grid; gap: 2px; }
  .why { color: var(--danger); font-size: 0.8rem; }
</style>
