<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import FastForward from "phosphor-svelte/lib/FastForward";
  import ImageIcon from "phosphor-svelte/lib/ImageIcon";
  import Lock from "phosphor-svelte/lib/Lock";
  import LockOpen from "phosphor-svelte/lib/LockOpen";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Plus from "phosphor-svelte/lib/Plus";
  import Trash from "phosphor-svelte/lib/Trash";
  import X from "phosphor-svelte/lib/X";
  import { goto } from "$app/navigation";
  import { cache, graphql } from "$houdini";
  import { parseTimecode, timecode, titleCase } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { ask, attempt, toast } from "$lib/ui.svelte.js";
  import ProviderLogo from "$components/ProviderLogo.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Select from "$components/ui/Select.svelte";
  import ArtworkPicker, { PICKABLE } from "./ArtworkPicker.svelte";

  /** Edits land in the cache by themselves; `onremoved` follows an edition or file removal. */
  let { open = $bindable(false), work, edition = null, media = null, onremoved } = $props();

  const metadataSearch = graphql(`
    query MetadataSearch($query: String!, $kind: WorkKind!, $year: Int) @cache(policy: NetworkOnly) {
      searchMetadata(query: $query, kind: $kind, year: $year) { externalId { kind value } title year confidence provider }
      providerAttributions { provider name logoUrl }
    }
  `);
  const identifyWork = graphql(`
    mutation IdentifyWork($id: ID!, $provider: String!, $kind: ExternalIdKind!, $value: String!) {
      identifyWork(workId: $id, provider: $provider, externalId: { kind: $kind, value: $value }) {
        ...WorkFull
        attributions { provider name text url logoUrl }
      }
    }
  `);
  const refreshMetadata = graphql(`
    mutation RefreshMetadata($id: ID!, $force: Boolean!) {
      refreshMetadata(workId: $id, force: $force) {
        ...WorkFull
        attributions { provider name text url logoUrl }
      }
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
  const detectSegments = graphql(`
    mutation DetectEditionSegments($id: ID!) { detectEditionSegments(editionId: $id) { ...EditionFull } }
  `);
  const deleteMedia = graphql(`
    mutation DeleteMediaFile($id: ID!, $files: Boolean!) { deleteMediaFile(id: $id, deleteFile: $files) }
  `);

  const FIELDS = [["title", "Title"], ["sortTitle", "Sort title"], ["originalTitle", "Original title"], ["year", "Year"], ["releaseDate", "Release date"], ["communityRating", "Rating"], ["tagline", "Tagline"]];
  const LOCKS = ["TITLE", "SORT_TITLE", "ORIGINAL_TITLE", "YEAR", "RELEASE_DATE", "OVERVIEW", "TAGLINE", "COMMUNITY_RATING", "GENRES", "STUDIOS", "PEOPLE", "PARENTAL_RATING"];
  // Picking artwork locks its kind; these unlock it for refreshes again.
  let locks = $derived([...LOCKS, ...(PICKABLE[work.kind] ?? ["PRIMARY"]).map((kind) => `${kind}_IMAGE`)]);

  const KINDS = [{ value: "RECAP", label: "Recap" }, { value: "INTRO", label: "Intro" }, { value: "CREDITS", label: "Credits" }, { value: "PREVIEW", label: "Preview" }];
  const SOURCES = { MANUAL: "set by hand", CHAPTER: "chapter title", AUDIO: "shared audio", VIDEO: "picture" };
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
    const result = await attempt(() => identifyWork.mutate({ id: work.id, provider: match.provider, kind: match.externalId.kind, value: match.externalId.value }), `Matched to “${match.title}”`);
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
              <span class="match"><strong>{match.title}</strong><small>{#if credit?.logoUrl}<ProviderLogo {credit} height={16} />{:else}{credit?.name ?? match.provider} ·{/if} {match.externalId.value}</small></span>
              <span class="conf"><span>{match.year ?? "—"}</span><span class="pct" style:--p={match.confidence}>{Math.round(match.confidence * 100)}%</span></span>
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
    {#key work}
      <form class="fields" onsubmit={save}>
        {#each FIELDS as [key, label]}
          <label class="field">{label}{#if work.lockedFields.includes(key.replace(/[A-Z]/g, (c) => `_${c}`).toUpperCase())}<small><Lock size={11} /> locked</small>{/if}<input name={key} value={work[key] ?? ""} inputmode={key === "year" || key === "communityRating" ? "decimal" : undefined} /></label>
        {/each}
        <label class="field full">Overview<textarea name="overview" rows="5">{work.overview ?? ""}</textarea></label>
        <div class="form-actions full"><button class="btn primary sm" disabled={busy === "save"}>{#if busy === "save"}<span class="spinner sm"></span>{/if}Save changes</button></div>
      </form>
    {/key}
  </section>

  {#if edition}
    <section>
      <h3><FastForward size={16} />Skippable parts</h3>
      <p class="hint">What players offer to skip in the “{edition.name}” edition. Intros and credits are found from audio a series' episodes share and from chapter titles; what you save here wins over both.</p>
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
    <h3><Lock size={16} />Field locks</h3>
    <p class="hint">Locked fields are never overwritten by provider refreshes.</p>
    <div class="locks">
      {#each locks as field}
        <button class:on={work.lockedFields.includes(field)} aria-pressed={work.lockedFields.includes(field)} onclick={() => toggleLock(field)}>
          {#if work.lockedFields.includes(field)}<Lock size={13} />{:else}<LockOpen size={13} />{/if}{titleCase(field)}
        </button>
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
  .pct { padding: 2px 8px; border-radius: 99px; font-weight: 650; background: color-mix(in srgb, var(--accent) calc(var(--p) * 30%), transparent); color: var(--text); }
  .fields { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .fields .full { grid-column: 1 / -1; }
  .field small { display: inline-flex; align-items: center; gap: 4px; color: var(--warning); margin-left: 8px; }
  .hint { color: var(--text-3); font-size: 0.86rem; margin-top: -6px; }
  .locks { display: flex; flex-wrap: wrap; gap: 6px; }
  .locks button { display: inline-flex; align-items: center; gap: 6px; height: 30px; padding: 0 11px; border-radius: 99px; border: 1px solid var(--line-strong); font-size: 0.8rem; font-weight: 550; color: var(--text-2); transition: all var(--t); }
  .locks button.on { background: var(--accent-soft); color: var(--accent); border-color: transparent; }
  .segments { display: grid; gap: 8px; }
  .segment { display: grid; grid-template-columns: 130px 1fr 1fr 96px auto; gap: 8px; align-items: center; }
  .segment small { color: var(--text-3); font-size: 0.8rem; }
  .segment input { font-variant-numeric: tabular-nums; }
  @media (max-width: 520px) { .identify, .fields { grid-template-columns: 1fr; } .segment { grid-template-columns: 1fr 1fr; } .segment small { display: none; } }
</style>
