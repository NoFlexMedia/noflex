<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { tick } from "svelte";
  import { DropdownMenu } from "bits-ui";
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import Books from "phosphor-svelte/lib/Books";
  import BookmarkSimple from "phosphor-svelte/lib/BookmarkSimple";
  import Broadcast from "phosphor-svelte/lib/Broadcast";
  import CardsThree from "phosphor-svelte/lib/CardsThree";
  import CaretLeft from "phosphor-svelte/lib/CaretLeft";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import Check from "phosphor-svelte/lib/Check";
  import ClockCounterClockwise from "phosphor-svelte/lib/ClockCounterClockwise";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import Heart from "phosphor-svelte/lib/Heart";
  import Flag from "phosphor-svelte/lib/Flag";
  import Info from "phosphor-svelte/lib/Info";
  import Link from "phosphor-svelte/lib/Link";
  import ListNumbers from "phosphor-svelte/lib/ListNumbers";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Play from "phosphor-svelte/lib/Play";
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import Headphones from "phosphor-svelte/lib/Headphones";
  import Plus from "phosphor-svelte/lib/Plus";
  import Sparkle from "phosphor-svelte/lib/Sparkle";
  import Star from "phosphor-svelte/lib/Star";
  import XCircle from "phosphor-svelte/lib/XCircle";
  import Television from "phosphor-svelte/lib/Television";
  import ListPlus from "phosphor-svelte/lib/ListPlus";
  import Queue from "phosphor-svelte/lib/Queue";
  import Radio from "phosphor-svelte/lib/Radio";
  import IntersectThree from "phosphor-svelte/lib/IntersectThree";
  import Shuffle from "phosphor-svelte/lib/Shuffle";
  import Disc from "phosphor-svelte/lib/Disc";
  import Eye from "phosphor-svelte/lib/Eye";
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import MicrophoneStage from "phosphor-svelte/lib/MicrophoneStage";
  import { addToQueue, goToAlbum, goToArtist, playNext, radioFrom, setHidden, shuffle } from "$lib/music/actions.js";
  import { addToMix, mix } from "$lib/music/mix.svelte.js";
  import { whose } from "$lib/music/playlists.js";
  import { isMusic } from "$lib/music/player.svelte.js";
  import { canKeep, keptLine, keptState, removeKept } from "$lib/music/offline/actions.svelte.js";
  import { offline } from "$lib/music/offline/offline.svelte.js";
  import { goto } from "$app/navigation";
  import { CollectionMenuStore, PlaylistMenuStore, SmartMarksForWorkStore, WorkCrumbStore } from "$houdini";
  import { runtime, timecode } from "$format";
  import { deviceId } from "$lib/device.js";
  import { bytes } from "$lib/format.js";
  import { fetchQuery, refetch } from "$lib/graphql.js";
  import { resolvePlayable, subtitleFor } from "$lib/playback.svelte.js";
  import { isBook, markWords, readFraction } from "$lib/books.js";
  import { ensureWatchlist, onWatchlist, toggleWatchlist, watchable } from "$lib/requests.svelte.js";
  import { servers } from "$lib/servers.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { markMorph } from "$lib/transition.js";
  import { attempt } from "$lib/ui.svelte.js";
  import {
    addToLibraryCollection,
    addToPlaylist,
    canReport,
    copyLink,
    exportEdition,
    fileLabel,
    findUpNext,
    firstEdition,
    isContainer,
    MARKABLE_KINDS,
    markState,
    placeOf,
    playTitle,
    resumeAt,
    RESUME_AFTER_MS,
    setWatched,
    started,
    reportProblem,
    startWatchRoom,
    toggleFavorite,
    toggleSmartMark,
    upNextVerb,
    versionsOf,
  } from "$lib/workActions.svelte.js";
  import { managed, workMenu } from "$lib/workMenu.svelte.js";
  import NewListDialog from "$components/detail/NewListDialog.svelte";
  import Dialog from "$components/ui/Dialog.svelte";

  // Kept while the menu animates out, after the request that opened it is done with.
  let request = $state(null);
  let page = $state("main");
  let moved = $state(false);
  let body = $state();
  $effect(() => {
    if (!workMenu.open || !workMenu.request) return;
    request = workMenu.request;
    page = "main";
    moved = false;
  });
  let work = $derived(request?.work);
  let sheet = $derived(!!request?.sheet);
  // Bound both ways, so the menus' own closing (Escape, a click outside) reaches the state cards read.
  const menuOpen = () => workMenu.open && !sheet;
  const sheetOpen = () => workMenu.open && sheet;
  function setOpen(open) { if (!open) workMenu.open = false; }

  // A linked server's title is played and opened from its card; marks, lists and
  // copies would land on this server, which doesn't know it.
  let elsewhere = $derived(!!work?.server);
  const pageOf = (id) => (work.server ? `/works/${id}?server=${work.server.id}` : `/works/${id}`);
  let href = $derived(work ? pageOf(work.id) : "");
  let container = $derived(isContainer(work));
  let resumeMs = $derived(resumeAt(work?.userData));
  let manageable = $derived(app.viewer?.isAdmin && !servers.active && !elsewhere);
  let canMark = $derived(!servers.active && !elsewhere && MARKABLE_KINDS.includes(work?.kind));
  let downloadsAllowed = $derived(app.server?.downloadsAllowed ?? true);
  const thisDevice = deviceId();

  // Read when the menu opens or a page needs it, never per card.
  let upNext = $state(undefined);
  $effect(() => { if (workMenu.open && watchable(work)) ensureWatchlist(); });
  $effect(() => {
    upNext = undefined;
    if (!workMenu.open || !work || !["SERIES", "SEASON"].includes(work.kind)) return;
    let stale = false;
    findUpNext(work.libraryId, work.id).then((found) => { if (!stale) upNext = found.upNext; }, () => { if (!stale) upNext = null; });
    return () => { stale = true; };
  });
  const marks = new SmartMarksForWorkStore();
  $effect(() => { if (workMenu.open && canMark) fetchQuery(marks, { work: work.id }); });
  let workMarks = $derived($marks.variables?.work === work?.id ? $marks.data?.mySmartTranscodeMarks ?? [] : []);
  let markForDevices = $derived(workMarks.find((mark) => !mark.device));
  let markForHere = $derived(workMarks.find((mark) => mark.device?.id === thisDevice));

  // Shelves leave out where a title sits, to stay lean; read it when the menu opens.
  const crumb = new WorkCrumbStore();
  let unplaced = $derived(["SEASON", "EPISODE"].includes(work?.kind) && work.seriesId === undefined);
  $effect(() => { if (workMenu.open && unplaced && !elsewhere) fetchQuery(crumb, { id: work.id }); });
  let place = $derived(placeOf(!unplaced ? work : $crumb.data?.work?.id === work?.id ? $crumb.data.work : null));

  let versions = $state(null);
  const playlists = new PlaylistMenuStore();
  const collections = new CollectionMenuStore();
  async function open(next) {
    if (next === "versions") {
      versions = { loading: true, editions: [], error: "" };
      const id = work.id;
      versionsOf(id).then(
        (editions) => { if (work?.id === id) versions = { loading: false, editions, error: "" }; },
        (cause) => { if (work?.id === id) versions = { loading: false, editions: [], error: cause instanceof Error ? cause.message : String(cause) }; },
      );
    }
    if (next === "playlists") refetch(playlists);
    if (next === "collections") fetchQuery(collections, { library: work.libraryId });
    page = next;
    moved = true;
    await tick();
    // The focused row left with its page: keys carry on from the row that leads back, or the first.
    const into = next === "main" ? body?.querySelector("[data-opens]") : body?.querySelector("[data-back]") ?? body?.querySelector("[role=menuitem]");
    into?.focus();
  }
  // Right opens a page and Left comes back, as they would a submenu beside it.
  function keys(event) {
    if (page !== "main" && event.key === "ArrowLeft") open("main");
    else if (page === "main" && event.key === "ArrowRight" && event.target.closest?.("[data-opens]")) open(event.target.closest("[data-opens]").dataset.opens);
    else return;
    event.preventDefault();
  }

  let newList = $state({ open: false, kind: "playlist" });
  let listWork = $state(null);
  function newListFor(kind) {
    listWork = work;
    newList = { open: true, kind };
  }

  async function playUpNext() {
    const found = upNext ?? (await findUpNext(work.libraryId, work.id).catch(() => null))?.upNext;
    if (found) playTitle(found.work);
  }
  async function watchRoom() {
    const target = work;
    const edition = await attempt(() => firstEdition(target));
    if (edition) startWatchRoom(edition.id);
  }
  async function offlineCopy(format) {
    const target = work;
    const edition = await attempt(() => firstEdition(target));
    if (edition) exportEdition(edition.id, format);
  }
  async function smartMark(device) {
    const target = work;
    // Opened a moment ago, the marks may still be on their way.
    const known = $marks.variables?.work === target.id && $marks.data ? $marks.data : await fetchQuery(marks, { work: target.id }).then(() => $marks.data);
    const mine = known?.mySmartTranscodeMarks ?? [];
    const marked = device ? mine.some((mark) => mark.device?.id === device) : mine.some((mark) => !mark.device);
    if (await toggleSmartMark(target.id, device, marked, known?.myDevices ?? [])) refetch(marks);
  }
  function goToTitle() {
    if (request.card && request.key) markMorph(request.key, work.id, request.card);
    goto(href);
  }

  /**
   * The rows of the page showing, drawn as menu items or as a sheet's buttons.
   * `opens` names a page; `back` leads to the main one; `heading` and `note` are text.
   */
  let rows = $derived.by(() => {
    if (!work) return [];
    if (page === "versions") {
      const list = [{ back: true, label: "Play version" }, { sep: true }];
      if (versions?.loading) list.push({ note: "Finding versions…", busy: true });
      else if (versions?.error) list.push({ note: versions.error });
      else if (!versions?.editions.some((item) => item.files.length)) list.push({ note: "No playable files are attached to this title yet." });
      else for (const { edition, files } of versions.editions) {
        if (!files.length) continue;
        if (versions.editions.length > 1) list.push({ heading: [edition.name, runtime(edition.runtimeMs)].filter(Boolean).join(" · ") });
        for (const file of files) list.push({ label: fileLabel(file, files), detail: [file.container?.toUpperCase(), bytes(file.sizeBytes)].filter(Boolean).join(" · "), run: () => playTitle(work, { editionId: edition.id, mediaFileId: file.id }) });
      }
      return list;
    }
    if (page === "playlists") {
      // The viewer's own, then those shared with them to edit, saying whose.
      const items = [
        ...($playlists.data?.playlists.edges.map((edge) => edge.node) ?? []),
        ...($playlists.data?.sharedPlaylists.edges.map((edge) => edge.node).filter((playlist) => playlist.access === "EDIT") ?? []),
      ];
      return [
        { back: true, label: "Add to playlist" },
        { sep: true },
        ...(items.length ? items.map((playlist) => ({ label: playlist.title, detail: playlist.owner && playlist.access === "EDIT" ? whose(playlist) : null, run: () => addToPlaylist(work.id, playlist) })) : [{ note: $playlists.fetching ? "Loading…" : "No playlists yet" }]),
        { sep: true },
        { icon: Plus, label: "New playlist…", run: () => newListFor("playlist") },
      ];
    }
    if (page === "rate") {
      // Five stars are 2, 4 … 10 out of 10, as every client rates.
      const stars = Math.round((work.userData?.rating ?? 0) / 2);
      return [
        { back: true, label: "Rate" },
        { sep: true },
        ...[5, 4, 3, 2, 1].map((count) => ({ icon: Star, fill: count <= stars, label: `${count} ${count === 1 ? "star" : "stars"}`, detail: count === stars ? "Your rating" : null, run: () => offline.rate(work, count * 2) })),
        ...(stars ? [{ sep: true }, { icon: XCircle, label: "Clear rating", run: () => offline.rate(work, null) }] : []),
      ];
    }
    if (page === "collections") {
      const mine = $collections.variables?.library === work.libraryId ? $collections.data?.collections.edges.map((edge) => edge.node).filter((collection) => !collection.pluginId) ?? [] : [];
      return [
        { back: true, label: "Add to collection" },
        { sep: true },
        ...(mine.length ? mine.map((collection) => ({ label: collection.title, run: () => addToLibraryCollection(work.id, collection) })) : [{ note: $collections.fetching ? "Loading…" : "No collections in this library" }]),
        { sep: true },
        { icon: Plus, label: "New collection…", run: () => newListFor("collection") },
      ];
    }
    const list = [];
    if (isMusic(work) && !elsewhere) {
      // Music's own menu (DESIGN.md Music): the queue, a station, and where the track belongs.
      list.push({ icon: Play, fill: true, label: "Play", run: () => playTitle(work) });
      if (work.kind !== "TRACK") list.push({ icon: Shuffle, label: "Shuffle", run: () => shuffle(work) });
      list.push({ icon: Queue, label: "Play next", run: () => playNext(work) });
      list.push({ icon: ListPlus, label: "Add to queue", run: () => addToQueue(work) });
      // A station is the server's to make.
      if (!offline.away) list.push({ icon: Radio, label: "Start radio", run: () => radioFrom(work) });
      if (!offline.away) list.push({ icon: IntersectThree, label: "Add to mix", detail: mix.seeds.some((seed) => seed.id === work.id) ? "In your mix" : null, run: () => addToMix(work) });
      list.push({ sep: true });
      if (work.kind === "TRACK" && work.parentId) list.push({ icon: Disc, label: "Go to album", run: () => goToAlbum(work) });
      if (work.kind !== "ARTIST") list.push({ icon: MicrophoneStage, label: "Go to artist", run: () => goToArtist(work) });
      if (work.kind !== "TRACK") list.push({ icon: Info, label: work.kind === "ALBUM" ? "Go to album" : "Go to artist", run: goToTitle });
      list.push({ sep: true });
      // Kept for the server while it's away, as listens are.
      list.push({ icon: Heart, fill: !!work.userData?.favorite, label: work.userData?.favorite ? "Remove from favorites" : "Add to favorites", run: () => offline.setFavorite(work, !work.userData?.favorite) });
      const stars = Math.round((work.userData?.rating ?? 0) / 2);
      list.push({ icon: Star, fill: stars > 0, label: "Rate", detail: stars ? `${stars} ${stars === 1 ? "star" : "stars"}` : null, opens: "rate" });
      // Don't play this (DESIGN.md Music): what's picked for the listener passes the track by.
      if (work.kind === "TRACK" && !offline.away) {
        const hidden = !!work.userData?.hidden;
        list.push({ icon: hidden ? Eye : EyeSlash, label: hidden ? "Play this again" : "Don’t play this", run: () => setHidden(work, !hidden) });
      }
      const kept = keptState(work.id);
      const source = offline.sourceFor(work.id);
      if (source) list.push({ icon: XCircle, label: "Remove download", detail: keptLine(kept), run: () => removeKept(source) });
      else if (kept.kind === "reading") list.push({ note: "Getting the download ready…", busy: true });
      else if (canKeep()) list.push({ icon: DownloadSimple, label: "Download", detail: work.kind === "TRACK" && offline.has(work.id) ? "On this device already" : null, run: () => offline.keepWork(work) });
      if (!offline.away) {
        list.push({ icon: CardsThree, label: "Add to playlist", opens: "playlists" });
        list.push({ icon: Link, label: "Copy link", run: () => copyLink(new URL(work.kind === "TRACK" && work.parentId ? pageOf(work.parentId) : href, location.origin).href) });
        if (manageable) list.push({ icon: PencilSimple, label: "Edit details…", run: () => (managed.id = work.id) });
      }
      return list;
    }
    if (container) {
      if (["SERIES", "SEASON"].includes(work.kind)) list.push({ icon: Play, fill: true, label: upNext ? `${upNextVerb(upNext)} ${subtitleFor(upNext.work)}`.trim() : "Play", run: playUpNext });
    } else if (work.kind === "BOOK") {
      list.push({ icon: BookOpen, label: readFraction(work.userData) != null ? "Continue reading" : "Read", run: () => playTitle(work) });
    } else if (work.kind === "AUDIO_BOOK") {
      list.push({ icon: Headphones, label: resumeMs > RESUME_AFTER_MS ? `Resume from ${timecode(resumeMs)}` : "Listen", run: () => playTitle(work) });
      if (resumeMs > RESUME_AFTER_MS) list.push({ icon: ClockCounterClockwise, label: "Listen from the beginning", run: () => playTitle(work, { fromStart: true }) });
    } else {
      list.push({ icon: Play, fill: true, label: resumeMs > RESUME_AFTER_MS ? `Resume from ${timecode(resumeMs)}` : "Play", run: () => playTitle(work) });
      if (resumeMs > RESUME_AFTER_MS) list.push({ icon: ClockCounterClockwise, label: "Play from the beginning", run: () => playTitle(work, { fromStart: true }) });
      if (!elsewhere) list.push({ icon: FilmStrip, label: "Play version…", opens: "versions" });
    }
    if (!elsewhere) {
      list.push({ sep: true });
      list.push(started(work.userData)
        ? { icon: ArrowCounterClockwise, label: markWords(work).undo, detail: work.userData.played ? null : "Clears your progress", run: () => setWatched(work, false) }
        : { icon: Check, label: markWords(work).done, run: () => setWatched(work, true) });
      list.push({ icon: Heart, fill: !!work.userData?.favorite, label: work.userData?.favorite ? "Remove from favorites" : "Add to favorites", run: () => toggleFavorite(work) });
      if (watchable(work) && !servers.active) {
        const saved = onWatchlist(work);
        list.push({ icon: BookmarkSimple, fill: saved, label: saved ? "Remove from watchlist" : "Add to watchlist", run: () => toggleWatchlist(work) });
      }
      list.push({ sep: true });
      list.push({ icon: CardsThree, label: "Add to playlist", opens: "playlists" });
      if (manageable) list.push({ icon: Books, label: "Add to collection", opens: "collections" });
      if (canMark) {
        list.push({ icon: markForDevices ? Check : Sparkle, label: "Mark for smart transcoding", detail: markState(markForDevices) || null, run: () => smartMark(null) });
        if (thisDevice) list.push({ icon: markForHere ? Check : Sparkle, label: "Smart transcode for this device", detail: markState(markForHere) || null, run: () => smartMark(thisDevice) });
      }
      if (!container && !isBook(work)) {
        list.push({ icon: Broadcast, label: "Start a watch room", run: watchRoom });
        if (downloadsAllowed) {
          list.push({ icon: DownloadSimple, label: "Make an offline copy (MP4)", run: () => offlineCopy("MP4") });
          list.push({ icon: DownloadSimple, label: "Make an offline copy (MKV)", run: () => offlineCopy("MKV") });
        }
      }
    }
    list.push({ icon: Link, label: "Copy link", run: () => copyLink(new URL(href, location.origin).href) });
    if (canReport(work, elsewhere)) list.push({ icon: Flag, label: "Report a problem", run: () => reportProblem(work) });
    list.push({ sep: true });
    list.push({ icon: Info, label: "Go to title", run: goToTitle });
    if (place.season) list.push({ icon: ListNumbers, label: "Go to season", run: () => goto(pageOf(place.season)) });
    if (place.show) list.push({ icon: Television, label: "Go to show", run: () => goto(pageOf(place.show)) });
    return list;
  });

  function choose(row) {
    if (row.opens) return open(row.opens);
    if (row.back) return open("main");
    workMenu.open = false;
    row.run();
  }
