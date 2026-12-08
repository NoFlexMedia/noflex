<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import ChatCircleText from "phosphor-svelte/lib/ChatCircleText";
  import Flag from "phosphor-svelte/lib/Flag";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { ProblemReportStore } from "$houdini";
  import { failure, fetchQuery } from "$lib/graphql.js";
  import { categoryLabel } from "$lib/reports.svelte.js";
  import { ago } from "$components/account/relative.js";
  import State from "$components/State.svelte";
  import ReportDetail from "./ReportDetail.svelte";

  /**
   * Reports beside the one open (`?report=`), or leading to it on a phone.
   * `reports` are the list's; one opened from elsewhere (a notification) is
   * read on its own.
   */
  let { reports, loading = false, error = "", admin = false, libraries = [], empty, more = null } = $props();

  let chosen = $derived(page.url.searchParams.get("report"));
  const single = new ProblemReportStore();
  let listed = $derived(reports.find((report) => report.id === chosen));
  $effect(() => { if (chosen && !listed) fetchQuery(single, { id: chosen }); });
  let shown = $derived(listed ?? ($single.data?.problemReport?.id === chosen ? $single.data.problemReport : null));

  function choose(id) {
    const params = new URLSearchParams(page.url.searchParams);
    if (id) params.set("report", id); else params.delete("report");
    goto(`?${params}`, { replaceState: !id || !!chosen, noScroll: true, keepFocus: true });
  }

  const lastLine = (report) => report.thread.at(-1);
</script>

<div class="split" class:showing={!!chosen}>
  <div class="list">
    {#if loading && !reports.length}
      <ul aria-busy="true">{#each Array(4) as _}<li class="skel"><span class="skeleton l1"></span><span class="skeleton l2"></span></li>{/each}</ul>
    {:else if error && !reports.length}
      <State kind="error" title="Reports didn’t load" message={error} />
    {:else if !reports.length}
      <div class="panel empty-panel">{@render empty()}</div>
    {:else}
      <ul class="stagger">
        {#each reports as report, index (report.id)}
          {@const last = lastLine(report)}
          <li style:--i={index % 20}>
            <button class="row" class:on={report.id === chosen} aria-current={report.id === chosen ? "true" : undefined} onclick={() => choose(report.id)}>
              <span class="glyph" class:open={report.status === "OPEN"}><Flag size={15} weight={report.status === "OPEN" ? "fill" : "regular"} /></span>
              <span class="what">
                <strong>{report.title}</strong>
                <small>{[categoryLabel(report.category), admin ? report.reportedBy?.name : null, report.alsoReportedBy ? `+${report.alsoReportedBy}` : null, ago(report.updatedAt)].filter(Boolean).join(" · ")}</small>
                {#if last?.body}<span class="last">{#if last.action === "COMMENTED"}<ChatCircleText size={13} />{/if}{last.body}</span>{/if}
              </span>
              {#if report.fileChanged && report.status === "OPEN"}<span class="dot warn" title="The file has changed since"></span>{/if}
            </button>
          </li>
        {/each}
      </ul>
      {#if more}{@render more()}{/if}
    {/if}
  </div>

  <div class="pane">
    {#if chosen}
      <button class="btn ghost sm back" onclick={() => choose(null)}><ArrowLeft size={14} />All reports</button>
      {#if shown}
        {#key shown.id}<div class="open-detail"><ReportDetail report={shown} {admin} {libraries} /></div>{/key}
      {:else if failure($single)}
        <State kind="error" title="This report didn’t load" message={failure($single)} />
      {:else if $single.fetching}
        <div class="skel-detail" aria-busy="true"><span class="skeleton l1"></span><span class="skeleton l2"></span><span class="skeleton l3"></span></div>
      {:else}
        <State icon={Flag} title="This report isn’t here" message="It may have gone with its title, or isn’t yours to see." />
      {/if}
    {:else}
      <div class="placeholder"><Flag size={22} /><p>Pick a report to see what was captured and its conversation.</p></div>
    {/if}
  </div>
</div>

<style>
  .split { display: grid; grid-template-columns: minmax(280px, 380px) minmax(0, 1fr); gap: 28px; align-items: start; }
  .list ul { display: grid; gap: 4px; }
  .row { display: flex; align-items: flex-start; gap: 12px; width: 100%; padding: 12px; border-radius: var(--r); text-align: left; color: var(--text-2); transition: background var(--t-fast); }
  .row:hover, .row:focus-visible { background: var(--surface-2); color: var(--text); }
  .row.on { background: var(--surface-3); color: var(--text); }
  .glyph { display: grid; place-items: center; width: 30px; height: 30px; border-radius: 9px; background: var(--surface-2); color: var(--text-3); flex: none; }
  .glyph.open { color: var(--warning); }
  .what { flex: 1; display: grid; gap: 3px; min-width: 0; }
  .what strong { color: var(--text); font-size: 0.92rem; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .what small { color: var(--text-3); font-size: 0.8rem; }
  .last { display: flex; gap: 5px; align-items: center; color: var(--text-2); font-size: 0.82rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .last :global(svg) { flex: none; }
  .row .dot { margin-top: 8px; }
  .pane { position: sticky; top: calc(var(--topbar-h) + 16px); min-width: 0; }
  .back { display: none; margin-bottom: 12px; }
  .open-detail { animation: fade-up 300ms var(--ease-out); }
  .placeholder { display: grid; justify-items: center; gap: 10px; padding: 60px 20px; color: var(--text-3); text-align: center; font-size: 0.9rem; border: 1px dashed var(--line); border-radius: var(--r-l); }
  .skel { display: grid; gap: 8px; padding: 12px; }
  .skel .l1 { height: 14px; width: 70%; border-radius: 5px; }
  .skel .l2 { height: 11px; width: 45%; border-radius: 5px; }
  .skel-detail { display: grid; gap: 12px; }
  .skel-detail .l1 { height: 26px; width: 50%; border-radius: 7px; }
  .skel-detail .l2 { height: 14px; width: 35%; border-radius: 5px; }
  .skel-detail .l3 { height: 140px; border-radius: var(--r); }
  /* A phone shows the list or the report open, with a way back. */
  @media (max-width: 899px) {
    .split { grid-template-columns: minmax(0, 1fr); }
    .split.showing .list, .split:not(.showing) .pane { display: none; }
    .pane { position: static; }
    .back { display: inline-flex; }
  }
</style>
