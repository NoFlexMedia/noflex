<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CaretUpDown from "phosphor-svelte/lib/CaretUpDown";
  import Plus from "phosphor-svelte/lib/Plus";
  import ShieldCheck from "phosphor-svelte/lib/ShieldCheck";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { failure, refetch } from "$lib/graphql.js";
  import { openCount } from "$lib/reports.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { remaining } from "$lib/setup.svelte.js";
  import State from "$components/State.svelte";
  import AccelerationTab from "$components/admin/AccelerationTab.svelte";
  import ActivityTab from "$components/admin/ActivityTab.svelte";
  import AdminNav, { SECTIONS, sectionOf } from "$components/admin/AdminNav.svelte";
  import IndexingTab from "$components/admin/IndexingTab.svelte";
  import LibrariesTab from "$components/admin/LibrariesTab.svelte";
  import LogsTab from "$components/admin/LogsTab.svelte";
  import OverviewTab from "$components/admin/OverviewTab.svelte";
  import PhotosTab from "$components/admin/PhotosTab.svelte";
  import PlaybackTab from "$components/admin/PlaybackTab.svelte";
  import PluginsTab from "$components/admin/PluginsTab.svelte";
  import ReportsTab from "$components/admin/ReportsTab.svelte";
  import RequestsTab from "$components/admin/RequestsTab.svelte";
  import ResourcesTab from "$components/admin/ResourcesTab.svelte";
  import ServerTab from "$components/admin/ServerTab.svelte";
  import TranscodingTab from "$components/admin/TranscodingTab.svelte";
  import UsersTab from "$components/admin/UsersTab.svelte";
  import "$components/admin/status/diag.css";
  import Dialog from "$components/ui/Dialog.svelte";

  let asked = $derived(page.url.searchParams.get("tab") ?? "");
  let tab = $derived(SECTIONS.some((item) => item.value === asked) ? asked : "overview");
  let section = $derived(sectionOf(tab));

  let { data: route } = $props();
  let admin = $derived(route.admin);
  let data = $derived($admin.data);
  let creating = $state({ library: false, user: false });
  // Open problem reports, pushed as they change, for the section's badge.
  const reports = openCount();
  $effect(() => { if (app.viewer.isAdmin) return reports.start(); });

  let counts = $derived({
    libraries: { count: data?.libraries.length ?? 0 },
    users: { count: data?.users.length ?? 0 },
    plugins: { count: data?.plugins.length ?? 0 },
    reports: { count: reports.data?.openProblemReportCount ?? 0, label: `${reports.data?.openProblemReportCount} open`, alert: true },
  });
  let guide = $derived(remaining(app.setup));
  let picking = $state(false);

  function setTab(next) {
    goto(next === "overview" ? "?" : `?tab=${next}`, { replaceState: true, noScroll: true, keepFocus: true });
  }
</script>

<svelte:head><title>{section.label} · Administration · NoFlex</title></svelte:head>

