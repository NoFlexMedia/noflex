<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowSquareOut from "phosphor-svelte/lib/ArrowSquareOut";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import ChatText from "phosphor-svelte/lib/ChatText";
  import Play from "phosphor-svelte/lib/Play";
  import { webUrl } from "$lib/api.js";
  import { bytes, date } from "$lib/format.js";
  import { cancelRequest, statusName, titleHref } from "$lib/requests.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import Avatar from "$components/Avatar.svelte";
  import { ago } from "$components/account/relative.js";
  import StatusChip from "$components/ui/StatusChip.svelte";

  /**
   * One request as its requester or an administrator follows it. `admin`
   * shows who asked and where it's acquired; `actions` replaces Withdraw.
   */
  let { request: req, admin = false, focused = false, actions = null, users = [] } = $props();

  let href = $derived(req.work ? `/works/${req.work.id}` : titleHref(req));
  let scope = $derived.by(() => {
    if (req.kind !== "SERIES") return "";
    const seasons = req.seasons.length ? (req.seasons.length === 1 ? `Season ${req.seasons[0]}` : `Seasons ${req.seasons.join(", ")}`) : "All seasons";
    return req.monitorFuture ? `${seasons}, and seasons to come` : seasons;
  });
  let downloads = $derived(req.downloads.filter((download) => !download.failed || req.status === "FAILED"));
  let who = $derived(req.requestedBy?.name ?? req.requestedByName ?? null);
  let asked = $derived(!req.mine ? "You asked too" : req.onBehalf ? "Requested for you by an administrator" : req.origin === "WATCHLIST" ? "From your Watchlist" : "You asked");
  const ACTION = { created: "Requested", mirrored: "Requested in the service", approved: "Approved", rejected: "Rejected", edited: "Changed", merged: "Joined another request for it", submitted: "Sent to the service", status: "Moved on", cancelled: "Withdrawn", left: "Handed to the next asker", retried: "Tried again", joined: "Someone else asked too", commented: "Note added", available: "Ready to watch", failed: "Failed" };
  const FIELD = { QUALITY: "Quality", SEASONS: "Seasons", MONITOR_FUTURE: "Future seasons", SERVICE: "Service", SEARCH_NOW: "Search at once" };
  // A connection's own option is named as the connection named it then.
  const fieldName = (change) => change.label ?? FIELD[change.field] ?? change.key ?? change.field;
  /** Where it's acquired, as the connection names what was chosen. */
  let acquiredBy = $derived(req.acquisition ? [req.acquisition.pluginName, ...req.acquisition.options.filter((option) => option.labels.length || option.values.length).map((option) => `${option.label}: ${(option.labels.length ? option.labels : option.values).join(", ")}`)].filter(Boolean).join(" · ") || req.acquisition.pluginId : "");
  const actorName = (id) => users.find((user) => user.id === id)?.name ?? null;
  function eta(seconds) {
    if (seconds == null) return "";
    if (seconds < 90) return "under 2 min left";
    if (seconds < 3600) return `${Math.round(seconds / 60)} min left`;
    return `${Math.round(seconds / 360) / 10} h left`;
  }
</script>

