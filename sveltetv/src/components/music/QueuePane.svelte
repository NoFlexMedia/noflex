<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column } from "svelte-tv-native";
  import { sections } from "$music/order";
  import { showActions } from "$lib/actionSheet.svelte.js";
  import { clearUpcoming, coverOf, moveItem, music, playItem, removeItems } from "$lib/music/engine.svelte.js";
  import type { QueueItem } from "$lib/music/types.js";
  import { color, motion, richMotion, type, weight } from "$theme";
  import TrackRow, { ROW_HEIGHT } from "./TrackRow.svelte";

  /**
   * The queue (DESIGN.md Music): what played above a quiet heading, what's
   * playing, then what the listener added under "Playing next" and the rest
   * "From <source>". OK plays a row; held, or the menu key, offers moving or
   * removing it. Moving lifts the row: Up and Down carry it, OK puts it down
   * there, Back puts it back.
   */
  let { width, height }: { width: number; height: number } = $props();
  const HEADING = 64;
  const slide = { y: motion.out, alpha: motion.fast };
  const GAP = 8;
  const parts = $derived(sections(music.items, music.current?.itemId ?? null));
  /** A row being moved: it and where it would land, as a preview, until it's put down. */
  let lifted = $state.raw<{ itemId: number; order: QueueItem[] } | null>(null);
  const upcoming = $derived(lifted?.order ?? [...parts.next, ...parts.rest]);
  const nextCount = $derived(lifted ? lifted.order.filter((item) => item.origin === "ADDED").length : parts.next.length);
  const played = $derived(parts.played.slice(-3));
  let column = $state.raw<import("svelte-tv-native").ElementNode>();

  /** Each row, under the heading of the section it starts, if it starts one. */
  type Entry = { key: string; item: QueueItem; state: "played" | "current" | "next"; heading: string | null };
  const entries = $derived.by(() => {
    const list: Entry[] = [];
    played.forEach((item, index) => list.push({ key: `i${item.itemId}`, item, state: "played", heading: index === 0 ? "Played" : null }));
    if (music.current) list.push({ key: `i${music.current.itemId}`, item: music.current, state: "current", heading: "Now playing" });
    upcoming.forEach((item, index) => {
      const heading = index === 0 && nextCount ? "Playing next" : index === nextCount ? `From ${music.queue?.title ?? "the queue"}` : null;
      list.push({ key: `i${item.itemId}`, item, state: "next", heading });
    });
    return list;
  });
  const currentIndex = $derived(Math.max(0, entries.findIndex((entry) => entry.state === "current")));

  function menu(item: QueueItem) {
    const choices = [{ value: "play", label: "Play now" }, { value: "move", label: "Move", hint: "Up and Down to carry it, OK to put it down" },
      { value: "remove", label: "Remove from queue" }, { value: "clear", label: "Clear upcoming" }];
    showActions({ title: item.track?.title ?? "Track", subtitle: item.track?.musicTrack?.artistCredit ?? "", choices, pick: (value) => {
      if (value === "play") playItem(item.itemId);
      else if (value === "remove") removeItems([item.itemId]);
      else if (value === "clear") clearUpcoming();
      else if (value === "move") lifted = { itemId: item.itemId, order: [...parts.next, ...parts.rest] };
    } });
  }

  /** Carry the lifted row one place. */
  function carry(by: -1 | 1): boolean {
    if (!lifted) return false;
    const order = [...lifted.order];
    const from = order.findIndex((item) => item.itemId === lifted!.itemId);
    const to = from + by;
    if (from < 0 || to < 0 || to >= order.length) return true;
    [order[from], order[to]] = [order[to]!, order[from]!];
    lifted = { ...lifted, order };
    const node = column?.searchChildrenById(`queue-${lifted.itemId}`);
    queueMicrotask(() => node?.setFocus());
    return true;
  }

  /** Put the lifted row down where it is now. */
  function drop(): void {
    if (!lifted) return;
    const order = lifted.order;
    const at = order.findIndex((item) => item.itemId === lifted!.itemId);
    const after = at > 0 ? order[at - 1]!.itemId : music.current?.itemId ?? null;
    const id = lifted.itemId;
    lifted = null;
    moveItem(id, after);
  }
</script>

<Column ref={(node) => { column = node; }} id="queue-pane" {width} {height} gap={GAP} scroll="auto" selected={currentIndex}
  onUp={() => carry(-1)} onDown={() => carry(1)}
  onKeyPress={(_event, key) => { if (lifted && key === "Back") { lifted = null; return true; } return false; }}>
  {#each entries as entry (entry.key)}
    {@const item = entry.item}
    {@const moving = lifted?.itemId === item.itemId}
    {@const top = entry.heading ? HEADING : 0}
    <!-- Rows slide to new places as the queue is reordered or loses one (DESIGN.md Music). -->
    <view {width} height={ROW_HEIGHT + top} forwardFocus={0} alpha={entry.state === "played" ? 0.55 : 1}
      transition={richMotion() ? slide : undefined}>
      <view y={top} {width} height={ROW_HEIGHT} forwardFocus={0}
        border={moving ? { width: 4, color: color.accent } : undefined} borderRadius={moving ? 18 : 0}>
        {#if item.track}
          <TrackRow id={`queue-${item.itemId}`} track={item.track} {width} art={coverOf(item.track)}
            current={entry.state === "current"} playing={music.playing} hidden={!!item.hidden}
            onPlay={() => { if (lifted) drop(); else if (entry.state !== "current") playItem(item.itemId); }}
            onMenu={() => { if (!lifted) menu(item); }} />
        {/if}
      </view>
      <!-- After the row, so the wrapper's focus goes to the row. -->
      {#if entry.heading}
        <text {width} height={HEADING} lineHeight={HEADING} fontSize={type.caption} fontWeight={weight.semibold} color={color.text3} skipFocus>{entry.heading}</text>
      {/if}
    </view>
  {/each}
</Column>
