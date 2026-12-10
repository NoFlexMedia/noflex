<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import Book from "phosphor-svelte/lib/Book";
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import Books from "phosphor-svelte/lib/Books";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import Gear from "phosphor-svelte/lib/Gear";
  import ImageIcon from "phosphor-svelte/lib/ImageIcon";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import Stack from "phosphor-svelte/lib/Stack";
  import StopCircle from "phosphor-svelte/lib/StopCircle";
  import Television from "phosphor-svelte/lib/Television";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { AdminBackgroundTasksUpdatesStore, AdminIndexingStore, AdminScannerStatusUpdatesStore, AdminSearchIndexUpdatesStore, cache, CancelLibraryScanStore, StartScanStore } from "$houdini";
  import { STEP_LABEL, stepProgress, TASK_ABOUT, TASK_LABEL, workLabel, working } from "$lib/backgroundTasks.js";
  import { timecode, titleCase } from "$format";
  import { LiveQuery } from "$lib/liveQuery.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import { ago } from "$components/account/relative.js";
  import Chip from "$components/ui/Chip.svelte";
  import EmbeddingSettings from "./EmbeddingSettings.svelte";
  import MusicAnalysis from "./MusicAnalysis.svelte";
  import { chipTone, ratio, stamp } from "./status/fmt.js";
  import Meter from "./status/Meter.svelte";

  /** `navigate(tab)` switches the admin page's tab. */
  let { navigate } = $props();

  const indexing = new LiveQuery(new AdminIndexingStore(), [new AdminScannerStatusUpdatesStore(), new AdminSearchIndexUpdatesStore(), new AdminBackgroundTasksUpdatesStore()], 15000);
  const triggerScan = new StartScanStore();
  const cancelScan = new CancelLibraryScanStore();

  let entries = $derived(indexing.data?.scannerStatus ?? []);
  let search = $derived(indexing.data?.searchIndexStatus);
  let tasks = $derived(indexing.data?.serverActivity?.tasks ?? []);
  let pressure = $derived(indexing.data?.serverActivity?.pressure);
  let active = $derived(tasks.filter(working));
  let busy = $derived(active.length > 0 || entries.some((entry) => entry.activeScan || entry.scan.state === "RUNNING"));
  let now = $state(Date.now());
  let starting = $state("");
  let stopping = $state("");
  let expanded = $state({});

  $effect(() => indexing.start());
  $effect(() => {
    if (!busy) return;
    const tick = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(tick);
  });

  const KIND_ICON = { MOVIES: FilmStrip, SHOWS: Television, MUSIC: MusicNotes, AUDIOBOOKS: BookOpen, BOOKS: Book, PHOTOS: ImageIcon, MIXED: Stack };
  const EVERY = { HOURLY: 3_600_000, DAILY: 86_400_000, WEEKLY: 604_800_000 };
  const SCHEDULE = { DISABLED: "Manual only", HOURLY: "Hourly", DAILY: "Daily", WEEKLY: "Weekly" };

  function lastAt(entry) {
    return entry.lastScan?.finishedAt ?? entry.lastScan?.startedAt ?? entry.scan.finishedAt ?? null;
  }

  function nextScan(entry) {
    const every = EVERY[entry.library.config.scanSchedule];
    if (!every) return { label: "Only when you scan", detail: "" };
    const last = lastAt(entry);
    if (!last) return { label: "Due now", detail: "Never scanned — the scheduler picks it up within 5 minutes." };
    const at = Date.parse(last) + every;
    if (at <= now) return { label: "Due now", detail: "The scheduler checks every 5 minutes." };
    return { label: ago(at, now), detail: stamp(new Date(at).toISOString()) };
  }

  function watcher(entry) {
    if (!entry.library.config.watchEnabled) return { tone: "", label: "Off", detail: "Filesystem watching is disabled for this library." };
    if (entry.watcher.state === "ACTIVE") return { tone: "ok", label: "Watching", detail: entry.watcher.since ? `Since ${stamp(entry.watcher.since)}` : "" };
    if (entry.watcher.state === "FAILED") return { tone: "bad", label: "Failed", detail: entry.watcher.error ?? "The watcher couldn’t start." };
    return { tone: "warn", label: "Not running", detail: "Watching is enabled but no watcher is running." };
  }

  function scanState(entry) {
    if (entry.activeScan || entry.scan.state === "RUNNING") return { tone: "accent", label: "Scanning" };
    if (entry.scan.state === "FAILED") return { tone: "bad", label: "Last scan failed" };
    if (entry.scan.state === "CANCELLED") return { tone: "warn", label: "Last scan cancelled" };
    if (lastAt(entry)) return { tone: "ok", label: "Indexed" };
    return { tone: "", label: "Never scanned" };
  }

  function taskState(task) {
    if (!working(task)) return { tone: "", label: "Idle" };
    if (task.run.waitingSince) {
      // Waiting on a scan or another sweep is the order things go in, not trouble.
      return task.run.waitingFor === "HOST" ? { tone: "warn", label: "Held back" } : { tone: "", label: "Queued" };
    }
    return { tone: "accent", label: "Running" };
  }

  const lastRunLine = (last) => [
    `Last run ${ago(last.finishedAt, now)}`,
    `${last.done.toLocaleString()} done`,
    last.failed && `${last.failed.toLocaleString()} failed`,
    `took ${timecode(Date.parse(last.finishedAt) - Date.parse(last.startedAt))}`,
  ].filter(Boolean).join(" · ");

  const elapsed = (entry) => {
    const started = entry.activeScan?.startedAt ?? entry.scan.startedAt;
    return started ? timecode(Math.max(0, now - Date.parse(started))) : "";
  };

  async function scan(entry) {
    starting = entry.library.id;
    const result = await attempt(() => triggerScan.mutate({ id: entry.library.id }), `Scanning ${entry.library.name}`);
    starting = "";
    if (result) { now = Date.now(); indexing.refresh(); cache.markStale(); }
  }

  // Only a scan started here or on schedule can be cancelled; a watcher's
  // rescan shows as active but stops with the watcher.
  async function cancel(entry) {
    stopping = entry.library.id;
    const result = await attempt(() => cancelScan.mutate({ id: entry.library.id }), `Cancelled scanning ${entry.library.name}`);
    stopping = "";
    if (result) { indexing.refresh(); cache.markStale(); }
  }
