<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowClockwise from "phosphor-svelte/lib/ArrowClockwise";
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Play from "phosphor-svelte/lib/Play";
  import Warning from "phosphor-svelte/lib/Warning";
  import { goto } from "$app/navigation";
  import { ReopenProblemReportStore, ResolveProblemReportStore, StartScanStore } from "$houdini";
  import { timecode, versionLabel } from "$format";
  import { date } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { categoryLabel, episodePlace, isFileProblem, planLabel } from "$lib/reports.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import { playTitle } from "$lib/workActions.svelte.js";
  import Avatar from "$components/Avatar.svelte";
  import { ago } from "$components/account/relative.js";
  import Chip from "$components/ui/Chip.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import StatusChip from "$components/ui/StatusChip.svelte";
  import ReportThread from "./ReportThread.svelte";

  /**
   * One report: what was captured, its thread, and for an administrator
   * the way to the fix and resolving it. `libraries` name the library to
   * rescan.
   */
  let { report, admin = false, libraries = [] } = $props();

  let work = $derived(report.work);
  let open = $derived(report.status === "OPEN");
  let place = $derived(episodePlace(work));
  let playback = $derived(report.playback);
  let file = $derived(report.mediaFile);
  let fileName = $derived(file?.path.split("/").pop() ?? null);
  let version = $derived([report.edition && report.edition.name !== "Default" ? report.edition.name : null, file ? versionLabel(file.probe) : null].filter(Boolean).join(" · "));
  let library = $derived(libraries.find((item) => item.id === work?.libraryId));
  let reporter = $derived(report.reportedBy?.name ?? (report.mine ? "You" : null));

  let deciding = $state({ open: false, resolve: true, note: "", saving: false });

  function playFromHere() {
    if (!work) return;
    void playTitle(work, { editionId: report.edition?.id, mediaFileId: file?.id, positionMs: playback?.positionMs ?? undefined });
  }

  async function rescan() {
    if (library) await attempt(() => request(new StartScanStore(), { id: library.id }), `Rescanning ${library.name}`);
  }

  async function decide(event) {
    event.preventDefault();
    deciding.saving = true;
    const note = deciding.note.trim() || null;
    const result = await attempt(() => deciding.resolve ? request(new ResolveProblemReportStore(), { id: report.id, note }) : request(new ReopenProblemReportStore(), { id: report.id, note }), deciding.resolve ? "Resolved. Whoever reported it is told." : "Reopened");
    deciding.saving = false;
    if (result) deciding.open = false;
  }
</script>

