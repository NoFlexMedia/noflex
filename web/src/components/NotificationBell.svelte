<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Bell from "phosphor-svelte/lib/Bell";
  import BellSimpleZ from "phosphor-svelte/lib/BellSimpleZ";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import Hourglass from "phosphor-svelte/lib/Hourglass";
  import BookmarkSimple from "phosphor-svelte/lib/BookmarkSimple";
  import ChatCircleText from "phosphor-svelte/lib/ChatCircleText";
  import Flag from "phosphor-svelte/lib/Flag";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Prohibit from "phosphor-svelte/lib/Prohibit";
  import Warning from "phosphor-svelte/lib/Warning";
  import { Popover } from "bits-ui";
  import { goto } from "$app/navigation";
  import { MarkNotificationsReadStore, NotificationsStore, UnreadNotificationsStore, UnreadNotificationUpdatesStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { LiveQuery } from "$lib/liveQuery.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import { ago } from "$components/account/relative.js";
  import Badge from "$components/ui/Badge.svelte";

  // The count is pushed as notifications arrive; the list is read when the panel opens.
  const unread = new LiveQuery(new UnreadNotificationsStore(), [new UnreadNotificationUpdatesStore()], 60_000);
  $effect(() => unread.start());
  let count = $derived(unread.data?.unreadNotificationCount ?? 0);

  let open = $state(false);
  let items = $state.raw(null);
  let error = $state("");
  // Each change of the count while it's open reads the list again, so a new one shows at once.
  $effect(() => {
    count;
    if (!open) return;
    request(new NotificationsStore()).then((data) => { items = data.notifications.nodes; error = ""; }, (cause) => { error = cause.message; });
  });

  const ICON = { REQUEST_APPROVED: CheckCircle, REQUEST_AVAILABLE: CheckCircle, REQUEST_PARTIALLY_AVAILABLE: CheckCircle, REQUEST_REJECTED: Prohibit, REQUEST_FAILED: Warning, REQUEST_PENDING: Hourglass, REQUEST_CHANGED: PencilSimple, WATCHLIST_NOT_REQUESTED: BookmarkSimple, REPORT_CREATED: Flag, REPORT_COMMENTED: ChatCircleText, REPORT_RESOLVED: CheckCircle, REPORT_REOPENED: Flag };
  const TONE = { REQUEST_AVAILABLE: "ok", REQUEST_PARTIALLY_AVAILABLE: "ok", REQUEST_APPROVED: "busy", REQUEST_REJECTED: "bad", REQUEST_FAILED: "bad", REQUEST_PENDING: "wait", REQUEST_CHANGED: "busy", REPORT_CREATED: "wait", REPORT_RESOLVED: "ok", REPORT_REOPENED: "wait" };

  /** Where a notification leads: the title once it plays, else the request. */
  function target(note) {
    if (note.reportId) return app.viewer.isAdmin ? `/admin?tab=reports&report=${note.reportId}` : `/account?tab=reports&report=${note.reportId}`;
    if (note.workId && (note.kind === "REQUEST_AVAILABLE" || note.kind === "REQUEST_PARTIALLY_AVAILABLE")) return `/works/${note.workId}`;
    if (note.kind === "REQUEST_PENDING" && app.viewer.isAdmin) return "/admin?tab=requests";
    if (note.requestId) return `/account?tab=requests&request=${note.requestId}`;
    if (note.kind === "WATCHLIST_NOT_REQUESTED") return "/watchlist";
    return note.workId ? `/works/${note.workId}` : null;
  }

  async function markRead(ids) {
    items = items?.map((note) => (!ids.length || ids.includes(note.id) ? { ...note, readAt: note.readAt ?? new Date().toISOString() } : note)) ?? null;
    if (await attempt(() => request(new MarkNotificationsReadStore(), { ids }))) void unread.refresh();
  }

  function follow(note) {
    if (!note.readAt) void markRead([note.id]);
    const href = target(note);
    open = false;
    if (href) goto(href);
  }
</script>

<Popover.Root bind:open>
  <Popover.Trigger>
    {#snippet child({ props })}
      <button {...props} class="icon-btn bell" title="Notifications" aria-label={count ? `Notifications, ${count} unread` : "Notifications"}>
        <Bell size={20} weight={count ? "fill" : "regular"} />
        {#if count}{#key count}<Badge {count} class="count" aria-hidden="true" />{/key}{/if}
      </button>
    {/snippet}
  </Popover.Trigger>
  <Popover.Portal>
    <Popover.Content class="nf-menu notes" align="end" sideOffset={8} collisionPadding={12}>
      <header>
        <h2>Notifications</h2>
        {#if items?.some((note) => !note.readAt)}<button class="btn ghost sm" onclick={() => markRead([])}>Mark all as read</button>{/if}
      </header>
      {#if error && !items}
        <p class="empty">Notifications didn’t load. {error}</p>
      {:else if !items}
        <ul aria-hidden="true">{#each Array(3) as _}<li class="skel"><span class="skeleton glyph"></span><span class="lines"><span class="skeleton l1"></span><span class="skeleton l2"></span></span></li>{/each}</ul>
      {:else if !items.length}
        <div class="empty"><BellSimpleZ size={22} /><p>Nothing yet. You’ll hear here when something you asked for is approved or ready to watch, or when someone answers a problem you reported.</p></div>
      {:else}
        <ul class="stagger">
          {#each items as note, index (note.id)}
            {@const Glyph = ICON[note.kind] ?? Bell}
            <li style:--i={index}>
              <button class="note" class:unread={!note.readAt} onclick={() => follow(note)}>
                <span class="glyph {TONE[note.kind] ?? ''}"><Glyph size={16} weight="bold" /></span>
                <span class="what"><strong>{note.title}</strong>{#if note.body}<small class="body">{note.body}</small>{/if}<time datetime={note.createdAt}>{ago(note.createdAt)}</time></span>
                {#if !note.readAt}<span class="dot on" aria-label="Unread"></span>{/if}
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </Popover.Content>
  </Popover.Portal>
</Popover.Root>

<style>
  /* A body can carry a change and an administrator's note on lines of their own. */
  .body { white-space: pre-line; }
  .bell { position: relative; }
  .bell :global(.count) { position: absolute; top: 3px; right: 1px; animation: bump 420ms var(--ease-spring); }
  @keyframes bump { from { transform: scale(0.4); } }
  :global(.notes) { --menu-w: 360px; width: min(380px, calc(100vw - 24px)); max-height: min(70vh, 560px) !important; padding: 8px !important; }
  header { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 6px 8px 8px; }
  h2 { font-size: 1rem; }
  ul { display: grid; gap: 2px; }
  .note { display: flex; align-items: flex-start; gap: 12px; width: 100%; padding: 10px; border-radius: var(--r-s); text-align: left; color: var(--text-2); transition: background var(--t-fast); }
  .note:hover, .note:focus-visible { background: var(--surface-3); color: var(--text); }
  .note.unread { color: var(--text); }
  .glyph { display: grid; place-items: center; width: 30px; height: 30px; border-radius: 9px; background: var(--surface-2); color: var(--text-2); flex: none; }
  .glyph.ok { color: var(--success); }
  .glyph.bad { color: var(--danger); }
  .glyph.wait { color: var(--warning); }
  .glyph.busy { color: var(--accent); }
  .what { flex: 1; display: grid; gap: 2px; min-width: 0; }
  .what strong { font-size: 0.88rem; font-weight: 600; line-height: 1.3; }
  .unread .what strong { font-weight: 650; }
  .what small { color: var(--text-3); font-size: 0.82rem; line-height: 1.35; }
  time { color: var(--text-3); font-size: 0.76rem; }
  .note .dot { margin-top: 6px; }
  .empty { display: grid; justify-items: center; gap: 10px; padding: 26px 18px 30px; text-align: center; color: var(--text-3); font-size: 0.88rem; }
  .skel { display: flex; gap: 12px; padding: 10px; }
  .skel .glyph { width: 30px; height: 30px; border-radius: 9px; }
  .lines { flex: 1; display: grid; gap: 7px; }
  .l1 { height: 13px; width: 70%; border-radius: 5px; }
  .l2 { height: 11px; width: 45%; border-radius: 5px; }
</style>