</script>

{#if !indexing.data && !indexing.error}
  <div class="diag">{#each Array(2) as _}<div class="panel skeleton tall"></div>{/each}</div>
{:else if indexing.error && !indexing.data}
  <State kind="error" title="Couldn’t read indexing state" message={indexing.error} action={() => indexing.refresh()} />
{:else}
  <div class="diag">
    {#if tasks.length}
      <section class="panel dense" aria-labelledby="background-work">
        <header class="panel-head">
          <span class="panel-icon"><Gear size={18} /></span>
          <div><h2 id="background-work">Background work</h2><p>What the server does with new files after a scan. A title still finding details is waiting on Metadata.</p></div>
          <span class="spacer"></span>
          {#if active.length}<Chip label="{active.length} running" tone="progress">{#snippet leading()}<span class="spinner icon" aria-hidden="true"></span>{/snippet}</Chip>{:else}<Chip label="All caught up" tone="success" />{/if}
        </header>
        <ul class="tasks">
          {#each tasks as task (task.kind)}
            {@const st = taskState(task)}
            {@const run = working(task) ? task.run : null}
            <li class="task" class:running={!!run}>
              <div class="task-head">
                <strong>{TASK_LABEL[task.kind] ?? titleCase(task.kind)}</strong>
                <Chip label={st.label} tone={chipTone(st.tone)} aria-live="polite" />
              </div>
              {#if run}
                <p class="step">
                  {STEP_LABEL[run.step] ?? "Looking for work"}{#if stepProgress(run)}<span class="tabular">{` · ${stepProgress(run)}`}</span>{/if}
                </p>
                {#if run.stepTotal}<Meter pct={ratio(run.stepDone, run.stepTotal)} warn={101} bad={101} thin label="{STEP_LABEL[run.step]} progress" />{/if}
                {#if run.work}<p class="now">Now on <a href="/works/{run.work.id}">{workLabel(run.work)}</a></p>{/if}
                {#if run.waitingSince && run.waitingFor === "SCAN"}
                  <p class="small faint">Waiting for the library scan to finish, so titles are in before the work on them.</p>
                {:else if run.waitingSince && run.waitingFor === "TURN"}
                  <p class="small faint">Waiting its turn: one task reads media files at a time, episode thumbnails and film art first.</p>
                {:else if run.waitingSince}
                  <p class="held"><WarningCircle size={14} /><span>Held back for <span class="tabular">{timecode(Math.max(0, now - Date.parse(run.waitingSince)))}</span> while the host is busy{pressure && pressure !== "NORMAL" ? ` (${pressure.toLowerCase()} pressure)` : ""}. If it stays busy, one item at a time still goes through.</span></p>
                {/if}
                <p class="small faint tabular">Started {ago(run.startedAt, now)} · {run.done.toLocaleString()} done{#if run.failed} · <span class="warn-text">{run.failed.toLocaleString()} failed</span>{/if}</p>
              {:else if task.lastRun}
                <p class="small faint tabular" title={stamp(task.lastRun.finishedAt)}>{lastRunLine(task.lastRun)}</p>
              {:else}
                <p class="small faint">{TASK_ABOUT[task.kind] ?? ""}</p>
              {/if}
            </li>
          {/each}
        </ul>
      </section>
    {/if}
    <MusicAnalysis {tasks} />
    {#if !entries.length}
      <State icon={Books} title="No libraries" message="Create a library on the Libraries tab; its scans, watcher and schedule show up here." />
    {/if}
    {#each entries as entry, index (entry.library.id)}
      {@const lib = entry.library}
      {@const Glyph = KIND_ICON[lib.kind] ?? Books}
      {@const st = scanState(entry)}
      {@const w = watcher(entry)}
      {@const next = nextScan(entry)}
      {@const running = st.label === "Scanning"}
      <article class="panel dense lib fade-up" class:running style:animation-delay="{index * 40}ms">
        {#if running}<div class="scanbar" aria-hidden="true"><span></span></div>{/if}
        <header class="panel-head">
          <span class="panel-icon"><Glyph size={18} /></span>
          <div class="title"><h2><a href="/libraries/{lib.id}">{lib.name}</a></h2><p>{titleCase(lib.kind)} · {lib.paths.length} {lib.paths.length === 1 ? "folder" : "folders"}</p></div>
          <span class="spacer"></span>
          <Chip label={st.label} detail={running ? elapsed(entry) : undefined} tone={chipTone(st.tone)} aria-live="polite">
            {#snippet leading()}{#if running}<span class="spinner icon" aria-hidden="true"></span>{/if}{/snippet}
          </Chip>
          {#if entry.scan.state === "RUNNING"}
            <button class="btn sm" onclick={() => cancel(entry)} disabled={stopping === lib.id}>
              {#if stopping === lib.id}<span class="spinner sm"></span>{:else}<StopCircle size={14} />{/if}Cancel scan
            </button>
          {:else}
            <button class="btn sm" onclick={() => scan(entry)} disabled={running || starting === lib.id}>
              {#if starting === lib.id}<span class="spinner sm"></span>{:else}<ArrowsClockwise size={14} />{/if}Scan now
            </button>
          {/if}
        </header>

        <dl class="kv">
          <div><dt>Schedule</dt><dd>{SCHEDULE[lib.config.scanSchedule] ?? lib.config.scanSchedule}</dd></div>
          <div><dt>Next scan</dt><dd title={next.detail || undefined}>{next.label}</dd></div>
          <div><dt>Last scan</dt><dd title={lastAt(entry) ? stamp(lastAt(entry)) : undefined}>{lastAt(entry) ? ago(lastAt(entry), now) : "Never"}</dd></div>
          <div><dt>Watcher</dt><dd><Chip label={w.label} tone={chipTone(w.tone)} title={w.detail || undefined} /></dd></div>
        </dl>
        {#if entry.watcher.state === "FAILED" && entry.watcher.error}<p class="error"><WarningCircle size={14} />{entry.watcher.error}</p>{/if}
        {#if entry.scan.state === "FAILED" && entry.scan.error}<p class="error"><WarningCircle size={14} />Scan failed {ago(entry.scan.finishedAt)}: {entry.scan.error}</p>{/if}

        <div class="runs">
          {#if entry.activeScan}
            <div class="run live">
              <p class="eyebrow">Running now</p>
              <p class="counts tabular"><strong>{entry.activeScan.added}</strong> added so far · <strong class:warn-text={entry.activeScan.failures}>{entry.activeScan.failures}</strong> failed</p>
            </div>
          {/if}
          {#if entry.lastScan}
            {@const r = entry.lastScan}
            <div class="run">
              <p class="eyebrow">Last completed run</p>
              <p class="counts tabular"><strong>{r.added}</strong> added · <strong>{r.updated}</strong> updated · <strong>{r.removed}</strong> removed · <strong class:warn-text={r.failures}>{r.failures}</strong> failed</p>
              <p class="faint small">{stamp(r.finishedAt)}{#if r.startedAt && r.finishedAt}{` · took ${timecode(Date.parse(r.finishedAt) - Date.parse(r.startedAt))}`}{/if}</p>
            </div>
          {/if}
        </div>

        <div class="sub-head"><h3>Folders</h3></div>
        <div class="dtable-wrap">
          <table class="dtable cards">
            <tbody>
              {#each entry.roots as root, rootIndex (`${root.path}\0${rootIndex}`)}
                <tr>
                  <td class="mono wrap span-all">{root.path}</td>
                  <td class="num span-all">
                    {#if root.readable}<Chip label="Readable" tone="success" />
                    {:else if root.exists}<Chip label={root.isDir ? "Unreadable" : "Not a folder"} tone="danger" title={root.error ?? undefined} />
                    {:else}<Chip label="Missing" tone="danger" title={root.error ?? undefined} />{/if}
                  </td>
                </tr>
                {#if root.error && !root.readable}<tr class="note"><td colspan="2" class="error-cell span-all">{root.error}</td></tr>{/if}
              {/each}
            </tbody>
          </table>
        </div>

        {#if entry.failureCount}
          <div class="sub-head">
            <h3>Files that failed</h3><small>{entry.failureCount} since the server started</small>
            <span class="spacer"></span>
            <button class="btn ghost sm" aria-expanded={!!expanded[lib.id]} onclick={() => (expanded[lib.id] = !expanded[lib.id])}>{expanded[lib.id] ? "Hide" : "Show"}</button>
          </div>
          {#if expanded[lib.id]}
            <ul class="failures">
              {#each entry.recentFailures as failed, failIndex (`${failed.at}\0${failed.path}\0${failed.stage}\0${failIndex}`)}
                <li>
                  <span class="mono path">{failed.path}</span>
                  <small><strong>{failed.stage.replace(/^scan: /, "")}</strong>{failed.error ? ` — ${failed.error}` : ""} · {ago(failed.at)}</small>
                </li>
              {/each}
            </ul>
          {/if}
        {/if}
      </article>
    {/each}

    {#if search}
      <section class="panel dense">
        <header class="panel-head">
          <span class="panel-icon"><MagnifyingGlass size={18} /></span>
          <div><h2>Search index</h2><p>{#if search.remoteHost}Vector embeddings for hybrid search, computed by the API at {search.remoteHost}.{:else}Vector embeddings for hybrid search, computed on this server while it's idle.{/if}</p></div>
          <span class="spacer"></span>
          {#if !search.namespace}<Chip label="No embedder" tone="warning" />
          {:else if search.pendingWorks}<Chip label="Backfilling" tone="progress" />
          {:else}<Chip label="Up to date" tone="success" />{/if}
        </header>
        {#if search.namespace}
          <dl class="kv">
            {#if search.remoteHost}
              <div><dt>Endpoint</dt><dd class="mono">{search.remoteHost}</dd></div>
            {:else}
              <div><dt>Plugin</dt><dd class="mono">{search.embedderPlugins[0] ?? "—"}</dd></div>
              <div><dt>Running on</dt><dd class="mono">{search.inferenceDevice ?? "Not loaded yet"}</dd></div>
            {/if}
            <div><dt>Model</dt><dd class="mono">{search.modelId ?? "—"}</dd></div>
            <div><dt>Namespace</dt><dd class="mono">{search.namespace}</dd></div>
            <div><dt>Dimensions</dt><dd>{search.dimensions ?? "—"}</dd></div>
            <div><dt>Waiting for vectors</dt><dd class:warn-text={search.pendingWorks}>{search.pendingWorks}{search.pendingIsLowerBound ? "+" : ""} titles</dd></div>
          </dl>
        {:else}
          <p class="empty-note">Search falls back to lexical matching. Install an embedder plugin or use an embeddings API to enable vector and hybrid search.</p>
        {/if}
        <EmbeddingSettings onchange={() => indexing.refresh()} {navigate} />
      </section>
    {/if}
  </div>
{/if}

<style>
  .tall { height: 260px; }
  .tasks { display: grid; gap: 10px; grid-template-columns: repeat(auto-fill, minmax(min(100%, 280px), 1fr)); }
  .task { display: grid; gap: 6px; align-content: start; padding: 12px 14px; border-radius: var(--r); background: rgb(255 255 255 / 0.025); border: 1px solid var(--line); min-width: 0; }
  .task.running { border-color: rgb(212 255 90 / 0.25); }
  .task-head { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 6px 8px; }
  .task-head strong { font-weight: 600; }
  .step { font-size: 0.88rem; color: var(--text-2); }
  .now { font-size: 0.84rem; color: var(--text-2); overflow-wrap: anywhere; }
  .now a { color: var(--text); }
  .now a:hover { text-decoration: underline; text-underline-offset: 3px; }
  .held { display: flex; align-items: flex-start; gap: 6px; font-size: 0.8rem; color: var(--warning); }
  .held :global(svg) { flex: none; margin-top: 2px; }
  .lib { position: relative; overflow: hidden; display: grid; gap: 4px; }
  .lib.running { border-color: rgb(212 255 90 / 0.25); }
  .scanbar { position: absolute; inset: 0 0 auto; height: 2px; overflow: hidden; }
  .scanbar span { position: absolute; inset: 0; width: 40%; background: linear-gradient(90deg, transparent, var(--accent), transparent); animation: sweep 1.4s var(--ease-in-out) infinite; }
  @keyframes sweep { from { transform: translateX(-100%); } to { transform: translateX(250%); } }
  .title { min-width: 0; }
  .title h2 a:hover { text-decoration: underline; text-underline-offset: 3px; }
  .panel-head { flex-wrap: wrap; }
  .error { display: flex; align-items: flex-start; gap: 8px; color: var(--danger); font-size: 0.84rem; margin-top: 10px; overflow-wrap: anywhere; }
  .error :global(svg) { margin-top: 3px; flex: none; }
  .runs { display: grid; gap: 12px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 280px), 1fr)); margin-top: 16px; }
  .run { padding: 12px 14px; border-radius: var(--r); background: rgb(255 255 255 / 0.025); border: 1px solid var(--line); }
  .run.live { border-color: rgb(212 255 90 / 0.25); background: var(--accent-soft); }
  .counts { margin-top: 4px; font-size: 0.88rem; color: var(--text-2); }
  .counts strong { color: var(--text); }
  .small { font-size: 0.78rem; margin-top: 2px; }
  .warn-text { color: var(--warning) !important; }
  .note td { border-top: 0; padding-top: 0; }
  @media (max-width: 560px) { .dtable.cards tr { gap: 6px; padding-block: 10px; } .dtable.cards tr.note { border-top: 0; padding-top: 0; } }
  .error-cell { color: var(--danger); font-size: 0.8rem; }
  .failures { display: grid; gap: 8px; max-height: 320px; overflow-y: auto; }
  .failures li { display: grid; gap: 2px; padding: 8px 10px; border-radius: var(--r-s); background: rgb(255 255 255 / 0.025); }
  .failures .path { font-size: 0.78rem; overflow-wrap: anywhere; }
  .failures small { color: var(--text-3); font-size: 0.78rem; }
  .failures small strong { color: var(--warning); font-weight: 600; }
</style>
