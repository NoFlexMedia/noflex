<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import CaretDown from "phosphor-svelte/lib/CaretDown";
  import Check from "phosphor-svelte/lib/Check";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import Copy from "phosphor-svelte/lib/Copy";
  import { untrack } from "svelte";
  import { AdminLogsAddedStore, AdminLogsStore } from "$houdini";
  import { failure, fetchQuery, nextPage, refetch } from "$lib/graphql.js";
  import { Tail } from "$lib/tail.svelte.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Select from "$components/ui/Select.svelte";
  import { clock, stamp } from "./status/fmt.js";

  const logs = new AdminLogsStore();
  const tail = new Tail(new AdminLogsAddedStore(), "recentLogsAdded");

  let level = $state("WARN");
  let target = $state("");
  let contains = $state("");
  let follow = $state(true);
  let open = $state({});
  let loadingMore = $state(false);

  // Text filters settle before they refetch, so typing doesn't spam the server.
  let applied = $state({ target: "", contains: "" });
  $effect(() => {
    const next = { target: target.trim(), contains: contains.trim() };
    const timer = setTimeout(() => (applied = next), 300);
    return () => clearTimeout(timer);
  });

  let variables = $derived({ minLevel: level === "ALL" ? null : level, target: applied.target || null, contains: applied.contains || null });
  $effect(() => {
    const vars = variables;
    untrack(() => {
      tail.clear();
      fetchQuery(logs, vars);
    });
  });

  let page = $derived(($logs.data?.recentLogs.edges ?? []).map((edge) => edge.node));
  let entries = $derived(tail.merged(page));
  // A failing background task logs the same line every few seconds;
  // consecutive repeats fold into one row with a count.
  let rows = $derived.by(() => {
    const out = [];
    for (const node of entries) {
      const last = out.at(-1);
      if (last && last.node.level === node.level && last.node.target === node.target && last.node.message === node.message) {
        last.count += 1;
        last.oldest = node.at;
      } else {
        out.push({ node, count: 1, oldest: node.at });
      }
    }
    return out;
  });
  const ERROR_FIELDS = ["error", "err", "reason"];
  const errorOf = (node) => node.fields.find((field) => ERROR_FIELDS.includes(field.name))?.value ?? "";
  let hasMore = $derived($logs.pageInfo?.hasNextPage ?? false);
  // Without the socket, following refetches the first page instead, which
  // would drop older pages the admin loaded.
  let paged = $derived(page.length > 200);
  $effect(() => {
    if (!follow) return;
    const vars = variables;
    return untrack(() => tail.follow(vars, () => page[0]?.id ?? null, () => { if (!paged) refetch(logs); }, 5000));
  });

  async function more() {
    loadingMore = true;
    await attempt(() => nextPage(logs));
    loadingMore = false;
  }

  const LEVELS = [
    { value: "ALL", label: "All levels" },
    { value: "INFO", label: "Info and up" },
    { value: "WARN", label: "Warnings and errors" },
    { value: "ERROR", label: "Errors only" },
  ];
  const short = (t) => t.replace(/^noflex_/, "").replace(/::/g, "·");

  // Copied as the server's own log line, so a pasted entry reads the
  // same as one from the terminal or journal.
  function lineOf({ node, count, oldest }) {
    const parts = [node.at, node.level.padStart(5)];
    if (node.spans.length) parts.push(`${node.spans.join(":")}:`);
    parts.push(`${node.target}:`);
    if (node.message) parts.push(node.message);
    for (const field of node.fields) parts.push(`${field.name}=${field.value}`);
    if (count > 1) parts.push(`(repeated ${count} times since ${oldest})`);
    return parts.join(" ");
  }

  let copied = $state(null);
  async function copy(key, text) {
    try {
      await navigator.clipboard.writeText(text);
      copied = key;
      setTimeout(() => { if (copied === key) copied = null; }, 1600);
    } catch {
      toast("Couldn’t reach the clipboard — select the text and copy it instead", "error");
    }
  }

  // Clicking a row opens it, unless the click ended selecting its text.
  function toggle(event, id) {
    if (event.detail > 1 || !window.getSelection()?.isCollapsed) return;
    open[id] = !open[id];
  }
