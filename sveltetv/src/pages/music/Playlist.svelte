<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, Row } from "svelte-tv-native";
  import { CachePolicy } from "houdini/runtime";
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { confirm, showActions } from "$lib/actionSheet.svelte.js";
  import { DELETE_MUSIC_PLAYLIST, MUSIC_PLAYLIST, PLAYLIST_SHARE_CONTACTS, RENAME_MUSIC_PLAYLIST, SHARE_DIRECTORY } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import { sized } from "$lib/images.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { coverOf, music, playMusic, readAlbumCovers } from "$lib/music/engine.svelte.js";
  import {
    changedSince, copyPlaylist, moveEntry, redoMove, redoRemove, reordered, setEntries, sharePlaylist, unsharePlaylist, whose, type Entry,
  } from "$lib/music/playlists.js";
  import { app } from "$lib/session.svelte.js";
  import { askText } from "$lib/textPrompt.svelte.js";
  import type { Work } from "$lib/types.js";
  import { toast } from "$lib/ui.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import Button from "$components/Button.svelte";
  import Icon from "$components/Icon.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import SkeletonPulse from "$components/SkeletonPulse.svelte";
  import SmartPlaylistEditor from "$components/music/SmartPlaylistEditor.svelte";
  import TrackRow, { ROW_HEIGHT } from "$components/music/TrackRow.svelte";
  import { color, motion, PAGE_WIDTH, PAGE_X, radius, richMotion, SCREEN, type, weight } from "$theme";
  import TrackShelf from "./TrackShelf.svelte";

  /**
   * A playlist (DESIGN.md Music): its cover, Play and Shuffle, and for its
   * owner Share, Rename, Delete and, for a smart one, Edit rules; someone it's
   * shared with sees whose it is, Save a copy and Remove from my playlists.
   * Its owner and those it's shared with to edit change a chosen playlist's
   * rows by the remote, as the queue's are: a row's menu → Move lifts it, Up
   * and Down carry it, OK puts it down (the whole new order goes to the
   * server), Back puts it back; Remove takes it out. An album or artist in it
   * stands for its tracks when it plays.
   */
  let { params }: RouteProps = $props();
  const id = $derived(params.id ?? "");
  const GAP = 8;
  /** Past this many entries the list is drawn a screenful at a time, and isn't reordered here. */
  const EDITABLE_MAX = 400;
  const LIST_WIDTH = Math.min(1600, PAGE_WIDTH - 64);
  /** The cover beside the title, and where the words start after it. */
  const COVER = 220;
  const HEAD_X = COVER + 40;

  type Row = { entry: Entry; work: Work };
  type Head = {
    id: string; ownerId: string; title: string; overview: string | null; smart: boolean; smartRules: unknown; coverUrl: string | null; version: number;
    access: "OWNER" | "EDIT" | "LISTEN"; owner: { id: string; name: string } | null; shares: readonly { person: { id: string; name: string }; canEdit: boolean }[];
  };
  let head = $state.raw<Head | null>(null);
  let rows = $state.raw<Row[]>([]);
  let all = $state.raw<Entry[]>([]);
  let loaded = $state(false);
  let error = $state("");
  /** Bumped to read the playlist again, after its rules change. */
  let epoch = $state(0);

  /** The playlist as it is now: its head, the rows drawn, and every entry. */
  async function readPlaylist(playlist: string, stale: () => boolean): Promise<{ head: Head; rows: Row[]; entries: Entry[] } | null> {
    const read: Row[] = [];
    const entries: Entry[] = [];
    let found: Head | null = null;
    let after: string | null = null;
    do {
      const data: any = await request(MUSIC_PLAYLIST, { id: playlist, after }, { policy: CachePolicy.NetworkOnly });
      if (stale()) return null;
      if (!data.playlist) throw new Error("This playlist isn’t here. It may have been deleted.");
      found ??= data.playlist as Head;
      for (const node of data.playlist.items.nodes) {
        entries.push({ id: node.id, kind: node.kind });
        if (node.work) read.push({ entry: { id: node.id, kind: node.kind }, work: node.work });
      }
      after = data.playlist.items.pageInfo.hasNextPage ? data.playlist.items.pageInfo.endCursor : null;
      // A long one shows its first page while the rest is read.
      if (read.length > EDITABLE_MAX) break;
    } while (after);
    return { head: found!, rows: read, entries };
  }

  $effect(() => {
    const playlist = id;
    void epoch;
    let stale = false;
    loaded = false;
    error = "";
    readPlaylist(playlist, () => stale).then((found) => {
      if (!found) return;
      head = found.head;
      rows = found.rows;
      all = found.entries;
      readAlbumCovers(found.rows.map((row) => row.work));
      loaded = true;
    }, (cause) => { if (!stale) { error = cause instanceof Error ? cause.message : String(cause); loaded = true; } });
    return () => { stale = true; };
  });

  // What the viewer may do (DESIGN.md Music, Playlists can be shared): its owner
  // everything, someone it's shared with to edit its entries, to listen neither.
  const mine = $derived(head?.access === "OWNER");
  const editable = $derived((mine || head?.access === "EDIT") && !head?.smart && rows.length <= EDITABLE_MAX);
  const busy = $derived(music.preparing === id || music.preparing?.startsWith(`${id}:`));

  // ---- moving and removing rows ------------------------------------------------------------

  /** A row being moved, and the order it would make, until it's put down. */
  let lifted = $state.raw<{ id: string; order: Row[] } | null>(null);
  const shown = $derived(lifted?.order ?? rows);
  let column = $state.raw<import("svelte-tv-native").ElementNode>();

  type Change = { kind: "move"; id: string; after: string | null } | { kind: "remove"; id: string };

  /**
   * Show `next` at once and send the whole new list against the version read;
   * put it back if the server says no. When someone else changed the playlist
   * since, read it again and make the one change again on what's there now.
   */
  async function commit(next: Row[], change: Change): Promise<boolean> {
    const before = rows;
    const playlist = id;
    rows = next;
    try {
      const entries = reordered(all, next.map((row) => row.entry.id), change.kind === "remove" ? [change.id] : []);
      const version = await setEntries(playlist, entries, head?.version ?? null);
      all = entries;
      if (head) head = { ...head, version };
      return true;
    } catch (cause) {
      if (!changedSince(cause)) {
        rows = before;
        toast(cause instanceof Error ? cause.message : String(cause), "error");
        return false;
      }
    }
    try {
      const fresh = await readPlaylist(playlist, () => playlist !== id);
      if (!fresh) return false;
      const entries = change.kind === "move" ? redoMove(fresh.entries, change.id, change.after) : redoRemove(fresh.entries, change.id);
      let version = fresh.head.version;
      if (entries) version = await setEntries(playlist, entries, version);
      const byId = new Map(fresh.rows.map((row) => [row.entry.id, row]));
      head = { ...fresh.head, version };
      all = entries ?? fresh.entries;
      rows = all.flatMap((entry) => (byId.has(entry.id) ? [byId.get(entry.id)!] : []));
      toast("Someone else changed this playlist just now: your change was made on what’s there now");
      return true;
    } catch (cause) {
      rows = before;
      toast(cause instanceof Error ? cause.message : String(cause), "error");
      epoch++;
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
    const moved = lifted.id;
    lifted = null;
    const at = order.findIndex((row) => row.entry.id === moved);
    if (order.some((row, index) => row.entry.id !== rows[index]?.entry.id)) void commit(order, { kind: "move", id: moved, after: at > 0 ? order[at - 1]!.entry.id : null });
  }

  function rowMenu(row: Row, index: number) {
    const choices = [{ value: "play", label: "Play from here" }];
    if (editable) choices.push({ value: "move", label: "Move", hint: "Up and Down to carry it, OK to put it down" } as never, { value: "remove", label: "Remove from playlist" });
    choices.push({ value: "more", label: "More for this track" });
    showActions({ title: row.work.title, subtitle: row.work.musicTrack?.artistCredit ?? "", choices, pick: (value) => {
      if (value === "play") play(row.work, index);
      else if (value === "move") lifted = { id: row.entry.id, order: rows };
      else if (value === "remove") void commit(rows.filter((each) => each !== row), { kind: "remove", id: row.entry.id }).then((done) => { if (done) toast("Removed from the playlist"); });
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
  // ---- sharing (DESIGN.md Music, Playlists can be shared) -----------------------------------

  const said = (cause: unknown) => toast(cause instanceof Error ? cause.message : String(cause), "error");
  const ACCESS = [{ value: "listen", label: "Can listen", hint: "Play it and save a copy" }, { value: "edit", label: "Can edit", hint: "Add, remove and reorder its tracks" }];

  /**
   * Who has it and how, then the people the viewer shares with already, then someone else: everyone on the
   * server as a list for a viewer an administrator lets see who's on it, else a username typed on the keyboard.
   */
  async function share() {
    if (!head) return;
    const current = head;
    let contacts: { id: string; name: string }[] = [];
    try { contacts = (await request(PLAYLIST_SHARE_CONTACTS)).playlistShareContacts; } catch { /* the keyboard still works */ }
    const others = contacts.filter((person) => person.id !== current.owner?.id && !current.shares.some((each) => each.person.id === person.id));
    showActions({
      title: `Share “${current.title}”`, subtitle: "People on this server can listen, or edit its tracks too",
      choices: [
        ...current.shares.map((each) => ({ value: `has:${each.person.id}`, label: each.person.name, hint: each.canEdit ? "Can edit" : "Can listen", more: true })),
        ...others.map((person) => ({ value: `add:${person.id}`, label: `Share with ${person.name}`, more: true })),
        app.viewer?.canBrowsePeople
          ? { value: "people", label: "Someone else…", hint: "Everyone on this server", more: true }
          : { value: "type", label: "Someone else…", hint: "Type their exact username" },
      ],
      pick: (value) => setTimeout(() => {
        if (value === "people") {
          void people(current, "");
        } else if (value === "type") {
          askText({ title: "Share with", detail: "Their exact username on this server", placeholder: "Username",
            done: (username) => setTimeout(() => chooseAccess(username, (canEdit) => sharePlaylist(current.id, { username }, canEdit))) });
        } else if (value.startsWith("add:")) {
          const person = others.find((each) => `add:${each.id}` === value)!;
          chooseAccess(person.name, (canEdit) => sharePlaylist(current.id, { userId: person.id }, canEdit));
        } else {
          const has = current.shares.find((each) => `has:${each.person.id}` === value)!;
          showActions({ title: has.person.name, subtitle: current.title, value: has.canEdit ? "edit" : "listen",
            choices: [...ACCESS.map((each) => ({ ...each, on: (each.value === "edit") === has.canEdit })), { value: "stop", label: "Stop sharing" }],
            pick: (next) => {
              const done = next === "stop" ? unsharePlaylist(current.id, has.person.id) : sharePlaylist(current.id, { userId: has.person.id }, next === "edit");
              void done.then(() => { toast(next === "stop" ? `Stopped sharing with ${has.person.name}` : "Shared", "success"); epoch++; }, said);
            } });
        }
      }),
    });
  }
  /** Everyone on the server matching `text` it hasn't been shared with, as a list for the remote, a search at its top. */
  async function people(current: NonNullable<typeof head>, text: string) {
    let found: { id: string; name: string; username: string }[];
    try { found = (await request(SHARE_DIRECTORY, { text })).shareDirectory; } catch (cause) { said(cause); return; }
    const others = found.filter((person) => person.id !== current.owner?.id && !current.shares.some((each) => each.person.id === person.id));
    showActions({
      title: text ? `People matching “${text}”` : "Everyone on this server", subtitle: `Share “${current.title}”`,
      choices: [
        { value: "search", label: "Search by name…", hint: text ? "Search again" : undefined },
        // Two people may go by one name; their usernames tell them apart.
        ...others.map((person) => ({ value: `add:${person.id}`, label: person.name, hint: person.username === person.name ? undefined : person.username, more: true })),
      ],
      value: others[0] ? `add:${others[0].id}` : "search",
      pick: (value) => setTimeout(() => {
        if (value === "search") {
          askText({ title: "Find someone", detail: "Part of their name or username", placeholder: "Name", value: text,
            done: (next) => setTimeout(() => void people(current, next)) });
        } else {
          const person = others.find((each) => `add:${each.id}` === value)!;
          chooseAccess(person.name, (canEdit) => sharePlaylist(current.id, { userId: person.id }, canEdit));
        }
      }),
    });
  }
  function chooseAccess(name: string, run: (canEdit: boolean) => Promise<void>) {
    showActions({ title: `Share with ${name}`, value: "listen", choices: ACCESS, pick: (value) => {
      void run(value === "edit").then(() => { toast(`Shared with ${name}`, "success"); epoch++; }, said);
    } });
  }
  function saveCopy() {
    if (!head) return;
    const current = head;
    void copyPlaylist(current.id).then(() => toast(`Saved a copy of “${current.title}” to your playlists`, "success"), said);
  }
  function leave() {
    if (!head || !app.viewer) return;
    const current = head;
    const viewer = app.viewer.id;
    confirm(`Remove “${current.title}” from your playlists?`, `It stays ${whose(current)}; you stop seeing it unless they share it again.`, "Remove", () => {
      void unsharePlaylist(current.id, viewer).then(() => { toast("Removed from your playlists"); history.back(); }, said);
    });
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

{#snippet cover(playlist: Head)}
  <view y={30} width={COVER} height={COVER} borderRadius={radius.m} color={color.surface2} skipFocus>
    {#if playlist.coverUrl}
      <view width={COVER} height={COVER} borderRadius={radius.m} src={sized(mediaUrl(playlist.coverUrl), COVER, COVER)} />
    {:else}
      <Icon name={playlist.smart ? "sparkle" : "playlist"} size={72} x={(COVER - 72) / 2} y={(COVER - 72) / 2} color={color.text3} />
    {/if}
  </view>
{/snippet}

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  {#if error && !head}
    <CatalogState error title="This playlist is out of reach" detail={error} action={() => { epoch++; }} />
  {:else if head}
    {@const playlist = head}
    <Column width={PAGE_WIDTH} height={SCREEN.height} gap={0} scroll="none" selected={0}>
    <view width={PAGE_WIDTH} height={270} forwardFocus={0}>
      <Row x={HEAD_X} y={170} width={PAGE_WIDTH - HEAD_X} height={64} gap={14} scroll="none">
        <Button id="playlist-play" label={busy ? "Starting…" : "Play"} icon="play" primary autofocus onPress={() => void playMusic({ playlist: id }, { key: id })} />
        <Button id="playlist-shuffle" label="Shuffle" icon="shuffle" onPress={() => void playMusic({ playlist: id }, { shuffle: true, key: id })} />
        {#if mine}
          {#if playlist.smart}
            <Button id="playlist-rules" label="Edit rules" icon="sliders-horizontal" quiet onPress={() => { editingRules = true; }} />
          {/if}
          <Button id="playlist-share" label={playlist.shares.length ? `Shared · ${playlist.shares.length}` : "Share"} icon="share-network" quiet onPress={() => void share()} />
          <Button id="playlist-rename" label="Rename" icon="pencil-simple" quiet onPress={rename} />
          <Button id="playlist-delete" label="Delete" icon="trash" quiet onPress={remove} />
        {:else}
          <Button id="playlist-copy" label="Save a copy" icon="copy" quiet onPress={saveCopy} />
          <Button id="playlist-leave" label="Remove from my playlists" icon="sign-out" quiet onPress={leave} />
        {/if}
      </Row>
      <!-- After the row, so the wrapper's focus goes to the row. -->
      {@render cover(playlist)}
      <text x={HEAD_X} y={44} width={PAGE_WIDTH - HEAD_X - 64} contain="width" maxLines={1} fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3} skipFocus>
        {[playlist.smart ? "SMART PLAYLIST" : "PLAYLIST", !mine && playlist.owner ? `${whose(playlist).toUpperCase()}, SHARED WITH YOU ${playlist.access === "EDIT" ? "TO EDIT" : "TO LISTEN TO"}` : ""].filter(Boolean).join("  ·  ")}
      </text>
      <text x={HEAD_X} y={80} width={PAGE_WIDTH - HEAD_X - 64} contain="width" maxLines={1} fontSize={type.heading} fontWeight={weight.bold} skipFocus>{playlist.title}</text>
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
