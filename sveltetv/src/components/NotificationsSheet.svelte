<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { useNavigate } from "svelte-tv-native/primitives/router";
  import { ago } from "$lib/format.js";
  import { MARK_NOTIFICATIONS_READ, NOTIFICATIONS } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import { closeNotifications, notificationPath } from "$lib/notifications.svelte.js";
  import { notifications } from "$lib/requests.svelte.js";
  import type { Notification } from "$lib/types.js";
  import { toast } from "$lib/ui.svelte.js";
  import Button from "$components/Button.svelte";
  import Icon from "$components/Icon.svelte";
  import Sheet from "$components/Sheet.svelte";
  import { color, radius, SHEET_PAD, SHEET_WIDTH, type, weight } from "$theme";

  const navigate = useNavigate();
  const width = SHEET_WIDTH - 2 * SHEET_PAD;
  const ROW = 128;
  // Stacked as the web stacks them: what happened, the body's lines, then when, each right under the last.
  const TOP = 16;
  const TITLE = 34;
  const LINE = 30;
  const WHEN = 28;
  const lines = (note: Notification) => (note.body ?? "").split("\n").map((line) => line.trim()).filter(Boolean).slice(0, 3);
  const rowHeight = (note: Notification) => TOP + TITLE + lines(note).length * LINE + WHEN + 18;
  let items = $state.raw<Notification[] | null>(null);
  let error = $state("");
  let focused = $state<string | null>(null);

  // Each change of the count while it's open reads the list again, so a new one shows at once.
  $effect(() => {
    notifications.version;
    request(NOTIFICATIONS).then((data) => { items = data.notifications.nodes; error = ""; }, (cause) => { error = cause instanceof Error ? cause.message : String(cause); });
  });

  const ICON: Record<string, string> = {
    REQUEST_APPROVED: "check-circle", REQUEST_AVAILABLE: "check-circle", REQUEST_PARTIALLY_AVAILABLE: "check-circle", REQUEST_REJECTED: "prohibit",
    REQUEST_FAILED: "warning-circle", REQUEST_PENDING: "hourglass", REQUEST_CHANGED: "pencil-simple", WATCHLIST_NOT_REQUESTED: "bookmark-simple",
    REPORT_CREATED: "flag", REPORT_COMMENTED: "chat-circle-text", REPORT_RESOLVED: "check-circle", REPORT_REOPENED: "flag",
  };
  const TONE: Record<string, number> = {
    REQUEST_AVAILABLE: color.success, REQUEST_PARTIALLY_AVAILABLE: color.success, REQUEST_APPROVED: color.accent, REQUEST_REJECTED: color.danger,
    REQUEST_FAILED: color.danger, REQUEST_PENDING: color.warning, REQUEST_CHANGED: color.accent, REPORT_CREATED: color.warning, REPORT_RESOLVED: color.success, REPORT_REOPENED: color.warning,
  };

  async function markRead(ids: string[]) {
    items = items?.map((note) => (!ids.length || ids.includes(note.id) ? { ...note, readAt: note.readAt ?? new Date().toISOString() } : note)) ?? null;
    try {
      await request(MARK_NOTIFICATIONS_READ, { ids });
      notifications.unread = Math.max(0, ids.length ? notifications.unread - ids.length : 0);
    } catch (cause) {
      toast(cause instanceof Error ? cause.message : String(cause), "error");
    }
  }

  function follow(note: Notification) {
    if (!note.readAt) void markRead([note.id]);
    const path = notificationPath(note);
    closeNotifications();
    if (path) navigate(path);
  }
</script>

<Sheet title="Notifications" subtitle={notifications.unread ? `${notifications.unread} unread` : undefined} page={items ? "list" : error ? "error" : "loading"} onDismiss={closeNotifications}>
  {#if items?.some((note) => !note.readAt)}
    <Button id="notes-read" label="Mark all as read" icon="check" onPress={() => void markRead([])} />
  {/if}
  {#if error && !items}
    <text {width} height={120} contain="width" maxLines={3} lineHeight={36} fontSize={type.caption} color={color.text2} skipFocus>{`Notifications didn’t load. ${error}`}</text>
  {:else if !items}
    {#each [0, 1, 2] as index (index)}
      <view {width} height={ROW} borderRadius={radius.m} color={color.surface} skipFocus />
    {/each}
  {:else if !items.length}
    <view {width} height={200} skipFocus>
      <Icon name="bell" size={48} color={color.text3} />
      <text y={70} {width} contain="width" maxLines={3} lineHeight={36} fontSize={type.caption} color={color.text2}>Nothing yet. You’ll hear here when something you asked for is approved or ready to watch, or when someone answers a problem you reported.</text>
    </view>
  {:else}
    {#each items as note, index (note.id)}
      {@const on = focused === note.id}
      {@const ink = on ? color.lightInk : color.text}
      {@const body = lines(note)}
      {@const height = rowHeight(note)}
      <view id={`note-${note.id}`} {width} {height} borderRadius={radius.m} color={on ? color.light : color.clear} autofocus={index === 0 && !items.some((other) => !other.readAt)}
        onFocusChanged={(has: boolean) => { if (has) focused = note.id; else if (focused === note.id) focused = null; }}
        onEnter={() => { follow(note); return true; }}>
        <view x={18} y={22} width={44} height={44} borderRadius={22} color={on ? 0x0b0c0f1f : color.surface2}>
          <Icon name={ICON[note.kind] ?? "bell"} size={26} x={9} y={9} color={on ? color.lightInk : TONE[note.kind] ?? color.text2} />
        </view>
        <text x={84} y={TOP} width={width - 140} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={ink}>{note.title}</text>
        {#each body as line, index (index)}
          <text x={84} y={TOP + TITLE + index * LINE} width={width - 140} contain="width" maxLines={1} fontSize={22} color={on ? 0x0b0c0fcc : color.text2}>{line}</text>
        {/each}
        <text x={84} y={TOP + TITLE + body.length * LINE + 2} width={width - 140} contain="width" maxLines={1} fontSize={20} color={on ? 0x0b0c0f99 : color.text3}>{ago(note.createdAt)}</text>
        {#if !note.readAt}
          <view x={width - 36} y={TOP + 10} width={14} height={14} borderRadius={7} color={on ? color.lightInk : color.accent} />
        {/if}
      </view>
    {/each}
  {/if}
</Sheet>