<div class="page">
  {#if !app.viewer.isAdmin}
    <header class="page-head"><div><p class="eyebrow">Server</p><h1>Administration</h1></div></header>
    <State icon={ShieldCheck} title="Administrators only" message="This area manages the whole server. Ask an administrator if you need something changed."><a class="btn sm" href="/">Go home</a></State>
  {:else}
    <div class="admin">
      <aside class="side">
        <div class="who">
          <p class="eyebrow">Administration</p>
          {#if app.server}<p class="server">{app.server.name}<span class="faint"> · v{app.server.version}</span></p>{/if}
        </div>
        <AdminNav value={tab} {counts} {guide} />
      </aside>

      <section class="content" aria-labelledby="section-title">
        <header class="section-top">
          <button class="picker" onclick={() => (picking = true)} aria-haspopup="dialog">
            {#if section.icon}{@const Glyph = section.icon}<Glyph size={18} />{/if}
            <span>Administration</span><CaretUpDown size={14} />
          </button>
          <div class="titles">
            {#key tab}
              <h1 id="section-title" class="fade-up">{section.label}</h1>
              <p class="fade-up">{section.about}</p>
            {/key}
          </div>
          <div class="actions">
            {#if tab === "libraries"}<button class="btn primary" onclick={() => (creating.library = true)}><Plus size={16} />New library</button>{/if}
            {#if tab === "users"}<button class="btn primary" onclick={() => (creating.user = true)}><Plus size={16} />New user</button>{/if}
          </div>
        </header>

        {#if guide && tab === "overview" && app.setup.seen.length}
          <a class="resume" href="/welcome">
            <span><strong>Finish setting up</strong><small>{guide} {guide === 1 ? "step" : "steps"} of the setup guide left, each a minute or two.</small></span>
            <span class="go">Continue</span>
          </a>
        {/if}

        {#if failure($admin) && !data}
          <div class="panel-body"><State kind="error" title="Couldn’t read the server’s state" message={failure($admin)} action={() => refetch(admin)} /></div>
        {:else}
          {#key tab}
            <div class="panel-body">
              {#if tab === "overview"}<OverviewTab {admin} navigate={setTab} />
              {:else if tab === "activity"}<ActivityTab {admin} />
              {:else if tab === "playback"}<PlaybackTab />
              {:else if tab === "indexing"}<IndexingTab navigate={setTab} />
              {:else if tab === "transcoding"}<TranscodingTab />
              {:else if tab === "acceleration"}<AccelerationTab />
              {:else if tab === "resources"}<ResourcesTab />
              {:else if tab === "logs"}<LogsTab />
              {:else if tab === "server"}<ServerTab />
              {:else if tab === "libraries"}<LibrariesTab {admin} bind:creating={creating.library} />
              {:else if tab === "users"}<UsersTab {admin} bind:creating={creating.user} />
              {:else if tab === "plugins"}<PluginsTab {admin} />
              {:else if tab === "requests"}<RequestsTab {admin} navigate={setTab} />
              {:else if tab === "reports"}<ReportsTab {admin} />
              {:else if tab === "photos"}<PhotosTab />
              {/if}
            </div>
          {/key}
        {/if}
      </section>
    </div>

    <Dialog bind:open={picking} title="Administration" variant="bottom" width={420}>
      <AdminNav value={tab} {counts} {guide} onpick={() => (picking = false)} />
    </Dialog>
  {/if}
</div>

<style>
  .admin { display: grid; grid-template-columns: 228px minmax(0, 1fr); gap: clamp(24px, 3vw, 48px); align-items: start; }
  .side { position: sticky; top: calc(var(--topbar-h) + 16px); display: grid; gap: 22px; max-height: calc(100dvh - var(--topbar-h) - 32px); overflow-y: auto; scrollbar-width: none; padding-bottom: 16px; }
  .who { padding: 0 12px; }
  .server { margin-top: 4px; font-size: 0.86rem; font-weight: 600; color: var(--text-2); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .content { min-width: 0; }
  .section-top { display: flex; flex-wrap: wrap; align-items: flex-end; gap: 12px 24px; margin-bottom: 6px; }
  .titles { flex: 1; min-width: 240px; display: grid; }
  .titles h1 { font-size: clamp(1.8rem, 2.8vw, 2.4rem); letter-spacing: -0.035em; }
  .titles p { margin-top: 6px; color: var(--text-2); }
  .actions { display: flex; gap: 10px; }
  .picker { display: none; }
  .resume { display: flex; align-items: center; gap: 16px; margin-top: 22px; padding: 14px 18px; border-radius: var(--r-l); border: 1px solid rgb(212 255 90 / 0.25); background: rgb(212 255 90 / 0.05); transition: border-color var(--t), transform var(--t-release) var(--ease-spring); animation: fade-up var(--t-slow) var(--ease-out); }
  .resume:hover { border-color: rgb(212 255 90 / 0.5); transform: translateY(-1px); }
  .resume > span:first-child { display: grid; gap: 2px; flex: 1; }
  .resume strong { font-weight: 650; }
  .resume small { color: var(--text-2); font-size: 0.86rem; }
  .go { color: var(--accent); font-weight: 650; font-size: 0.9rem; }
  .content :global(.panel-body) { margin-top: 26px; animation: fade-up 360ms var(--ease-out); outline: none; }
  @media (max-width: 1023px) {
    .admin { grid-template-columns: 1fr; }
    .side { display: none; }
    /* On narrow screens the sections open from a sheet named by the current one. */
    .picker { display: inline-flex; align-items: center; gap: 8px; flex-basis: 100%; justify-content: flex-start; width: max-content; height: 34px; padding: 0 12px; margin-bottom: 4px; border-radius: var(--r-s); border: 1px solid var(--line-strong); color: var(--text-2); font-size: 0.84rem; font-weight: 600; transition: background var(--t-fast), color var(--t-fast); }
    .picker:hover { background: var(--surface-2); color: var(--text); }
    .picker :global(svg:first-child) { color: var(--accent); }
  }
</style>