</script>

{#snippet label(row)}
  {#if row.icon}<row.icon size={17} weight={row.fill ? "fill" : "regular"} />{/if}
  <span>{row.label}{#if row.detail}<small class="detail">{row.detail}</small>{/if}</span>
  {#if row.opens}<CaretRight size={15} class="caret" />{/if}
{/snippet}

<DropdownMenu.Root bind:open={menuOpen, setOpen}>
  <DropdownMenu.Portal>
    <DropdownMenu.Content
      class="nf-menu work-menu"
      customAnchor={request?.anchor}
      align={request?.anchor instanceof Element ? "end" : "start"}
      sideOffset={6}
      collisionPadding={12}
      style="--menu-w: 280px"
      onkeydown={keys}
      onCloseAutoFocus={(event) => { event.preventDefault(); request?.returnTo?.focus({ preventScroll: true }); }}
    >
      <div class="pages" class:moved class:back={page === "main"} bind:this={body}>
        {#if page === "main" && work}
          <div class="head"><strong>{request.heading}</strong>{#if request.line}<small>{request.line}</small>{/if}</div>
          <div class="nf-menu-sep"></div>
        {/if}
        {#each rows as row, index (index)}
          {#if row.sep}<div class="nf-menu-sep"></div>
          {:else if row.heading}<div class="nf-menu-label">{row.heading}</div>
          {:else if row.note}<div class="note">{#if row.busy}<span class="spinner sm"></span>{/if}{row.note}</div>
          {:else if row.back}<DropdownMenu.Item class="nf-menu-item back-row" data-back closeOnSelect={false} onSelect={() => choose(row)}><CaretLeft size={17} /><span>{row.label}</span></DropdownMenu.Item>
          {:else}<DropdownMenu.Item class="nf-menu-item" data-opens={row.opens} closeOnSelect={!row.opens} onSelect={() => choose(row)}>{@render label(row)}</DropdownMenu.Item>
          {/if}
        {/each}
      </div>
    </DropdownMenu.Content>
  </DropdownMenu.Portal>
</DropdownMenu.Root>

<Dialog bind:open={sheetOpen, setOpen} variant="bottom" title={request?.heading ?? ""} description={request?.line || null} width={560}>
  <div class="sheet-rows pages" class:moved class:back={page === "main"}>
    {#each rows as row, index (index)}
      {#if row.sep}<div class="nf-menu-sep"></div>
      {:else if row.heading}<div class="nf-menu-label">{row.heading}</div>
      {:else if row.note}<div class="note">{#if row.busy}<span class="spinner sm"></span>{/if}{row.note}</div>
      {:else if row.back}<button class="nf-menu-item back-row" onclick={() => choose(row)}><CaretLeft size={17} /><span>{row.label}</span></button>
      {:else}<button class="nf-menu-item" onclick={() => choose(row)}>{@render label(row)}</button>
      {/if}
    {/each}
  </div>
</Dialog>

{#if listWork}<NewListDialog bind:open={newList.open} kind={newList.kind} work={listWork} />{/if}

<style>
  .head { display: grid; gap: 1px; padding: 8px 11px 7px; min-width: 0; }
  .head strong { font-size: 0.92rem; font-weight: 650; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .head small { color: var(--text-3); font-size: 0.78rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .note { display: flex; align-items: center; gap: 10px; padding: 9px 11px; color: var(--text-3); font-size: 0.86rem; }
  .pages.moved { animation: page-in 200ms var(--ease-out); }
  .pages.moved.back { animation-name: page-back; }
  @keyframes page-in { from { opacity: 0; transform: translateX(16px); } }
  @keyframes page-back { from { opacity: 0; transform: translateX(-16px); } }
  .pages :global(.caret) { margin-left: -5px; color: var(--text-3); }
  .pages :global(.back-row) { color: var(--text); font-weight: 600; }
  .sheet-rows { display: grid; }
  .sheet-rows .nf-menu-item { width: 100%; min-height: 48px; font-size: 0.96rem; text-align: left; }
  .sheet-rows .nf-menu-item:active { background: var(--surface-3); color: var(--text); }
</style>