<article class="panel card" class:focused>
  <a class="poster" href={href ?? undefined} aria-label={req.title}><Artwork work={{ title: req.title, kind: req.kind, images: req.posterUrl ? [{ kind: "PRIMARY", url: req.posterUrl }] : [] }} width={72} /></a>
  <div class="body">
    <header>
      <div class="name">
        <h3>{#if href}<a {href}>{req.title}</a>{:else}{req.title}{/if}{#if req.year}<span class="faint year">{req.year}</span>{/if}</h3>
        <p class="faint">{[req.kind === "SERIES" ? "Series" : "Film", req.quality === "UHD" ? "4K" : "", scope].filter(Boolean).join(" · ")}</p>
      </div>
      <StatusChip request={req} />
    </header>

    {#if admin && (who || req.origin === "UPSTREAM")}
      <p class="who">{#if req.requestedBy}<Avatar user={req.requestedBy} size={20} />{/if}<span>{[req.madeBy ? `${req.madeBy.name} for ${who ?? "someone"}` : (who ?? "Someone"), req.origin === "UPSTREAM" ? "in the service" : req.origin === "WATCHLIST" ? "from their Watchlist" : "", req.alsoRequestedBy ? `and ${req.alsoRequestedBy} more` : "", ago(req.createdAt)].filter(Boolean).join(" · ")}</span></p>
    {:else}
      <p class="faint when">{asked} {ago(req.createdAt)}{#if !admin && req.alsoRequestedBy} · {req.alsoRequestedBy} {req.alsoRequestedBy === 1 ? "other" : "others"} want it too{/if}</p>
    {/if}

    {#if req.comment}<p class="quote"><ChatText size={14} />“{req.comment}”</p>{/if}
    {#if req.decisionNote}<p class="note"><strong>{req.status === "REJECTED" ? "Why it was turned down" : "From the administrator"}</strong>{req.decisionNote}</p>{/if}
    {#if req.message && ["FAILED", "AWAITING_RELEASE", "SEARCHING"].includes(req.status)}<p class="message" class:bad={req.status === "FAILED"}>{req.message}</p>{/if}

    {#if downloads.length && ["DOWNLOADING", "QUEUED", "IMPORTING", "PARTIALLY_AVAILABLE"].includes(req.status)}
      <ul class="downloads">
        {#each downloads.slice(0, 4) as download, index (download.title + index)}
          <li>
            <span class="dl-name">{download.season != null ? `S${download.season}${download.episode != null ? `E${download.episode}` : ""} · ` : ""}{download.title}</span>
            <span class="progress-bar"><span style:width="{download.progress * 100}%"></span></span>
            <small class="tabular">{Math.round(download.progress * 100)}%{#if download.sizeBytes} of {bytes(download.sizeBytes)}{/if}{#if eta(download.etaSeconds)} · {eta(download.etaSeconds)}{/if}</small>
          </li>
        {/each}
        {#if downloads.length > 4}<li class="faint">and {downloads.length - 4} more</li>{/if}
      </ul>
    {/if}

    {#if admin && req.acquisition}
      <p class="faint acq">
        {acquiredBy}
        {#if req.acquisition.attempts > 1} · {req.acquisition.attempts} attempts{/if}
        {#if req.acquisition.lastSyncedAt} · synced {ago(req.acquisition.lastSyncedAt)}{/if}
        {#if webUrl(req.acquisition.upstreamUrl)} · <a href={webUrl(req.acquisition.upstreamUrl)} target="_blank" rel="noopener noreferrer">Open in the service<ArrowSquareOut size={12} /></a>{/if}
      </p>
    {/if}

    <footer>
      {#if req.history.length}
        <details class="history" open={focused}>
          <summary><CaretRight size={13} />History</summary>
          <ol>
            {#each req.history as event, index (event.at + index)}
              <li>
                <time datetime={event.at}>{date(event.at, { dateStyle: "medium", timeStyle: "short" })}</time>
                <span>{#if admin && event.action === "created" && event.actor && req.requestedBy && event.actor !== req.requestedBy.id}Requested by {actorName(event.actor) ?? "an administrator"} for {req.requestedBy.name}{:else}{[event.toStatus && event.action === "status" ? statusName(event.toStatus) : ACTION[event.action] ?? event.action, admin && event.actor ? actorName(event.actor) : null].filter(Boolean).join(" · ")}{/if}{#if event.detail && !event.changes.length}<small> — {event.detail}</small>{/if}</span>
                {#each event.changes as change, at (at)}<small class="change">{fieldName(change)}: {change.from ?? "Default"} → {change.to ?? "Default"}</small>{/each}
              </li>
            {/each}
          </ol>
        </details>
      {/if}
      <span class="spacer"></span>
      {#if actions}
        {@render actions(req)}
      {:else}
        {#if req.work}<a class="btn sm" href="/works/{req.work.id}"><Play size={13} weight="fill" />Watch</a>{/if}
        {#if req.canCancel}<button class="btn ghost sm" onclick={() => cancelRequest(req)}>Withdraw</button>{/if}
      {/if}
    </footer>
  </div>
</article>

<style>
  .card { display: flex; gap: 16px; padding: 16px; transition: border-color var(--t-slow) var(--ease-out), box-shadow var(--t-slow); }
  .card.focused { border-color: rgb(212 255 90 / 0.4); box-shadow: 0 0 0 4px var(--accent-soft); }
  .poster { width: 64px; flex: none; align-self: flex-start; }
  .body { flex: 1; display: grid; gap: 8px; min-width: 0; }
  header { display: flex; align-items: flex-start; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
  .name { min-width: 0; }
  h3 { font-size: 1rem; }
  h3 a:hover { text-decoration: underline; text-underline-offset: 3px; text-decoration-color: var(--text-3); }
  h3 .year { margin-left: 7px; font-weight: 500; }
  .name p { font-size: 0.84rem; margin-top: 2px; }
  .who { display: flex; align-items: center; gap: 8px; color: var(--text-2); font-size: 0.86rem; }
  .who :global(.avatar) { width: 20px; height: 20px; font-size: 0.55rem; }
  .when { font-size: 0.84rem; }
  .quote { display: flex; gap: 8px; align-items: baseline; color: var(--text-2); font-size: 0.88rem; font-style: italic; }
  .note { display: grid; gap: 2px; padding: 10px 12px; border-radius: var(--r-s); background: var(--surface-2); font-size: 0.88rem; color: var(--text-2); }
  .note strong { font-size: 0.74rem; font-weight: 600; letter-spacing: 0.08em; text-transform: uppercase; color: var(--text-3); }
  .message { font-size: 0.86rem; color: var(--text-2); }
  .message.bad { color: var(--danger); }
  .downloads { display: grid; gap: 8px; }
  .downloads li { display: grid; grid-template-columns: minmax(0, 1fr) minmax(80px, 160px) auto; align-items: center; gap: 12px; font-size: 0.84rem; }
  .dl-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-2); }
  .downloads small { color: var(--text-3); white-space: nowrap; }
  .acq { font-size: 0.82rem; }
  .acq a { display: inline-flex; align-items: center; gap: 3px; color: var(--text-2); }
  .acq a:hover { color: var(--text); }
  footer { display: flex; align-items: flex-start; gap: 8px; flex-wrap: wrap; margin-top: 2px; }
  .history summary { display: inline-flex; align-items: center; gap: 5px; height: 32px; cursor: pointer; list-style: none; color: var(--text-3); font-size: 0.84rem; font-weight: 600; }
  .history summary::-webkit-details-marker { display: none; }
  .history summary :global(svg) { transition: transform var(--t) var(--ease-out); }
  .history[open] summary :global(svg) { transform: rotate(90deg); }
  .history ol { display: grid; gap: 6px; padding: 4px 0 6px 18px; border-left: 1px solid var(--line); margin-left: 6px; }
  .history li { display: grid; gap: 1px; font-size: 0.84rem; color: var(--text-2); }
  .history time { color: var(--text-3); font-size: 0.76rem; }
  .history small { color: var(--text-3); }
  .history .change { font-size: 0.8rem; }
  @media (max-width: 560px) { .poster { width: 48px; } .downloads li { grid-template-columns: 1fr; gap: 4px; } }
</style>
