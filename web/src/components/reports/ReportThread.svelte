<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import PaperPlaneRight from "phosphor-svelte/lib/PaperPlaneRight";
  import { CommentOnProblemReportStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import { ago } from "$components/account/relative.js";
  import Chip from "$components/ui/Chip.svelte";

  /** A report's thread, oldest first, and the box anyone following it writes in. */
  let { report } = $props();

  let body = $state("");
  let sending = $state(false);
  let list = $state();

  const EVENT = { CREATED: "reported it", JOINED: "is seeing it too", RESOLVED: "resolved it", REOPENED: "reopened it" };
  // "You" takes the plural verb.
  const eventOf = (entry) => (entry.mine && entry.action === "JOINED" ? "are seeing it too" : EVENT[entry.action]);
  const nameOf = (entry) => (entry.mine ? "You" : entry.author ?? "Someone who’s gone");

  async function send(event) {
    event?.preventDefault();
    const text = body.trim();
    if (!text || sending) return;
    sending = true;
    const result = await attempt(() => request(new CommentOnProblemReportStore(), { id: report.id, body: text }));
    sending = false;
    if (!result) return;
    body = "";
    requestAnimationFrame(() => list?.lastElementChild?.scrollIntoView({ block: "nearest", behavior: "smooth" }));
  }

  function keys(event) {
    if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) send(event);
  }
</script>

<section class="thread" aria-label="Conversation">
  <ol bind:this={list}>
    {#each report.thread as entry, index (index)}
      <li class:event={entry.action === "RESOLVED" || entry.action === "REOPENED"} class:mine={entry.mine} class:admin={entry.fromAdmin} class:resolved={entry.action === "RESOLVED"}>
        <p class="by">
          <strong>{nameOf(entry)}</strong>
          {#if entry.fromAdmin && !entry.mine}<Chip label="Administrator" />{/if}
          {#if eventOf(entry)}<span>{eventOf(entry)}</span>{/if}
          <time datetime={entry.at}>{ago(entry.at)}</time>
        </p>
        {#if entry.body}<p class="body">{entry.body}</p>{/if}
      </li>
    {/each}
  </ol>
  <form class="reply" onsubmit={send}>
    <textarea class="input" bind:value={body} rows="2" maxlength="2000" placeholder="Write a reply…" aria-label="Reply" onkeydown={keys}></textarea>
    <button class="btn primary sm" disabled={!body.trim() || sending}>{#if sending}<span class="spinner sm"></span>{:else}<PaperPlaneRight size={15} weight="fill" />{/if}Send</button>
  </form>
</section>

<style>
  .thread { display: grid; gap: 14px; }
  ol { display: grid; gap: 10px; }
  li { display: grid; gap: 4px; padding: 12px 14px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); max-width: 640px; animation: fade-up var(--t) var(--ease-out); }
  li.mine { background: var(--surface-2); }
  li.admin:not(.mine) { border-color: var(--line-strong); }
  /* Resolving and reopening read as moments in the thread rather than messages. */
  li.event { background: transparent; border-color: transparent; padding: 4px 14px; }
  li.event .body { padding: 8px 12px; border-left: 2px solid var(--line-strong); color: var(--text-2); }
  li.resolved .body { border-left-color: var(--success); }
  .by { display: flex; flex-wrap: wrap; align-items: baseline; gap: 6px; font-size: 0.84rem; color: var(--text-2); }
  .by strong { color: var(--text); font-weight: 600; }
  time { color: var(--text-3); font-size: 0.78rem; margin-left: auto; }
  .body { color: var(--text); font-size: 0.92rem; line-height: 1.45; white-space: pre-line; overflow-wrap: anywhere; }
  .reply { display: flex; gap: 10px; align-items: flex-end; }
  .reply textarea { flex: 1; min-height: 44px; resize: vertical; line-height: 1.45; }
</style>