</script>

<div class="diag">
  <div class="toolbar">
    <div class="level"><Select bind:value={level} items={LEVELS} label="Minimum level" /></div>
    <input class="input search-input" type="search" placeholder="Module, e.g. noflex_scanner" bind:value={target} aria-label="Filter by module" spellcheck="false" />
    <input class="input search-input" type="search" placeholder="Search messages and fields" bind:value={contains} aria-label="Search log text" />
    <span class="spacer"></span>
    <label class="check" title="Show new entries as the server logs them"><input type="checkbox" bind:checked={follow} />Follow</label>
    <button class="btn ghost sm" onclick={() => copy("all", rows.map(lineOf).join("\n"))} disabled={!rows.length} title="Copy every entry shown, as log lines">{#if copied === "all"}<Check size={14} />{:else}<Copy size={14} />{/if}{copied === "all" ? "Copied" : "Copy all"}</button>
    <button class="icon-btn sm" aria-label="Refresh" onclick={() => refetch(logs)}><ArrowsClockwise size={16} /></button>
  </div>
  <p class="hint">The server keeps the last 2,000 events at info level and above, and its last 1,000 warnings and errors, in memory. They reset when it restarts.</p>

  {#if $logs.fetching && !$logs.data}
    <div class="panel dense">{#each Array(8) as _}<div class="skeleton line"></div>{/each}</div>
  {:else if failure($logs) && !$logs.data}
    <State kind="error" title="Couldn’t read the log" message={failure($logs)} action={() => refetch(logs)} />
  {:else if !entries.length}
    <div class="panel empty-panel"><State compact icon={CheckCircle} title="Nothing logged" message={level === "ALL" || level === "INFO" ? "No events match these filters." : "No warnings or errors since the server started."} /></div>
  {:else}
    <ol class="panel dense log" aria-busy={$logs.fetching}>
      {#each rows as row (row.node.id)}
        {@const { node, count, oldest } = row}
        {@const expandable = node.fields.length || node.spans.length}
        {@const error = errorOf(node)}
        <li class="entry {node.level.toLowerCase()}">
          <!-- The caret is the row's keyboard control; a click anywhere else is a shortcut for a pointer. -->
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <div class="row" class:expandable onclick={(event) => expandable && toggle(event, node.id)}>
            <time class="tabular" datetime={node.at} title={stamp(node.at)}>{clock(node.at)}</time>
            <span class="lvl">{node.level}</span>
            <span class="target mono" title={node.target}>{short(node.target)}</span>
            <span class="msg">
              {#if count > 1}<span class="repeat" title="Repeated {count} times since {stamp(oldest)}">×{count}</span>{/if}
              {node.message || node.fields.map((field) => `${field.name}=${field.value}`).join(" ")}
              {#if error && node.message}<span class="err-preview">{error}</span>{/if}
            </span>
            <span class="actions">
              <button class="icon-btn xs copy" class:done={copied === node.id} aria-label="Copy entry" title="Copy as a log line" onclick={(event) => { event.stopPropagation(); copy(node.id, lineOf(row)); }}>
                {#if copied === node.id}<Check size={14} />{:else}<Copy size={14} />{/if}
              </button>
              {#if expandable}
                <button class="icon-btn xs more" class:on={open[node.id]} aria-label={open[node.id] ? "Hide details" : "Show details"} aria-expanded={!!open[node.id]} onclick={(event) => { event.stopPropagation(); open[node.id] = !open[node.id]; }}><CaretDown size={14} /></button>
              {/if}
            </span>
          </div>
          {#if open[node.id]}
            <div class="detail">
              {#if node.spans.length}<p class="spans mono">{node.spans.join(" › ")}</p>{/if}
              {#if node.fields.length}
                <dl>{#each node.fields as field, i (`${field.name}\0${i}`)}<dt class="mono">{field.name}</dt><dd class="mono">{field.value}</dd>{/each}</dl>
              {/if}
            </div>
          {/if}
        </li>
      {/each}
    </ol>
    {#if hasMore}
      <div class="more-row"><button class="btn sm" onclick={more} disabled={loadingMore}>{#if loadingMore}<span class="spinner sm"></span>{/if}Load older</button></div>
    {/if}
  {/if}
</div>

<style>
  .toolbar { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .level { width: 210px; }
  .level :global(.nf-select) { min-height: 36px; border-radius: 999px; font-size: 0.86rem; }
  .hint { color: var(--text-3); font-size: 0.8rem; margin-top: -8px; }
  .skeleton.line { height: 18px; margin: 8px 0; border-radius: 6px; }
  .log { padding: 6px; display: grid; }
  .entry + .entry { border-top: 1px solid var(--line); }
  .row { display: grid; grid-template-columns: 8.4ch 6ch minmax(0, 13rem) minmax(0, 1fr) 56px; align-items: baseline; gap: 12px; width: 100%; padding: 7px 10px; border-radius: 8px; text-align: left; font-size: 0.84rem; color: var(--text-2); }
  .row.expandable { cursor: pointer; }
  .row:hover { background: var(--surface-2); }
  .actions { display: flex; justify-content: flex-end; gap: 2px; align-self: center; }
  .icon-btn.xs { width: 26px; height: 26px; }
  .copy { opacity: 0; transition: opacity var(--t) var(--ease-out); }
  .row:hover .copy, .copy:focus-visible, .copy.done { opacity: 1; }
  @media (hover: none) { .copy { opacity: 1; } }
  time { color: var(--text-3); font-size: 0.78rem; }
  .lvl { font-size: 0.66rem; font-weight: 700; letter-spacing: 0.06em; color: var(--text-3); }
  .warn .lvl { color: var(--warning); }
  .error .lvl { color: var(--danger); }
  .error .msg { color: var(--text); }
  .target { color: var(--text-3); font-size: 0.76rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .msg { overflow-wrap: anywhere; min-width: 0; }
  .repeat { display: inline-block; margin-right: 6px; padding: 0 6px; border-radius: 5px; background: var(--surface-3); color: var(--text-2); font-size: 0.72rem; font-weight: 700; font-variant-numeric: tabular-nums; }
  .err-preview { display: block; margin-top: 2px; color: var(--text-3); font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 0.74rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .entry.error .err-preview { color: rgb(255 107 107 / 0.8); }
  .more { color: var(--text-3); }
  .more :global(svg) { transition: transform var(--t) var(--ease-out); }
  .more.on :global(svg) { transform: rotate(180deg); }
  .detail { margin: 0 10px 10px calc(14.4ch + 24px); padding: 10px 12px; border-radius: var(--r-s); background: rgb(0 0 0 / 0.22); font-size: 0.78rem; }
  .spans { color: var(--focus); margin-bottom: 8px; overflow-wrap: anywhere; }
  dl { display: grid; grid-template-columns: max-content 1fr; gap: 4px 14px; }
  dt { color: var(--text-3); }
  dd { color: var(--text-2); overflow-wrap: anywhere; white-space: pre-wrap; }
  .more-row { display: flex; justify-content: center; }
  @media (max-width: 760px) {
    .row { grid-template-columns: 8.4ch 5.5ch minmax(0, 1fr) 56px; }
    .target { grid-column: 1 / 4; grid-row: 2; }
    .msg { grid-column: 1 / 4; grid-row: 3; }
    .actions { grid-column: 4; grid-row: 1; }
    .detail { margin-left: 10px; }
    .level { width: 100%; }
  }
</style>
