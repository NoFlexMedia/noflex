<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Archive from "phosphor-svelte/lib/Archive";
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import Box from "phosphor-svelte/lib/BoxArrowUp";
  import CalendarDots from "phosphor-svelte/lib/CalendarDots";
  import FileZip from "phosphor-svelte/lib/FileZip";
  import Heart from "phosphor-svelte/lib/Heart";
  import LinkSimple from "phosphor-svelte/lib/LinkSimple";
  import MinusCircle from "phosphor-svelte/lib/MinusCircle";
  import PlusSquare from "phosphor-svelte/lib/PlusSquare";
  import Trash from "phosphor-svelte/lib/Trash";
  import TrashSimple from "phosphor-svelte/lib/TrashSimple";
  import { onDestroy } from "svelte";
  import { goto, pushState, replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import { MovePhotosToLockedFolderStore, PhotoLockedFolderStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import * as act from "$lib/photos/actions.js";
  import { Selection } from "$lib/photos/selection.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt, confirmAction, toast } from "$lib/ui.svelte.js";
  import ActionBar from "./ActionBar.svelte";
  import AlbumPicker from "./AlbumPicker.svelte";
  import EditDialog from "./EditDialog.svelte";
  import LinkSheet from "./LinkSheet.svelte";
  import TimelineView from "./Timeline.svelte";
  import UnlockDialog from "./UnlockDialog.svelte";
  import Viewer from "./Viewer.svelte";
  import { downloadPhotos } from "./download.js";

  /**
   * A timeline of photos to pick from and act on, with the viewer over it.
   * `timeline` is a `Timeline`; `kind` says which, and so what can be done:
   * "timeline", "favorites", "archive", "trash", "album" (with `album`, a
   * `PhotoAlbumCard`) or "partner". Only the viewer's own photos change;
   * others' are only saved. `ownerName(id)` names whoever shared a photo;
   * `onchanged()` follows anything that changes counts. With `addTo` (an
   * album's `{ id, title }`), picking is for adding to it, and `onadded()`
   * follows.
   * `social` (`{ albumId, changed }`) gives an album's viewer its likes and
   * comments, read again whenever `changed` does.
   * A list's page (`kind` "person", "place" or "map", over a `ListTimeline`)
   * may pass its own `selection` to read what's picked, `more` actions for
   * the bar (as `ActionBar` takes them, before Move to trash), and `choosing`
   * for a pick of its own: a tap picks, and the bar stands aside.
   */
  let { timeline, kind = "timeline", album = null, ownerName = null, onchanged = null, addTo = null, onadded = null, social = null, selection = new Selection(), more = [], choosing = false } = $props();
  let busy = $state(false);
  let picking = $state(false);
  let linking = $state(false);
  let editing = $state([]);
  let editOpen = $state(false);

  let me = $derived(app.viewer?.id);
  const own = (tile) => tile.ownerId === me;
  let chosen = $derived(selection.active ? timeline.assets.filter((tile) => selection.has(tile.workId)) : []);
  let mine = $derived(chosen.filter(own));

  /** Whether a photo still belongs in this view after a change. */
  function belongs(tile) {
    if (kind === "trash") return tile.trashedAt != null;
    if (tile.trashedAt) return false;
    if (kind === "favorites") return tile.favorite;
    if (kind === "archive") return tile.archived;
    if (kind === "timeline") return !tile.archived;
    return true;
  }

  function settle(changed) {
    timeline.apply(changed, belongs);
    selection.forget(changed.filter((tile) => !belongs(tile)).map((tile) => tile.workId));
    onchanged?.();
  }

  /** Run `task` on the picked photos of the viewer's own, saying when others were left. */
  async function onOwn(task, done) {
    const ids = mine.map((tile) => tile.workId);
    if (!ids.length) { toast("Only your own photos can be changed here.", "error"); return; }
    busy = true;
    const result = await attempt(() => task(ids));
    busy = false;
    if (result == null) return;
    if (ids.length < chosen.length) toast(`${chosen.length - ids.length} of them aren’t yours, so they’re as they were.`);
    done?.(result, ids);
  }

  const favoriteAll = () => onOwn((ids) => act.setFavorite(ids, !mine.every((tile) => tile.favorite)), settle);
  const archiveAll = (archived) => onOwn((ids) => act.setArchived(ids, archived), (changed) => {
    settle(changed);
    toast(archived ? `Archived ${changed.length}` : `Back in the timeline: ${changed.length}`, "success");
  });
  const trashAll = () => onOwn((ids) => act.trash(ids), (changed) => {
    settle(changed);
    toast(`Moved ${changed.length} to the trash`, "info", { label: "Undo", run: () => attempt(() => act.restore(changed.map((t) => t.workId))).then((back) => back && timeline.refresh()) });
  });
  const restoreAll = () => onOwn((ids) => act.restore(ids), (changed) => { settle(changed); toast(`Restored ${changed.length}`, "success"); });
  async function deleteAll() {
    const ok = await confirmAction({ title: `Delete ${mine.length} for good?`, message: "They’re gone from your library and your storage at once, and can’t be brought back.", confirmLabel: "Delete for good", danger: true });
    if (ok) onOwn((ids) => act.deleteForever(ids), (gone) => { timeline.drop(gone); selection.forget(gone); onchanged?.(); });
  }
  async function removeFromAlbum() {
    busy = true;
    const ids = chosen.map((tile) => tile.workId);
    const done = await attempt(() => act.removeFromAlbum(album.id, ids));
    busy = false;
    if (!done) return;
    // Only what the viewer may take out went; read the album again.
    selection.clear();
    await timeline.refresh();
    onchanged?.();
  }
  /** Save the picked photos as one zip, streamed from the server. */
  async function downloadAll() {
    busy = true;
    await attempt(() => downloadPhotos({ workIds: chosen.map((tile) => tile.workId) }, { others: chosen.some((tile) => !own(tile)) }));
    busy = false;
  }

  /**
   * A month or a day as a zip. The server reads a month of the viewer's own
   * timeline itself; anywhere else it's the month's photos as loaded.
   */
  const downloadGroup = (what) => {
    const ids = new Set(what.workIds);
    const others = timeline.assets.some((tile) => ids.has(tile.workId) && !own(tile));
    return attempt(() => downloadPhotos(kind === "timeline" && what.month ? { month: what.month } : { workIds: what.workIds }, { others }));
  };

  let actions = $derived.by(() => {
    const list = [];
    const ownAny = mine.length > 0;
    if (kind === "trash") {
      list.push({ key: "restore", label: "Restore", icon: ArrowCounterClockwise, run: restoreAll });
      list.push({ key: "delete", label: "Delete for good", icon: TrashSimple, run: deleteAll, danger: true });
      return list;
    }
    if (ownAny) list.push({ key: "favorite", label: mine.every((tile) => tile.favorite) ? "Unfavorite" : "Favorite", icon: Heart, run: favoriteAll });
    if (ownAny && kind !== "partner") list.push({ key: "album", label: "Add to album", icon: PlusSquare, run: () => (picking = true) });
    if (ownAny && kind !== "album") list.push({ key: "link", label: "Share by link", icon: LinkSimple, run: () => (linking = true) });
    list.push({ key: "download", label: "Download as zip", icon: FileZip, run: downloadAll });
    if (ownAny) list.push({ key: "edit", label: "Edit date and place", icon: CalendarDots, run: () => { editLocation = null; editing = mine; editOpen = true; } });
    if (kind === "album" && album && album.access !== "VIEWER") list.push({ key: "remove", label: "Remove from album", icon: MinusCircle, run: removeFromAlbum });
    list.push(...more);
    if (ownAny && kind === "archive") list.push({ key: "unarchive", label: "Unarchive", icon: Box, run: () => archiveAll(false) });
    else if (ownAny && kind !== "album") list.push({ key: "archive", label: "Archive", icon: Archive, run: () => archiveAll(true) });
    if (ownAny) list.push({ key: "trash", label: "Move to trash", icon: Trash, run: trashAll, danger: true });
    return list;
  });

  // ---- Viewing: a history entry of its own, so Back closes it ----
  let viewing = $derived(page.state.photo ?? null);
  const openPhoto = (asset) => pushState("", { photo: asset.workId });
  const stepTo = (id) => replaceState("", { photo: id });
  const closePhoto = () => history.back();

  /** One photo, from the viewer: the same actions on just it. */
  async function viewerAct(action, tile, detail) {
    const ids = [tile.workId];
    const step = () => {
      const list = timeline.assets;
      const at = list.findIndex((each) => each.workId === tile.workId);
      return list[at + 1]?.workId ?? list[at - 1]?.workId ?? null;
    };
    const leave = (changed) => {
      const next = changed.every(belongs) ? null : step();
      settle(changed);
      if (!changed.every(belongs)) { if (next) stepTo(next); else closePhoto(); }
    };
    if (action === "favorite") { const r = await attempt(() => act.setFavorite(ids, !tile.favorite)); if (r) settle(r); }
    else if (action === "archive") { const r = await attempt(() => act.setArchived(ids, !tile.archived)); if (r) { leave(r); toast(tile.archived ? "Unarchived" : "Archived", "success"); } }
    else if (action === "trash") { const r = await attempt(() => act.trash(ids)); if (r) { leave(r); toast("Moved to the trash"); } }
    else if (action === "restore") { const r = await attempt(() => act.restore(ids)); if (r) { leave(r); toast("Restored", "success"); } }
    else if (action === "album") { picked = ids; picking = true; }
    else if (action === "edit") { editLocation = detail?.location ?? null; editing = [tile]; editOpen = true; }
  }
  let picked = $state(null);
  $effect(() => { if (!picking) picked = null; });
  let editLocation = $state(null);
  function viewerActions(tile) {
    if (!tile || !own(tile)) return [];
    if (kind === "trash") return ["restore"];
    return ["favorite", "album", "edit", "archive", "trash"];
  }

  async function addPicked() {
    busy = true;
    const ids = mine.map((tile) => tile.workId);
    const done = await attempt(() => act.addToAlbum(addTo.id, ids), `Added ${ids.length} to ${addTo.title}`);
    busy = false;
    if (done) { selection.clear(); onadded?.(); }
  }

  // Choosing for an album starts with picking.
  $effect(() => { if (addTo) selection.clear(); });

  // ---- Moving one into the Locked Folder, unlocking it first if need be ----
  let viewerElement = $state(null);
  let unlockOpen = $state(false);
  let pendingMove = null;
  let viewingOwn = $derived.by(() => {
    const tile = viewing ? timeline.assets.find((each) => each.workId === viewing) : null;
    return !!tile && own(tile) && kind !== "trash";
  });
  async function moveToLocked(id) {
    const folder = await attempt(() => request(new PhotoLockedFolderStore()));
    if (!folder) return;
    const state = folder.photoLockedFolder;
    if (!state.setUp) {
      toast("Set up your Locked Folder first.", "info", { label: "Set up", run: () => goto("/photos/locked") });
      return;
    }
    if (!state.unlockedUntil) {
      pendingMove = id;
      unlockOpen = true;
      return;
    }
    await finishMove(id);
  }
  async function finishMove(id) {
    const assets = timeline.assets;
    const index = assets.findIndex((asset) => asset.workId === id);
    const moved = await attempt(() => request(new MovePhotosToLockedFolderStore(), { workIds: [id] }), "Moved to your Locked Folder");
    if (!moved) return;
    const next = assets[index + 1] ?? assets[index - 1];
    if (next) stepTo(next.workId);
    else closePhoto();
    timeline.drop([id]);
    selection.forget([id]);
    onchanged?.();
  }

  function keydown(event) {
    if (event.key === "Escape" && selection.active && !viewing && !event.defaultPrevented) {
      selection.clear();
      event.preventDefault();
    }
  }
  $effect(() => timeline.followLive());
  onDestroy(() => timeline.dispose());
</script>

<svelte:window onkeydown={keydown} />

<TimelineView {timeline} onopen={addTo || choosing ? (asset) => selection.toggle(asset.workId, timeline.assets.map((tile) => tile.workId)) : openPhoto} {selection} picking={!!addTo || choosing} {ownerName} ondownload={addTo ? null : downloadGroup} />

{#if addTo}
  <div class="adding" role="toolbar" aria-label={`Add to ${addTo.title}`}>
    <span><strong>{selection.size ? `${selection.size} selected` : "Pick photos"}</strong> to add to {addTo.title}</span>
    <a class="btn ghost sm" href={`/photos/albums/${addTo.id}`}>Cancel</a>
    <button class="btn primary sm" type="button" disabled={!mine.length || busy} onclick={addPicked}>{#if busy}<span class="spinner sm"></span>{/if}Add</button>
  </div>
{:else if selection.active && !choosing}
  <ActionBar count={selection.size} {actions} {busy} onclear={() => selection.clear()} />
{/if}

{#if viewing}
  <Viewer assets={timeline.assets} id={viewing} onclose={closePhoto} onstep={stepTo} actions={viewerActions} onaction={viewerAct} onmove={viewingOwn ? moveToLocked : null} {social} bind:element={viewerElement} onedited={(asset) => timeline.reload(asset.takenMonth)} />
{/if}

<AlbumPicker bind:open={picking} ids={picked ?? mine.map((tile) => tile.workId)} ondone={() => { if (!picked) selection.clear(); onchanged?.(); }} />
<LinkSheet bind:open={linking} ids={mine.map((tile) => tile.workId)} onchanged={() => selection.clear()} />
<UnlockDialog bind:open={unlockOpen} portal={viewerElement ?? undefined} reason="Unlock it to move this photo there." onunlocked={() => { const id = pendingMove; pendingMove = null; if (id) void finishMove(id); }} />
<EditDialog bind:open={editOpen} assets={editing} location={editLocation} onsaved={(changed) => { timeline.apply(changed, belongs); void timeline.refresh(); }} />

<style>
  .adding { position: fixed; z-index: 60; left: var(--nav-w); right: 0; bottom: 0; display: flex; align-items: center; gap: 10px; padding: 14px var(--gutter); background: rgb(7 8 11 / 0.9); backdrop-filter: blur(22px) saturate(1.5); border-top: 1px solid var(--line); }
  .adding span { flex: 1; color: var(--text-2); }
  .adding strong { color: var(--text); }
  @media (max-width: 759px) { .adding { left: 0; bottom: 64px; padding: 12px 14px; } }
</style>
