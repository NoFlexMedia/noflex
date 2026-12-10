<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { favoriteLabel, setFavorite } from "$lib/actions.svelte.js";
  import { addToPlaylistMenu, addToQueue, albumOf, artistOf, playNext, radioFrom, rate, setHidden, shuffle, similarTracks, type MusicWork } from "$lib/music/actions.js";
  import { playWork } from "$lib/music/engine.svelte.js";
  import { addToMix } from "$lib/music/mix.svelte.js";
  import { toast } from "$lib/ui.svelte.js";
  import { userDataOf } from "$lib/watch.svelte.js";
  import { closeWorkMenu, openedWorkMenu, type WorkMenuEntry } from "$lib/workMenu.svelte.js";
  import Sheet, { type SheetChoice } from "$components/Sheet.svelte";

  /**
   * Every track, album and artist has the same menu (DESIGN.md Music), held OK
   * or the menu key on its card or row: play it, queue it, start a radio from
   * it, add it to the mix builder or a playlist, list tracks like it, go to
   * its album or artist, and rate it. A track's adds Don't play this (Play
   * this again once it's hidden).
   */
  let { entry, go }: { entry: WorkMenuEntry; go: (path: string) => void } = $props();
  const work = $derived(entry.work as typeof entry.work & MusicWork);
  const known = $derived(userDataOf(work));
  const rating = $derived((known as { rating?: number | null } | null)?.rating ?? null);
  const hidden = $derived(!!(known as { hidden?: boolean } | null)?.hidden);
  const subtitle = $derived([work.kind === "ARTIST" ? "Artist" : work.kind === "ALBUM" ? "Album" : "Track",
    work.musicAlbum?.artistCredit ?? work.musicTrack?.artistCredit ?? ""].filter(Boolean).join(" · "));
  let page = $state<"actions" | "rate">("actions");

  const actions = $derived.by(() => {
    const list: SheetChoice[] = [{ value: "play", id: "music-menu-play", label: "Play" }];
    if (work.kind !== "TRACK") list.push({ value: "shuffle", label: "Shuffle" });
    list.push({ value: "next", label: "Play next" }, { value: "queue", label: "Add to queue" }, { value: "radio", label: "Start radio" }, { value: "mix", label: "Add to mix" },
      { value: "playlist", label: "Add to playlist", more: true });
    if (work.kind === "TRACK") list.push({ value: "similar", label: "Similar tracks", more: true });
    if (work.kind === "TRACK" && albumOf(work)) list.push({ value: "album", label: "Go to album" });
    if (work.kind !== "ARTIST") list.push({ value: "artist", label: "Go to artist" });
    if (work.kind === "ALBUM") list.push({ value: "title", label: "Go to album" });
    if (work.kind === "ARTIST") list.push({ value: "title", label: "Go to artist" });
    list.push({ value: "rate", label: "Rate", hint: rating ? `Rated ${stars(rating / 2)}` : undefined, more: true });
    list.push({ value: "favorite", label: favoriteLabel(known) });
    if (work.kind === "TRACK") list.push(hidden ? { value: "hide", label: "Play this again" } : { value: "hide", label: "Don’t play this", hint: "Radios, mixes and autoplay pass it by" });
    return list.map((item) => ({ ...item, on: false }));
  });
  // The atlas has no star glyph, so a rating reads in words.
  const stars = (count: number) => `${Math.round(count)} of 5`;
  const ratings: SheetChoice[] = $derived([5, 4, 3, 2, 1].map((count) => ({ value: String(count), label: `${count} ${count === 1 ? "star" : "stars"}`, on: rating != null && Math.round(rating / 2) === count }))
    .concat(rating != null ? [{ value: "clear", label: "Clear rating", on: false }] : []));

  const isOpen = () => openedWorkMenu() === entry;
  function dismiss(): boolean {
    if (!isOpen()) return false;
    closeWorkMenu();
    return true;
  }

  function act(run: () => Promise<unknown> | void) {
    if (dismiss()) void run();
  }

  function pick(value: string) {
    if (!isOpen()) return;
    const target = work;
    if (page === "rate") { act(() => rate(target.id, value === "clear" ? null : Number(value))); return; }
    switch (value) {
      case "play": act(() => playWork(target)); break;
      case "shuffle": act(() => shuffle(target)); break;
      case "next": act(() => playNext(target)); break;
      case "queue": act(() => addToQueue(target)); break;
      case "radio": act(() => radioFrom(target)); break;
      case "mix": act(() => { addToMix(target as never); }); break;
      case "playlist": act(() => addToPlaylistMenu(target as never)); break;
      case "similar": act(() => similarTracks(target as never)); break;
      case "album": { const album = albumOf(target); if (album) go(`/works/${album}`); break; }
      case "title": go(`/works/${target.id}`); break;
      case "artist":
        void artistOf(target).then((id) => { if (id) go(`/works/${id}`); else toast("This artist isn’t in the library."); },
          (cause) => toast(cause instanceof Error ? cause.message : String(cause), "error"));
        break;
      case "rate": page = "rate"; break;
      case "hide": { const hide = !hidden; act(() => setHidden(target, hide)); break; }
      case "favorite": {
        const added = !known?.favorite;
        act(() => setFavorite(target, added).then((done) => { if (done) toast(added ? "Added to favorites" : "Removed from favorites", "success"); }));
        break;
      }
    }
  }
</script>

<Sheet title={page === "rate" ? "Rate" : work.title} subtitle={page === "rate" ? work.title : subtitle}
  {page} choices={page === "rate" ? ratings : actions} value={page === "rate" ? String(Math.round((rating ?? 10) / 2)) : "play"}
  onPick={pick} onDismiss={() => { if (!isOpen()) return; if (page === "rate") page = "actions"; else dismiss(); }} />
