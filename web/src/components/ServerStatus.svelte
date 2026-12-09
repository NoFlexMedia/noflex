<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { graphql } from "$houdini";
  import { STEP_LABEL, stepProgress, TASK_LABEL, workLabel, working } from "$lib/backgroundTasks.js";
  import { LiveQuery } from "$lib/liveQuery.svelte.js";
  import { servers } from "$lib/servers.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";

  graphql(`
    fragment ServerActivityFields on ServerActivity {
      databaseHealthy
      pluginsPaused
      scans { libraryId libraryName run { added updated removed } }
      streams { id viewer title transcoding }
      optimizing { running queued progress }
      tasks {
        kind
        run { step stepDone stepTotal done waitingSince waitingFor work { id kind title year indexNumber indexEnd parentIndex seriesTitle } }
      }
    }
  `);
  // The server pushes changes; the query is the fallback while its socket is down.
  const activity = new LiveQuery(
    graphql(`query ServerActivity @cache(policy: NetworkOnly) { serverActivity { ...ServerActivityFields } }`),
    [graphql(`subscription ServerActivityUpdates { serverActivity { ...ServerActivityFields } }`)],
    5000,
  );

  let admin = $derived(!!app.viewer?.isAdmin);
  // Requests follow the active linked server, and this row describes our own.
  let watching = $derived(admin && !servers.active);

  $effect(() => {
    if (!watching) return;
    return activity.start();
  });

  const count = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
  const watcher = (stream) => [stream.viewer, stream.title ?? "Unknown title"].join(" · ");

  let unreachable = $derived(watching && !!activity.error);
  let status = $derived(watching && !unreachable ? activity.data?.serverActivity : null);
  let streams = $derived(status?.streams ?? []);
  // By the job, not the route: a stream outlives ffmpeg once the output is finished.
  let transcoding = $derived(streams.filter((stream) => stream.transcoding));
  let playing = $derived(streams.filter((stream) => !stream.transcoding));
  let scanning = $derived(status?.scans ?? []);
  let optimizing = $derived(status?.optimizing);
  let tasks = $derived((status?.tasks ?? []).filter(working));

  const WAITING_FOR = {
    SCAN: "waiting for the scan to finish",
    TURN: "waiting its turn",
    HOST: "waiting for the host to quiet down",
  };

  function taskDetail(task) {
    const run = task.run;
    const doing = [STEP_LABEL[run.step], stepProgress(run)].filter(Boolean).join(" · ");
    if (run.waitingSince) return `${doing || TASK_LABEL[task.kind]} · ${WAITING_FOR[run.waitingFor] ?? WAITING_FOR.HOST}`;
    return [doing, workLabel(run.work)].filter(Boolean).join(" · ") || TASK_LABEL[task.kind];
  }

  function scanDetail(rows) {
    const run = rows.length === 1 ? rows[0].run : null;
    return run ? `${run.added} added · ${run.updated} updated · ${run.removed} removed` : "Looking for changes";
  }

  // Outermost last: each entry takes the next ring out from the dot.
  let rings = $derived([
    scanning.length && {
      kind: "scan",
      short: "Scanning",
      title: scanning.length === 1 ? `Scanning ${scanning[0].libraryName}` : `Scanning ${count(scanning.length, "library", "libraries")}`,
      detail: scanDetail(scanning),
      href: "/admin?tab=indexing",
    },
    transcoding.length && {
      kind: "transcode",
      short: `${transcoding.length} transcoding`,
      title: `${count(transcoding.length, "stream")} transcoding`,
      detail: transcoding.map(watcher).join(", "),
      href: "/admin?tab=playback",
    },
    playing.length && {
      kind: "playing",
      short: `${playing.length} playing`,
      title: `${count(playing.length, "stream")} playing`,
      detail: playing.map(watcher).join(", "),
      href: "/admin?tab=playback",
    },
    tasks.length && {
      kind: "work",
      short: "Working",
      title: tasks.length === 1 ? TASK_LABEL[tasks[0].kind] ?? "Background work" : `${count(tasks.length, "background task")}`,
      detail: tasks.length === 1 ? taskDetail(tasks[0]) : tasks.map((task) => STEP_LABEL[task.run.step] ?? TASK_LABEL[task.kind]).join(", "),
      href: "/admin?tab=indexing",
    },
    optimizing?.running && {
      kind: "optimize",
      short: "Optimizing",
      title: `Optimizing ${count(optimizing.running, "version")}`,
      detail: optimizing.queued ? `${optimizing.queued} more queued` : "Nothing else queued",
      progress: optimizing.progress,
      href: "/admin?tab=transcoding",
    },
  ].filter(Boolean));

  let problems = $derived([
    unreachable && { id: "unreachable", kind: "bad", title: "Can’t reach the server", detail: "Status will return when it answers.", short: "Can’t reach the server" },
    status?.databaseHealthy === false && { id: "db", kind: "bad", title: "The database is unhealthy", detail: "See the server tab for details.", short: "Database unhealthy", href: "/admin?tab=server" },
    status?.pluginsPaused > 0 && { id: "plugins", kind: "warn", title: `${count(status.pluginsPaused, "plugin")} paused after failures`, detail: "See the plugins tab for details.", short: "Plugin trouble", href: "/admin?tab=plugins" },
  ].filter(Boolean));

  let name = $derived(app.server?.name ?? "NoFlex");
  let version = $derived(`v${app.server?.version}`);
  let summary = $derived(problems[0]?.short ?? (rings.map((ring) => ring.short).join(" · ") || `${version} · ${app.server?.backend}`));
  let described = $derived(`${name}: ${[...problems, ...rings].map((entry) => entry.title).join(", ") || "idle"}`);