<article class="detail">
  <header>
    <div class="chips">
      <StatusChip report={report.status} size="regular" />
      <Chip label={categoryLabel(report.category)} look="outline" size="regular" />
    </div>
    <h2>{#if work}<a href="/works/{work.id}">{report.title}</a>{:else}{report.title}{/if}</h2>
    <p class="who">
      {#if report.reportedBy}<Avatar user={report.reportedBy} size={20} />{/if}
      <span>{[reporter ? `${reporter} reported it` : "Reported", ago(report.createdAt), report.alsoReportedBy ? `${report.alsoReportedBy} more ${report.alsoReportedBy === 1 ? "is" : "are"} seeing it` : null].filter(Boolean).join(" · ")}</span>
    </p>
  </header>

  {#if report.fileChanged}
    <p class="changed"><Warning size={16} />The file has changed since this was reported.</p>
  {/if}

  <dl class="context">
    {#if place}<dt>Episode</dt><dd>{place}{#if work?.seriesTitle} of {work.seriesTitle}{/if}</dd>{/if}
    {#if playback?.positionMs != null}<dt>At</dt><dd class="tabular">{timecode(playback.positionMs)}</dd>{/if}
    {#if playback?.audio}<dt>Audio</dt><dd>{playback.audio}</dd>{/if}
    {#if playback}<dt>Subtitles</dt><dd>{playback.subtitles ?? "Off"}</dd>{/if}
    {#if playback?.plan}
      <dt>Playing</dt>
      <dd>{planLabel(playback.plan)}{#if playback.reasons.length}<ul class="why">{#each playback.reasons as reason, index (`${reason.code}:${index}`)}<li>{reason.description}</li>{/each}</ul>{/if}</dd>
    {/if}
    {#if version || fileName}<dt>Version</dt><dd>{version}{#if admin && fileName}<small class="mono">{fileName}</small>{/if}</dd>{/if}
    {#if report.client || report.device}<dt>From</dt><dd>{[report.client, report.device].filter(Boolean).join(" on ")}</dd>{/if}
    <dt>Reported</dt><dd>{date(report.createdAt, { dateStyle: "medium", timeStyle: "short" })}</dd>
    {#if report.resolvedAt}<dt>Resolved</dt><dd>{date(report.resolvedAt, { dateStyle: "medium", timeStyle: "short" })}</dd>{/if}
  </dl>

  {#if work}
    <div class="actions">
      {#if playback?.positionMs != null}
        <button class="btn sm" onclick={playFromHere}><Play size={14} weight="fill" />Play from {timecode(playback.positionMs)}</button>
      {/if}
      {#if admin}
        {#if report.category === "METADATA"}
          <button class="btn sm" onclick={() => goto(`/works/${work.id}?manage`)}><MagnifyingGlass size={14} />Fix the match</button>
        {:else}
          <button class="btn sm ghost" onclick={() => goto(`/works/${work.id}?manage`)}><PencilSimple size={14} />Manage the title</button>
        {/if}
        {#if isFileProblem(report.category) && library}
          <button class="btn sm ghost" onclick={rescan}><ArrowClockwise size={14} />Rescan {library.name}</button>
        {/if}
        <span class="spacer"></span>
        {#if open}
          <button class="btn primary sm" onclick={() => (deciding = { open: true, resolve: true, note: "", saving: false })}><CheckCircle size={14} weight="bold" />Resolve</button>
        {:else}
          <button class="btn sm" onclick={() => (deciding = { open: true, resolve: false, note: "", saving: false })}><ArrowCounterClockwise size={14} />Reopen</button>
        {/if}
      {/if}
    </div>
  {/if}

  <ReportThread {report} />
</article>

<Dialog bind:open={deciding.open} title={deciding.resolve ? "Resolve this report?" : "Reopen this report?"} description={deciding.resolve ? "Whoever reported it, and everyone seeing it too, is told." : "It goes back on the open list, and whoever reported it is told."} width={460}>
  <form id="decide-report" onsubmit={decide}>
    <label class="field">Note<textarea bind:value={deciding.note} rows="3" maxlength="2000" placeholder={deciding.resolve ? "Optional: what you did, “Replaced the file”" : "Optional"}></textarea></label>
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (deciding.open = false)}>Cancel</button>
    <button class="btn primary" form="decide-report" disabled={deciding.saving}>{#if deciding.saving}<span class="spinner sm"></span>{/if}{deciding.resolve ? "Resolve" : "Reopen"}</button>
  {/snippet}
</Dialog>

<style>
  .detail { display: grid; gap: 20px; align-content: start; }
  header { display: grid; gap: 8px; }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; }
  h2 { font-size: 1.3rem; font-weight: 650; letter-spacing: -0.015em; }
  h2 a:hover { text-decoration: underline; text-underline-offset: 3px; }
  .who { display: flex; align-items: center; gap: 8px; color: var(--text-3); font-size: 0.86rem; }
  .changed { display: flex; align-items: center; gap: 8px; padding: 10px 14px; border-radius: var(--r); background: var(--surface-2); color: var(--warning); font-size: 0.88rem; }
  .context { display: grid; grid-template-columns: max-content 1fr; gap: 8px 18px; font-size: 0.9rem; }
  dt { color: var(--text-3); }
  dd { display: grid; gap: 4px; color: var(--text); min-width: 0; }
  dd small { color: var(--text-3); overflow-wrap: anywhere; }
  .why { display: grid; gap: 2px; color: var(--text-2); font-size: 0.84rem; }
  .why li::first-letter { text-transform: uppercase; }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .spacer { flex: 1; }
  @media (max-width: 560px) { .spacer { display: none; } }
</style>
