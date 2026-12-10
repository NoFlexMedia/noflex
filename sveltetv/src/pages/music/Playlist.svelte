<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, Row } from "svelte-tv-native";
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { confirm, showActions } from "$lib/actionSheet.svelte.js";
  import { DELETE_MUSIC_PLAYLIST, MUSIC_PLAYLIST, RENAME_MUSIC_PLAYLIST } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import { coverOf, music, playMusic, readAlbumCovers } from "$lib/music/engine.svelte.js";
  import { moveEntry, reordered, setEntries, type Entry } from "$lib/music/playlists.js";
  import { app } from "$lib/session.svelte.js";
  import { askText } from "$lib/textPrompt.svelte.js";
  import type { Work } from "$lib/types.js";
  import { toast } from "$lib/ui.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import SkeletonPulse from "$components/SkeletonPulse.svelte";
  import SmartPlaylistEditor from "$components/music/SmartPlaylistEditor.svelte";
  import TrackRow, { ROW_HEIGHT } from "$components/music/TrackRow.svelte";
  import { color, motion, PAGE_WIDTH, PAGE_X, radius, richMotion, SCREEN, type, weight } from "$theme";
  import TrackShelf from "./TrackShelf.svelte";

  /**
   * A playlist (DESIGN.md Music): Play and Shuffle, and for its owner Rename,
   * Delete and, for a smart one, Edit rules. A chosen playlist's rows are
   * changed by the remote, as the queue's are: a row's menu → Move lifts it,
   * Up and Down carry it, OK puts it down (the whole new order goes to the
   * server), Back puts it back; Remove takes it out. An album or artist in it
   * stands for its tracks when it plays.
   */
  let { params }: RouteProps = $props();
  const id = $derived(params.id ?? "");
  const GAP = 8;
  /** Past this many entries the list is drawn a screenful at a time, and isn't reordered here. */
  const EDITABLE_MAX = 400;
  const LIST_WIDTH = Math.min(1600, PAGE_WIDTH - 64);

  type Row = { entry: Entry; work: Work };
  let head = $state.raw<{ id: string; ownerId: string; title: string; overview: string | null; smart: boolean; smartRules: unknown } | null>(null);
  let rows = $state.raw<Row[]>([]);
  let all = $state.raw<Entry[]>([]);
  let loaded = $state(false);
  let error = $state("");
  /** Bumped to read the playlist again, after its rules change. */
  let epoch = $state(0);

  $effect(() => {
    const playlist = id;
    void epoch;
    let stale = false;
    loaded = false;
    error = "";
    void (async () => {
      const read: Row[] = [];
      const entries: Entry[] = [];
      let after: string | null = null;
      let first = true;
      do {
        const data: any = await request(MUSIC_PLAYLIST, { id: playlist, after });
        if (stale) return;
        if (!data.playlist) throw new Error("This playlist isn’t here. It may have been deleted.");
        if (first) { head = data.playlist; first = false; }
        for (const node of data.playlist.items.nodes) {
          entries.push({ id: node.id, kind: node.kind });
          if (node.work) read.push({ entry: { id: node.id, kind: node.kind }, work: node.work });
        }
        after = data.playlist.items.pageInfo.hasNextPage ? data.playlist.items.pageInfo.endCursor : null;
        // A long one shows its first page while the rest is read.
        if (read.length > EDITABLE_MAX) break;
      } while (after);
      if (stale) return;
      rows = read;
      all = entries;
      readAlbumCovers(read.map((row) => row.work));
      loaded = true;
    })().catch((cause) => { if (!stale) { error = cause instanceof Error ? cause.message : String(cause); loaded = true; } });
    return () => { stale = true; };
  });

  const mine = $derived(!!head && (head.ownerId === app.viewer?.id || !!(app.viewer as { isAdmin?: boolean } | null)?.isAdmin));
  const editable = $derived(mine && !head?.smart && rows.length <= EDITABLE_MAX);
  const busy = $derived(music.preparing === id || music.preparing?.startsWith(`${id}:`));

  // ---- moving and removing rows ------------------------------------------------------------

  /** A row being moved, and the order it would make, until it's put down. */
  let lifted = $state.raw<{ id: string; order: Row[] } | null>(null);
  const shown = $derived(lifted?.order ?? rows);
  let column = $state.raw<import("svelte-tv-native").ElementNode>();

  /** Show `next` at once and send the whole new list; put it back if the server says no. */
  async function commit(next: Row[], removed: string[] = []): Promise<boolean> {
    const before = rows;
    rows = next;
    try {
      const entries = reordered(all, next.map((row) => row.entry.id), removed);
      await setEntries(id, entries);
      all = entries;
      return true;
    } catch (cause) {
      rows = before;
      toast(cause instanceof Error ? cause.message : String(cause), "error");
      return false;
    }
  }

  function carry(by: -1 | 1): boolean {
    if (!lifted) return false;
    const order = moveEntry(lifted.order.map((row) => ({ ...row, id: row.entry.id })), lifted.id, by);
    lifted = { ...lifted, order };
    const node = column?.searchChildrenById(`playlist-row-${lifted.id}`);
    queueMicrotask(() => node?.setFocus());
    return true;
  }

  function drop(): void {
    if (!lifted) return;
    const order = lifted.order;
    lifted = null;
    if (order.some((row, index) => row.entry.id !== rows[index]?.entry.id)) void commit(order);
  }

  function rowMenu(row: Row, index: number) {
    const choices = [{ value: "play", label: "Play from here" }];
    if (editable) choices.push({ value: "move", label: "Move", hint: "Up and Down to carry it, OK to put it down" } as never, { value: "remove", label: "Remove from playlist" });
    choices.push({ value: "more", label: "More for this track" });
    showActions({ title: row.work.title, subtitle: row.work.musicTrack?.artistCredit ?? "", choices, pick: (value) => {
      if (value === "play") play(row.work, index);
      else if (value === "move") lifted = { id: row.entry.id, order: rows };
      else if (value === "remove") void commit(rows.filter((each) => each !== row), [row.entry.id]).then((done) => { if (done) toast("Removed from the playlist"); });
      else setTimeout(() => openWorkMenu(row.work));
    } });
  }

  /** A smart or long playlist, a page at a time. */
  async function loadPage(after: string | null) {
    const data = await request(MUSIC_PLAYLIST, { id, after });
    const items = data.playlist?.items;
    return { works: { nodes: (items?.nodes ?? []).flatMap((item) => (item.work ? [item.work] : [])), pageInfo: items?.pageInfo ?? { hasNextPage: false, endCursor: null } } };
  }

  const play = (work: Work, _index?: number) => void playMusic({ playlist: id }, { startWorkId: work.id, key: `${id}:${work.id}` });

  // ---- the playlist itself -----------------------------------------------------------------

  let editingRules = $state(false);
  function rename() {
    if (!head) return;
    const current = head;
    askText({ title: "Rename playlist", value: current.title, placeholder: "Playlist name", done: (title) => {
      void request(RENAME_MUSIC_PLAYLIST, { id: current.id, title }).then(() => { head = { ...current, title }; }, (cause) => toast(cause instanceof Error ? cause.message : String(cause), "error"));
    } });
  }
  function remove() {
    if (!head) return;
    const current = head;
    confirm(`Delete “${current.title}”?`, "The playlist goes; its music stays in the library.", "Delete", () => {
      void request(DELETE_MUSIC_PLAYLIST, { id: current.id }).then(() => { toast("Playlist deleted"); history.back(); },
        (cause) => toast(cause instanceof Error ? cause.message : String(cause), "error"));
    });
  }
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  {#if error && !head}
    <CatalogState error title="This playlist is out of reach" detail={error} action={() => { epoch++; }} />
  {:else if head}
    {@const playlist = head}
    <Column width={PAGE_WIDTH} height={SCREEN.height} gap={0} scroll="none" selected={0}>
    <view width={PAGE_WIDTH} height={270} forwardFocus={0}>
      <Row y={170} width={PAGE_WIDTH} height={64} gap={14} scroll="none">
        <Button id="playlist-play" label={busy ? "Starting…" : "Play"} icon="play" primary autofocus onPress={() => void playMusic({ playlist: id }, { key: id })} />
        <Button id="playlist-shuffle" label="Shuffle" icon="shuffle" onPress={() => void playMusic({ playlist: id }, { shuffle: true, key: id })} />
        {#if mine}
          {#if playlist.smart}
            <Button id="playlist-rules" label="Edit rules" icon="sliders-horizontal" quiet onPress={() => { editingRules = true; }} />
          {/if}
          <Button id="playlist-rename" label="Rename" icon="pencil-simple" quiet onPress={rename} />
          <Button id="playlist-delete" label="Delete" icon="trash" quiet onPress={remove} />
        {/if}
      </Row>
      <!-- After the row, so the wrapper's focus goes to the row. -->
      <text y={44} fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3} skipFocus>{playlist.smart ? "SMART PLAYLIST" : "PLAYLIST"}</text>
      <text y={80} width={PAGE_WIDTH - 64} contain="width" maxLines={1} fontSize={type.heading} fontWeight={weight.bold} skipFocus>{playlist.title}</text>
    </view>
    <view width={PAGE_WIDTH} height={SCREEN.height - 290} forwardFocus={0}>
      {#if !loaded}
        <SkeletonPulse>
          {#each Array(7) as _, index (index)}
            <view y={index * (ROW_HEIGHT + GAP)} width={LIST_WIDTH} height={ROW_HEIGHT} borderRadius={radius.m} color={color.surface2} />
          {/each}
        </SkeletonPulse>
      {:else if !rows.length}
        <CatalogState icon={playlist.smart ? "sparkle" : "playlist"} title={playlist.smart ? "Nothing matches yet" : "Nothing in it yet"}
          detail={playlist.smart ? "Loosen a rule, or let the library grow: it’s found afresh each time." : "Add tracks, albums and artists from their menus: Add to playlist."} />
      {:else if editable}
        <view x={-28} y={-28} width={LIST_WIDTH + 56} height={SCREEN.height - 290 + 28} clipping forwardFocus={0}>
          <Column ref={(node) => { column = node; }} id="playlist-rows" x={28} y={28} width={LIST_WIDTH} height={SCREEN.height - 330} gap={GAP} scroll="auto"
            onUp={() => carry(-1)} onDown={() => carry(1)}
            onKeyPress={(_event, key) => { if (lifted && key === "Back") { lifted = null; return true; } return false; }}>
            {#each shown as row, index (row.entry.id)}
              {@const moving = lifted?.id === row.entry.id}
              <!-- Rows slide to their new places as one is carried (DESIGN.md Music). -->
              <view width={LIST_WIDTH} height={ROW_HEIGHT} forwardFocus={0} transition={richMotion() ? { y: motion.out } : undefined}
                border={moving ? { width: 4, color: color.accent } : undefined} borderRadius={moving ? 18 : 0}>
                <TrackRow id={`playlist-row-${row.entry.id}`} track={row.work} width={LIST_WIDTH} art={coverOf(row.work as never)}
                  current={music.current?.track?.id === row.work.id} playing={music.playing}
                  onPlay={() => { if (lifted) drop(); else play(row.work, index); }}
                  onMenu={() => { if (!lifted) rowMenu(row, index); }} />
              </view>
            {/each}
          </Column>
        </view>
      {:else}
        {#key epoch}
          <TrackShelf height={SCREEN.height - 300} emptyTitle="This playlist is empty" {loadPage} onPlay={(track) => play(track)} />
        {/key}
      {/if}
    </view>
    </Column>
    {#if editingRules}
      <SmartPlaylistEditor playlist={playlist} onSaved={() => { editingRules = false; epoch++; }} onDismiss={() => { editingRules = false; }} />
    {/if}
  {/if}
</view>
