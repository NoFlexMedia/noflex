<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Users from "phosphor-svelte/lib/Users";
  import { OpenProblemReportStore, ReportProblemStore, ReportWorkStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { CATEGORIES, capturedLine, episodePlace, reportDialog } from "$lib/reports.svelte.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";

  // Mounted once by the layout, and by the player with `portal` for what's
  // reported from it; `reportDialog` says what it's about.
  let { portal = undefined } = $props();
  let target = $derived(reportDialog.target);
  let shown = $derived(reportDialog.open && !!target?.player === !!portal);
  let work = $derived(target?.work);
  let category = $state("");
  let description = $state("");
  let saving = $state(false);
  /** The open report this one would join, for the chosen category; undefined while asking. */
  let existing = $state(null);

  /** The work as the dialog names it: a card or the player may not carry an episode's series. */
  let described = $state(null);

  // Each opening starts over.
  $effect(() => {
    if (!shown) return;
    const opened = target;
    category = "";
    description = "";
    existing = null;
    described = null;
    if (opened?.work?.id) request(new ReportWorkStore(), { id: opened.work.id }).then((data) => { if (reportDialog.target === opened) described = data.work; }, () => {});
  });

  // Whether someone already reported this, asked as soon as a category is picked.
  $effect(() => {
    if (!shown || !work?.id || !category) { existing = null; return; }
    const asked = { work: work.id, category };
    existing = undefined;
    let stale = false;
    request(new OpenProblemReportStore(), asked).then(
      (data) => { if (!stale) existing = data.openProblemReport; },
      () => { if (!stale) existing = null; },
    );
    return () => { stale = true; };
  });

  let heading = $derived.by(() => {
    const named = described ?? work;
    if (!named) return "";
    if (named.kind === "EPISODE") return [named.seriesTitle, episodePlace(named), named.title].filter(Boolean).join(" · ");
    return named.year ? `${named.title} (${named.year})` : named.title;
  });
  let captured = $derived(capturedLine(target?.playback, [target?.version]));
  let joining = $derived(!!existing);

  async function submit(event) {
    event.preventDefault();
    if (!category || saving) return;
    const playback = target.playback ? {
      positionMs: target.playback.positionMs != null ? Math.round(target.playback.positionMs) : null,
      audio: target.playback.audio ?? null,
      subtitles: target.playback.subtitles ?? null,
      plan: target.playback.plan ?? null,
      reasons: target.playback.reasons ?? [],
    } : null;
    const input = {
      workId: work.id,
      editionId: target.editionId ?? null,
      mediaFileId: target.mediaFileId ?? null,
      category,
      description: description.trim() || null,
      playback,
    };
    saving = true;
    const result = await attempt(() => request(new ReportProblemStore(), { input }));
    saving = false;
    if (!result) return;
    reportDialog.open = false;
    toast(result.reportProblem.joined ? "Added to the report. You’ll hear when it’s sorted." : "Reported. You’ll hear when an administrator looks at it.", "success");
  }
</script>

<Dialog open={shown} onclose={() => (reportDialog.open = false)} title="Report a problem" description={heading} width={520} {portal}>
  {#if work}
    <form id="report-form" class="stack" onsubmit={submit}>
      {#if captured}<p class="captured">{captured}</p>{/if}
      <fieldset>
        <legend>What’s wrong?</legend>
        <div class="choices">
          {#each CATEGORIES as choice (choice.value)}
            <label class="choice" class:on={category === choice.value}>
              <input type="radio" name="category" value={choice.value} bind:group={category} />
              <strong>{choice.label}</strong>
              <small>{choice.hint}</small>
            </label>
          {/each}
        </div>
      </fieldset>
      {#if existing}
        <div class="joined" role="status">
          <Users size={18} />
          <p>
            {#if existing.mine || existing.following}You’ve reported this already. Add what you’re seeing now?{:else}Someone already reported this. Add what you’re seeing?{/if}
            {#if existing.description && !existing.mine}<small>“{existing.description}”</small>{/if}
          </p>
        </div>
      {/if}
      <label class="field">{joining ? "What you’re seeing" : "Anything to add"}<textarea bind:value={description} rows="3" maxlength="2000" placeholder={joining ? "Optional, but it helps" : "Optional: when it happens, what you see"}></textarea></label>
    </form>
  {/if}
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (reportDialog.open = false)}>Cancel</button>
    <button class="btn primary" form="report-form" disabled={!category || saving || existing === undefined}>{#if saving}<span class="spinner sm"></span>{/if}{joining ? "Add to report" : "Report"}</button>
  {/snippet}
</Dialog>

<style>
  .captured { color: var(--text-3); font-size: 0.84rem; font-variant-numeric: tabular-nums; }
  fieldset { display: grid; gap: 10px; border: 0; padding: 0; margin: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 10px; font-size: 0.84rem; font-weight: 550; color: var(--text-2); }
  .choices { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
  @media (max-width: 480px) { .choices { grid-template-columns: 1fr; } }
  .choice { position: relative; display: grid; gap: 2px; padding: 10px 12px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); cursor: pointer; transition: background var(--t-fast), border-color var(--t-fast), scale var(--t-release) var(--ease-spring); }
  .choice:hover { background: var(--surface-2); border-color: var(--line-strong); }
  .choice:active { scale: var(--press); transition-duration: var(--t-press); }
  .choice.on { background: var(--accent-soft); border-color: rgb(212 255 90 / 0.5); }
  .choice:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 2px; }
  .choice input { position: absolute; opacity: 0; pointer-events: none; }
  .choice strong { font-size: 0.9rem; font-weight: 600; }
  .choice.on strong { color: var(--accent); }
  .choice small { color: var(--text-3); font-size: 0.78rem; line-height: 1.3; }
  .joined { display: flex; gap: 10px; align-items: flex-start; padding: 12px 14px; border-radius: var(--r); background: var(--surface-2); color: var(--text); font-size: 0.88rem; animation: fade-up var(--t) var(--ease-out); }
  .joined :global(svg) { flex: none; margin-top: 1px; color: var(--accent); }
  .joined p { display: grid; gap: 4px; }
  .joined small { color: var(--text-3); font-size: 0.82rem; }
</style>