</script>

{#snippet row()}
  <span class="pulse" class:busy={rings.length > 0}>
    {#each rings as ring, index (ring.kind)}
      <span class="ring {ring.kind}" style:--slot={index} style:--progress={ring.progress ?? 0}></span>
    {/each}
    <span class="dot" class:on={!problems.length} class:warn={problems[0]?.kind === "warn"} class:bad={problems[0]?.kind === "bad"}></span>
  </span>
  <span class="label"><strong>{name}</strong><small>{summary}</small></span>
{/snippet}

{#snippet entry(item)}
  <span class="entry">
    <span class="swatch {item.kind}"></span>
    <span class="entry-text"><strong>{item.title}</strong><small>{item.detail}</small></span>
  </span>
{/snippet}

{#if admin}
  <Menu side="right" align="end" width={290}>
    {#snippet trigger(props)}
      <button {...props} type="button" class="server" title={described} aria-label="Server activity. {described}">{@render row()}</button>
    {/snippet}
    <div class="nf-menu-label">{name} · {version}</div>
    {#each [...problems, ...rings] as item (item.id ?? item.kind)}
      {#if item.href}
        <MenuItem href={item.href}>{@render entry(item)}</MenuItem>
      {:else}
        <div class="static">{@render entry(item)}</div>
      {/if}
    {:else}
      <p class="idle">Nothing is running right now.</p>
    {/each}
    <div class="nf-menu-sep"></div>
    <MenuItem href="/admin">Open administration</MenuItem>
  </Menu>
{:else}
  <div class="server" title="{name} · {version}">{@render row()}</div>
{/if}

<style>
  /* Centered on the rail's axis, with the text in line with the nav labels. */
  .server { display: flex; align-items: center; gap: 4px; width: 100%; min-height: 46px; padding: 4px 8px 4px calc((var(--rail-w) - 24px - 34px) / 2); border-radius: 11px; text-align: left; color: inherit; }
  button.server { transition: background var(--t) var(--ease-out); }
  button.server:hover, button.server[data-state="open"] { background: var(--surface-2); }
  .label { display: grid; flex: 1; min-width: 0; white-space: nowrap; transition: opacity 180ms var(--ease-out) 90ms; }
  :global(:root[data-sidebar="collapsed"]) .label { opacity: 0; transition-duration: 110ms; transition-delay: 0ms; }
  strong, small { display: block; overflow: hidden; text-overflow: ellipsis; }
  .label strong { font-size: 0.84rem; font-weight: 600; }
  .label small { font-size: 0.74rem; color: var(--text-3); }

  .pulse { position: relative; display: grid; place-items: center; flex: none; width: 34px; height: 34px; }
  /* The halo would run into the first ring. */
  .pulse.busy .dot { box-shadow: none; }

  .scan { --tone: var(--focus); }
  .transcode { --tone: var(--accent); }
  .playing { --tone: var(--success); }
  .optimize { --tone: var(--text-2); }
  .work { --tone: var(--text-3); }
  .warn { --tone: var(--warning); }
  .bad { --tone: var(--danger); }

  /* Each kind differs in shape and motion as well as color, so they stay apart without relying on hue. */
  .ring { --size: calc(16px + var(--slot) * 6px); position: absolute; top: calc(50% - var(--size) / 2); left: calc(50% - var(--size) / 2); width: var(--size); height: var(--size); border-radius: 50%; mask: radial-gradient(farthest-side, transparent calc(100% - 2px), #000 calc(100% - 1.5px)); animation: ring-in 320ms var(--ease-out); }
  .ring.scan { background: conic-gradient(var(--tone) 28%, color-mix(in srgb, var(--tone) 16%, transparent) 0); animation: ring-in 320ms var(--ease-out), orbit 1.8s linear infinite; }
  .ring.transcode { background: repeating-conic-gradient(var(--tone) 0 16%, transparent 16% 25%); animation: ring-in 320ms var(--ease-out), orbit 1.1s linear infinite; }
  .ring.playing { background: var(--tone); animation: ring-in 320ms var(--ease-out), breathe 2.4s var(--ease-in-out) infinite; }
  .ring.optimize { background: conic-gradient(var(--tone) calc(var(--progress) * 100%), color-mix(in srgb, var(--tone) 18%, transparent) 0); }
  .ring.work { background: repeating-conic-gradient(var(--tone) 0 3%, transparent 3% 12.5%); animation: ring-in 320ms var(--ease-out), orbit 6.6s linear infinite; }
  @keyframes ring-in { from { opacity: 0; scale: 0.7; } }
  @keyframes orbit { to { rotate: 360deg; } }
  @keyframes breathe { 50% { opacity: 0.45; } }

  .entry { display: flex; align-items: center; gap: 11px; padding-block: 7px; }
  .entry-text { display: grid; min-width: 0; }
  .entry strong { font-weight: 550; color: var(--text); }
  .swatch { flex: none; width: 12px; height: 12px; border: 2px solid var(--tone); border-radius: 50%; }
  .swatch.scan { border-right-color: transparent; border-bottom-color: transparent; }
  .swatch.transcode { border-style: dashed; }
  .swatch.work { border-style: dotted; }
  .static { padding: 0 11px; font-size: 0.9rem; color: var(--text-2); }
  .static small { color: var(--text-3); font-size: 0.78rem; }
  .idle { padding: 6px 11px 8px; font-size: 0.88rem; color: var(--text-3); }

  @media (prefers-reduced-motion: reduce) {
    .label { transition: none; }
    .ring, .ring.scan, .ring.transcode, .ring.playing, .ring.work { animation: none; }
  }
</style>
