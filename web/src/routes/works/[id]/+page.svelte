<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import { replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import Check from "phosphor-svelte/lib/Check";
  import Sparkle from "phosphor-svelte/lib/Sparkle";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import Heart from "phosphor-svelte/lib/Heart";
  import Books from "phosphor-svelte/lib/Books";
  import BookmarkSimple from "phosphor-svelte/lib/BookmarkSimple";
  import Broadcast from "phosphor-svelte/lib/Broadcast";
  import CardsThree from "phosphor-svelte/lib/CardsThree";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import ClosedCaptioning from "phosphor-svelte/lib/ClosedCaptioning";
  import ClockCounterClockwise from "phosphor-svelte/lib/ClockCounterClockwise";
  import DotsThree from "phosphor-svelte/lib/DotsThree";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import Flag from "phosphor-svelte/lib/Flag";
  import Info from "phosphor-svelte/lib/Info";
  import Link from "phosphor-svelte/lib/Link";
  import ListNumbers from "phosphor-svelte/lib/ListNumbers";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Play from "phosphor-svelte/lib/Play";
  import Plus from "phosphor-svelte/lib/Plus";
  import SpeakerHigh from "phosphor-svelte/lib/SpeakerHigh";
  import Star from "phosphor-svelte/lib/Star";
  import Television from "phosphor-svelte/lib/Television";
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import {
    CachePolicy,
    CollectionMenuStore,
    DiscoverTitleStore,
    SmartMarksForWorkStore,
    MediaFilesStore,
    PlaylistMenuStore,
    ServerInfoStore,
    WorkCrumbStore,
  } from "$houdini";
  import { tilt } from "$lib/actions/index.js";
  import { clientCapabilities } from "$codecs";
  import { endsAt, runtime, techBadges, timecode, titleCase, versionLabel } from "$format";
  import { bytes, count } from "$lib/format.js";
  import { failure, fetchQuery, refetch, request } from "$lib/graphql.js";
  import { discovery, ensureWatchlist, idInputs, onWatchlist, toggleWatchlist, watchable } from "$lib/requests.svelte.js";
  import { ambientColor, pickImage } from "$lib/images.js";
  import { isBook } from "$lib/books.js";
  import { player, playWork, subtitleFor } from "$lib/playback.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { deviceId } from "$lib/device.js";
  import { servers } from "$lib/servers.svelte.js";
  import { audioChoices, preferredAudio, preferredSubtitle, subtitleChoices } from "$tracks";
  import { ambient, poll } from "$lib/ui.svelte.js";
  import {
    addToLibraryCollection,
    addToPlaylist,
    canReport,
    copyLink,
    exportEdition,
    fileLabel,
    findUpNext,
    isContainer as containerKind,
    isMultiPart,
    MARKABLE_KINDS,
    markState,
    onlyParts,
    placeOf,
    reportProblem,
    resumeAt,
    RESUME_AFTER_MS,
    setWatched,
    startWatchRoom,
    toggleFavorite as flipFavorite,
    toggleSmartMark,
    upNextVerb,
    watchMarks,
  } from "$lib/workActions.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import BookDetail from "$components/books/BookDetail.svelte";
  import AlbumPage from "$components/music/AlbumPage.svelte";
  import OfflinePage from "$components/music/offline/OfflinePage.svelte";
  import { offline } from "$lib/music/offline/offline.svelte.js";
  import ArtistPage from "$components/music/ArtistPage.svelte";
  import State from "$components/State.svelte";
  import AdminSheet from "$components/detail/AdminSheet.svelte";
  import Attributions from "$components/detail/Attributions.svelte";
  import Children from "$components/detail/Children.svelte";
  import Credits from "$components/detail/Credits.svelte";
  import NewListDialog from "$components/detail/NewListDialog.svelte";
  import TechSpecs from "$components/detail/TechSpecs.svelte";
  import Franchise from "$components/discover/Franchise.svelte";
  import Seasons from "$components/discover/Seasons.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";
  import Select from "$components/ui/Select.svelte";
  import Tip from "$components/ui/Tip.svelte";
  import { DropdownMenu } from "bits-ui";

  let { data: route } = $props();
  // Admin tools act on the server this page came from, where this user isn't known to be one.
  let manageable = $derived(app.viewer.isAdmin && !servers.active);

  let detail = $derived(route.detail);
  let work = $derived($detail.data?.work);
  // With the server away, an album or artist kept here opens from the device.
  let keptAlbum = $derived(offline.away ? offline.library.albums.find((album) => album.id === page.params.id) : null);
  let keptArtist = $derived(offline.away && !keptAlbum ? offline.library.artists.find((artist) => artist.id === page.params.id) : null);
  // A match brings cast and tags as well as the card's fields.
  let wasIndexing = false;
  $effect(() => {
    const indexing = !!work?.indexing;
    if (wasIndexing && !indexing) untrack(() => refetch(detail));
    wasIndexing = indexing;
  });
  let editions = $derived($detail.data?.editions ?? []);
  let userData = $derived(work?.userData);

  let editionId = $state("");
  $effect(() => { if (!editions.some((edition) => edition.id === editionId)) editionId = editions[0]?.id ?? ""; });
  let edition = $derived(editions.find((item) => item.id === editionId));
  // Versions come best for this browser first, so the one shown chosen is the one it plays best.
  const media = new MediaFilesStore();
  let browser = $state(null);
  clientCapabilities().then((profile) => { browser = profile; }, () => { browser = undefined; });
  $effect(() => { if (editionId && browser !== null && !isBook(work)) fetchQuery(media, { edition: editionId, bestFor: browser }); });
  let mediaFiles = $derived(editionId && $media.variables?.edition === editionId ? $media.data?.mediaFiles ?? [] : []);
  let mediaId = $state("");
  let multiPart = $derived(isMultiPart(mediaFiles));
  $effect(() => { if (!mediaFiles.some((file) => file.id === mediaId)) mediaId = mediaFiles[0]?.id ?? ""; });
  // Only what the viewer picked here is passed on: whatever plays it, a Cast
  // device included, otherwise picks the version and tracks that suit it best.
  let versionPicked = $state(false);
  $effect(() => { editionId; versionPicked = false; });
  let mediaFile = $derived(mediaFiles.find((file) => file.id === mediaId));

  // What to start with, seeded from the viewer's preferences for each file.
  let audioStreams = $derived(mediaFile?.probe?.audio ?? []);
  let subtitleTracks = $derived(mediaFile?.subtitleTracks ?? []);
  let audioChoice = $state("");
  let subtitleChoice = $state("off");
  let seeded = { audio: "", subtitle: "off" };
  $effect(() => {
    if (!mediaId) return;
    const audio = preferredAudio(audioStreams, app.playbackPrefs);
    const subtitle = preferredSubtitle(subtitleTracks, app.playbackPrefs);
    seeded = { audio: audio == null ? "" : String(audio), subtitle: subtitle == null ? "off" : String(subtitle) };
    audioChoice = seeded.audio;
    subtitleChoice = seeded.subtitle;
  });
  let chosenAudio = $derived(audioChoice === "" ? null : audioStreams[Number(audioChoice)]);

  const parent = new WorkCrumbStore();
  const grandparent = new WorkCrumbStore();
  let parentId = $derived(work?.parentId);
  $effect(() => { if (parentId) fetchQuery(parent, { id: parentId }); });
  let parentWork = $derived(parentId && $parent.data?.work?.id === parentId ? $parent.data.work : null);
  let grandparentId = $derived(parentWork?.parentId);
  $effect(() => { if (grandparentId) fetchQuery(grandparent, { id: grandparentId }); });
  let grandparentWork = $derived(grandparentId && $grandparent.data?.work?.id === grandparentId ? $grandparent.data.work : null);

  // ---- smart transcoding marks --------------------------------------------
  // Marks live on the home server, like the devices they name.
  const smartMarks = new SmartMarksForWorkStore();
  const thisDevice = deviceId();
  let canMark = $derived(!servers.active && MARKABLE_KINDS.includes(work?.kind));
  let workMarks = $derived($smartMarks.data?.mySmartTranscodeMarks ?? []);
  let markedForDevices = $derived(workMarks.some((mark) => !mark.device));
  let markedForHere = $derived(workMarks.some((mark) => mark.device?.id === thisDevice));
  let stateForDevices = $derived(markState(workMarks.find((mark) => !mark.device)));
  let stateForHere = $derived(markState(workMarks.find((mark) => mark.device?.id === thisDevice)));
  $effect(() => {
    if (!workMarks.some((mark) => mark.state === "WAITING" || mark.state === "PREPARING")) return;
    const store = smartMarks;
    return poll(() => refetch(store), 5000);
  });
  $effect(() => { if (canMark && work?.id) fetchQuery(smartMarks, { work: work.id }); });

  async function toggleMark(device) {
    const marked = device ? markedForHere : markedForDevices;
    if (await toggleSmartMark(work.id, device, marked, $smartMarks.data?.myDevices ?? [])) refetch(smartMarks);
  }

  // A new playlist or collection, with this title in it.
  let newList = $state({ open: false, kind: "playlist" });

  const playlists = new PlaylistMenuStore();
  $effect(() => { fetchQuery(playlists); });
  const collections = new CollectionMenuStore();
  let libraryId = $derived(work?.libraryId);
  $effect(() => { if (manageable && libraryId) fetchQuery(collections, { library: libraryId }); });

  // Whichever server this title is on decides, so this asks the active one rather than reading the session.
  const info = new ServerInfoStore();
  $effect(() => { fetchQuery(info); });
  let downloadsAllowed = $derived($info.data?.serverInfo.downloadsAllowed ?? true);

  // What the discovery providers know of it: a series' missing seasons, a film's collection.
  let outside = $state.raw(null);
  let canWatchlist = $derived(!servers.active && watchable(work));
  $effect(() => { if (canWatchlist) ensureWatchlist(); });
  $effect(() => {
    outside = null;
    const ids = idInputs(work?.externalIds);
    if (!discovery.enabled || servers.active || !ids.length || !["MOVIE", "SERIES"].includes(workKind)) return;
    let stale = false;
    request(new DiscoverTitleStore(), { kind: workKind, ids }).then((data) => { if (!stale) outside = data.discoverTitle; }, () => {});
    return () => { stale = true; };
  });

  let adminOpen = $state(false);
  // A problem report's shortcut opens this sheet: `?manage` once the title is
  // here, dropped from the address so a reload or Back doesn't open it again.
  $effect(() => {
    if (!manageable || !work || !page.url.searchParams.has("manage")) return;
    untrack(() => {
      adminOpen = true;
      const url = new URL(page.url);
      url.searchParams.delete("manage");
      replaceState(url, page.state);
    });
  });
  let expanded = $state(false);
  let heartBurst = $state(0);
  let isContainer = $derived(containerKind(work));
  let resumeMs = $derived(resumeAt(userData));
  let duration = $derived(edition?.runtimeMs ?? work?.runtimeMs ?? 0);
  let progress = $derived(duration && resumeMs ? Math.min(1, resumeMs / duration) : 0);
  // A film or an episode with a file plays on from where the viewer left it,
  // so when it would end counts from there.
  let playable = $derived(["MOVIE", "EPISODE"].includes(work?.kind) && editions.length > 0);
  let clock = $state(Date.now());
  $effect(() => {
    if (!playable) return;
    const tick = setInterval(() => (clock = Date.now()), 30_000);
    return () => clearInterval(tick);
  });
  let ends = $derived(playable && duration ? endsAt(duration - resumeMs, clock) : "");
  let crumbs = $derived([grandparentWork, parentWork].filter(Boolean));
  let place = $derived(placeOf(work));
  let backdropWork = $derived(pickImage(work?.images, "backdrop") ? work : crumbs.findLast((item) => pickImage(item.images, "backdrop")) ?? work);

  // For a show or season, the episode to start from: in progress first,
  // then the first unwatched, else the very first (a rewatch).
  let upNext = $state(null);
  // Per season id: episode count and how many are watched, for the season tiles.
  let seasonStats = $state({});
  let workId = $derived(work?.id);
  let workKind = $derived(work?.kind);
  // Set when this title's episodes were marked in bulk, to read them again past the cache.
  let bulkMarked = $state(null);
  // An episode marked from its menu is in the cache already: count again, keeping what shows meanwhile.
  let marksSeen = watchMarks.version;
  $effect(() => {
    const again = bulkMarked?.id === workId;
    const remarked = watchMarks.version !== marksSeen;
    marksSeen = watchMarks.version;
    const policy = again ? CachePolicy.NetworkOnly : CachePolicy.CacheAndNetwork;
    if (!again && !remarked) { upNext = null; seasonStats = {}; }
    if (!workId || !["SERIES", "SEASON"].includes(workKind)) return;
    let stale = false;
    findUpNext(libraryId, workId, policy).then((found) => {
      if (stale) return;
      seasonStats = found.seasonStats;
      upNext = found.upNext;
    }, () => {});
    return () => { stale = true; };
  });

  $effect(() => {
    // Books, albums and artists tint the page from their own art.
    if (isBook(work) || work?.kind === "ALBUM" || work?.kind === "ARTIST") return;
    const url = pickImage(backdropWork?.images, "backdrop") ?? pickImage(backdropWork?.images, "poster");
    if (!url) { ambient.color = null; return; }
    let stale = false;
    ambientColor(url).then((color) => { if (!stale) ambient.color = color; });
    return () => { stale = true; ambient.color = null; };
  });

  let credits = $derived($detail.data?.work?.credits ?? []);
  let tags = $derived($detail.data?.work?.tags ?? []);
  let parental = $derived(tags.find((tag) => tag.namespace === "parental")?.display);
  let genres = $derived(tags.filter((tag) => tag.namespace === "genre").map((tag) => tag.display));

  function play(fromStart = false, positionMs = undefined) {
    // Track indexes belong to the file shown, so picking a track pins that file too.
    const pinned = versionPicked || audioChoice !== seeded.audio || subtitleChoice !== seeded.subtitle;
    return playWork(work, {
      editionId,
      fromStart,
      positionMs,
      ...(pinned ? { mediaFileId: mediaId, audioStream: audioChoice === "" ? undefined : Number(audioChoice), subtitleIndex: subtitleChoice === "off" ? null : Number(subtitleChoice) } : {}),
    });
  }

  function toggleFavorite() {
    if (!userData.favorite) heartBurst++;
    flipFavorite(work);
  }

  let playedPop = $state(0);
  /** Unwatched, a title starts over: its place goes too. */
  async function markWatched(played) {
    if (played) playedPop++;
    if ((await setWatched(work, played)) && isContainer) bulkMarked = { id: work.id };
  }

  /** A season's episodes all go with it, on the server. */
  async function markSeason(season, played) {
    if (await setWatched(season, played, played ? "Season marked as watched" : "Season marked as unwatched")) bulkMarked = { id: work.id };
  }
</script>

<svelte:head><title>{work?.title ?? keptAlbum?.title ?? keptArtist?.name ?? "Loading"} · NoFlex</title></svelte:head>

{#if keptAlbum || keptArtist}
  <OfflinePage album={keptAlbum} artist={keptArtist} />
{:else if $detail.fetching && !$detail.data}
  <div class="page detail">
    <div class="layout" aria-hidden="true">
      <div class="poster-col"><div class="poster skeleton"></div></div>
      <div class="info">
        <div class="skeleton bar eyebrow-skel"></div>
        <div class="skeleton bar title-skel"></div>
        <div class="skeleton bar meta-skel"></div>
        <div class="skeleton bar overview-skel"></div>
        <div class="actions"><div class="skeleton play-skel"></div>{#each [0, 1, 2] as _}<div class="skeleton lg-icon"></div>{/each}</div>
      </div>
    </div>
  </div>
{:else if failure($detail) && !work}
  <div class="page"><State kind="error" title="Couldn’t open this title" message={failure($detail)} action={() => refetch(detail)} /></div>
{:else if !work}
  <div class="page"><State icon={MagnifyingGlass} title="This title isn’t here" message="It may have been removed, or you don’t have access to its library."><a class="btn sm" href="/">Go home</a></State></div>
{:else if isBook(work)}
  <BookDetail {work} {editions} onchanged={() => refetch(detail)} />
{:else if work.kind === "ALBUM"}
  <AlbumPage {work} />
{:else if work.kind === "ARTIST"}
  <ArtistPage {work} />
{:else}
  <div class="backdrop" aria-hidden="true">
    {#key backdropWork?.id}<Artwork work={backdropWork} kind="backdrop" width={1600} eager rounded={false} />{/key}
  </div>

  <div class="page detail">
    {#if crumbs.length}
      <nav class="crumbs" aria-label="Breadcrumb">
        {#each crumbs as crumb}<a href="/works/{crumb.id}">{crumb.title}</a><CaretRight size={14} />{/each}
        <span aria-current="page">{subtitleFor(work) || work.title}</span>
      </nav>
    {/if}

    <div class="layout">
      <div class="poster-col">
        <div class="poster" use:tilt={5} data-morph="title"><Artwork {work} kind={work.kind === "EPISODE" ? "thumb" : "poster"} width={300} eager /></div>
      </div>

      <section class="info">
        <p class="eyebrow">{titleCase(work.kind)}{#if work.metadataStatus === "UNCONFIRMED" && !work.indexing}{" · "}<span class="unconfirmed">Unconfirmed match</span>{/if}</p>
        {#if pickImage(work.images, "logo")}
          <h1 class="logo"><span class="sr-only">{work.title}</span><Artwork {work} kind="logo" width={460} rounded={false} /></h1>
        {:else}
          <h1>{work.title}</h1>
        {/if}
        {#if work.originalTitle && work.originalTitle !== work.title}<p class="original">{work.originalTitle}</p>{/if}

        <div class="meta">
          {#if work.communityRating}<span class="rating"><Star size={14} weight="fill" />{work.communityRating.toFixed(1)}</span>{/if}
          {#each [subtitleFor(work) !== String(work.year) ? subtitleFor(work) : "", work.year, runtime(duration), ends].filter(Boolean) as part}<span class="part">{part}</span>{/each}
          {#if parental}<Chip label={parental} shape="square" look="outline" class="rated" />{/if}
        </div>
        {#if genres.length}<p class="genres">{genres.join(" · ")}</p>{/if}
        {#if !isContainer && edition}
          <div class="tech" aria-label="Video and audio format">{#each techBadges(mediaFile?.probe, chosenAudio) as mark}<Chip label={mark} shape="square" look="outline" />{/each}</div>
        {/if}

        {#if work.tagline}<p class="tagline">{work.tagline}</p>{/if}
        {#if work.overview}
          <button class="overview" class:expanded onclick={() => (expanded = !expanded)} aria-expanded={expanded}>
            <span class:clamp-3={!expanded}>{work.overview}</span>
          </button>
        {/if}

        <div class="actions">
          {#if upNext}
            <button class="btn light lg play" onclick={() => playWork(upNext.work)} disabled={player.preparing === upNext.work.id}>
              {#if player.preparing === upNext.work.id}<span class="spinner sm"></span>{:else}<Play size={19} weight="fill" />{/if}
              {upNextVerb(upNext)}{#if subtitleFor(upNext.work)} <span class="next-ep">{subtitleFor(upNext.work)}</span>{/if}
            </button>
          {/if}
          {#if !isContainer}
            <div class="play-wrap">
              <button class="btn light lg play" onclick={() => play(false)} disabled={!mediaId || player.preparing === work.id}>
                {#if player.preparing === work.id}<span class="spinner sm"></span>{:else}<Play size={19} weight="fill" />{/if}
                {resumeMs > RESUME_AFTER_MS ? `Resume from ${timecode(resumeMs)}` : "Play"}
              </button>
              {#if progress > 0}<span class="play-progress"><span style:width="{progress * 100}%"></span></span>{/if}
            </div>
            {#if resumeMs > RESUME_AFTER_MS}
              <Tip text="Play from the beginning">{#snippet children(props)}<button {...props} class="icon-btn glass lg-icon" aria-label="Play from the beginning" onclick={() => play(true)}><ClockCounterClockwise size={20} /></button>{/snippet}</Tip>
            {/if}
          {/if}
          <Tip text={userData?.favorite ? "Remove from favorites" : "Add to favorites"}>
            {#snippet children(props)}
              <button {...props} class="icon-btn glass lg-icon heart" class:on={userData?.favorite} aria-pressed={userData?.favorite} aria-label="Favorite" onclick={toggleFavorite}>
                {#key heartBurst}<span class="burst" class:go={heartBurst > 0}></span>{/key}
                <Heart size={20} weight={userData?.favorite ? "fill" : "regular"} />
              </button>
            {/snippet}
          </Tip>
          <Tip text={userData?.played ? "Mark unwatched" : "Mark watched"}>
            {#snippet children(props)}<button {...props} class="icon-btn glass lg-icon watched-btn" class:on={userData?.played} aria-pressed={userData?.played} aria-label="Watched" onclick={() => markWatched(!userData?.played)}>{#key playedPop}<span class="burst accent" class:go={playedPop > 0}></span><span class="pop" class:go={playedPop > 0}>{#if userData?.played}<CheckCircle size={20} />{:else}<Check size={20} />{/if}</span>{/key}</button>{/snippet}
          </Tip>
          {#if canWatchlist}
            {@const saved = onWatchlist(work)}
            <Tip text={saved ? "Remove from watchlist" : "Add to watchlist"}>
              {#snippet children(props)}<button {...props} class="icon-btn glass lg-icon" class:on={saved} aria-pressed={saved} aria-label="Watchlist" onclick={() => toggleWatchlist(work)}><BookmarkSimple size={20} weight={saved ? "fill" : "regular"} /></button>{/snippet}
            </Tip>
          {/if}
          <Menu width={290} align="start">
            {#snippet trigger(props)}<button {...props} class="icon-btn glass lg-icon" aria-label="More actions"><DotsThree size={20} weight="bold" /></button>{/snippet}
            {#if userData && !userData.played && userData.positionMs > 0}
              <!-- The watched button marks it watched; this starts it over without that. -->
              <MenuItem icon={ArrowCounterClockwise} detail="Clears your progress" onSelect={() => markWatched(false)}>Mark unwatched</MenuItem>
              <div class="nf-menu-sep"></div>
            {/if}
            <DropdownMenu.Sub>
              <DropdownMenu.SubTrigger class="nf-menu-item"><CardsThree size={17} /><span>Add to playlist</span><CaretRight size={15} /></DropdownMenu.SubTrigger>
              <DropdownMenu.Portal>
              <DropdownMenu.SubContent class="nf-menu" sideOffset={6} collisionPadding={12} style="--menu-w: 240px">
                {#each $playlists.data?.playlists.edges.map((edge) => edge.node) ?? [] as playlist (playlist.id)}<MenuItem onSelect={() => addToPlaylist(work.id, playlist)}>{playlist.title}</MenuItem>{:else}<div class="nf-menu-label">No playlists yet</div>{/each}
                <div class="nf-menu-sep"></div>
                <MenuItem icon={Plus} onSelect={() => (newList = { open: true, kind: "playlist" })}>New playlist…</MenuItem>
              </DropdownMenu.SubContent>
              </DropdownMenu.Portal>
            </DropdownMenu.Sub>
            {#if manageable}
              <DropdownMenu.Sub>
                <DropdownMenu.SubTrigger class="nf-menu-item"><Books size={17} /><span>Add to collection</span><CaretRight size={15} /></DropdownMenu.SubTrigger>
                <DropdownMenu.Portal>
                <DropdownMenu.SubContent class="nf-menu" sideOffset={6} collisionPadding={12} style="--menu-w: 240px">
                  {#each $collections.data?.collections.edges.map((edge) => edge.node).filter((collection) => !collection.pluginId) ?? [] as collection (collection.id)}<MenuItem onSelect={() => addToLibraryCollection(work.id, collection)}>{collection.title}</MenuItem>{:else}<div class="nf-menu-label">No collections in this library</div>{/each}
                  <div class="nf-menu-sep"></div>
                  <MenuItem icon={Plus} onSelect={() => (newList = { open: true, kind: "collection" })}>New collection…</MenuItem>
                </DropdownMenu.SubContent>
                </DropdownMenu.Portal>
              </DropdownMenu.Sub>
            {/if}
            {#if canMark}
              <div class="nf-menu-sep"></div>
              <MenuItem icon={markedForDevices ? Check : Sparkle} onSelect={() => toggleMark(null)}>Mark for smart transcoding{#if stateForDevices} · {stateForDevices}{/if}</MenuItem>
              {#if thisDevice}<MenuItem icon={markedForHere ? Check : Sparkle} onSelect={() => toggleMark(thisDevice)}>Smart transcode for this device{#if stateForHere} · {stateForHere}{/if}</MenuItem>{/if}
              <div class="nf-menu-sep"></div>
            {/if}
            {#if !isContainer}
              <MenuItem icon={Broadcast} disabled={!editionId} onSelect={() => startWatchRoom(editionId)}>Start a watch room</MenuItem>
              {#if downloadsAllowed}
                <MenuItem icon={DownloadSimple} disabled={!editionId} onSelect={() => exportEdition(editionId, "MP4")}>Make an offline copy (MP4)</MenuItem>
                <MenuItem icon={DownloadSimple} disabled={!editionId} onSelect={() => exportEdition(editionId, "MKV")}>Make an offline copy (MKV)</MenuItem>
              {/if}
            {/if}
            <MenuItem icon={Link} onSelect={() => copyLink(location.href)}>Copy link</MenuItem>
            {#if canReport(work, !!servers.active)}
              <MenuItem icon={Flag} onSelect={() => reportProblem(work, isContainer ? {} : { editionId, mediaFileId: mediaId, label: !mediaFile ? null : mediaFiles.length > 1 ? fileLabel(mediaFile, mediaFiles) : versionLabel(mediaFile.probe) })}>Report a problem</MenuItem>
            {/if}
            {#if place.show}
              <div class="nf-menu-sep"></div>
              {#if place.season}<MenuItem icon={ListNumbers} href="/works/{place.season}">Go to season</MenuItem>{/if}
              <MenuItem icon={Television} href="/works/{place.show}">Go to show</MenuItem>
            {/if}
            {#if manageable}
              <div class="nf-menu-sep"></div>
              <MenuItem icon={PencilSimple} onSelect={() => (adminOpen = true)}>Edit, identify & manage…</MenuItem>
            {/if}
          </Menu>
        </div>

        {#if !isContainer && (audioStreams.length > 1 || subtitleTracks.length)}
          <div class="tracks">
            {#if audioStreams.length > 1}
              <div class="pick"><SpeakerHigh size={18} /><Select bind:value={audioChoice} items={audioChoices(audioStreams)} label="Audio track" /></div>
            {/if}
            {#if subtitleTracks.length}
              <div class="pick"><ClosedCaptioning size={18} /><Select bind:value={subtitleChoice} items={subtitleChoices(subtitleTracks)} label="Subtitles" /></div>
            {/if}
          </div>
        {/if}

        {#if !isContainer && (editions.length > 1 || mediaFiles.length > 1)}
          <div class="versions">
            {#if editions.length > 1}
              <div class="choice" role="radiogroup" aria-label="Edition">
                <span class="eyebrow">Edition</span>
                {#each editions as item (item.id)}
                  <Chip label={item.name} detail={item.runtimeMs ? runtime(item.runtimeMs) : undefined} size="regular" role="radio" aria-checked={item.id === editionId} selected={item.id === editionId} onclick={() => (editionId = item.id)} />
                {/each}
              </div>
            {/if}
            {#if mediaFiles.length > 1}
              <div class="choice" role="radiogroup" aria-label={multiPart ? "Part" : "Version"}>
                <span class="eyebrow">{onlyParts(mediaFiles) ? "Part" : "Version"}</span>
                {#each mediaFiles as file (file.id)}
                  <Chip label={fileLabel(file, mediaFiles)} detail="{file.container?.toUpperCase() ?? ''} · {bytes(file.sizeBytes)}" size="regular" role="radio" aria-checked={file.id === mediaId} selected={file.id === mediaId} onclick={() => { mediaId = file.id; versionPicked = true; }} />
                {/each}
              </div>
            {/if}
          </div>
        {:else if !isContainer && !editions.length}
          <p class="note"><Info size={16} />No playable files are attached to this title yet.</p>
        {/if}
      </section>
    </div>

    {#if isContainer}
      <Children {work} art={backdropWork} {seasonStats} upNextId={upNext && !upNext.rewatch ? upNext.work.id : null} onmarkseason={markSeason} />
    {/if}

    {#if outside && work.kind === "SERIES"}<Seasons title={outside} ids={work.externalIds} missing />{/if}

    <Credits {credits} />

    {#if outside?.collection}<Franchise collection={outside.collection} />{/if}

    {#if work.ratings.length || work.communityRating || parental}
      <section class="section ratings">
        <div class="section-head"><h2>Ratings</h2></div>
        <div class="scores">
          {#each work.ratings as rating (rating.source)}
            <div class="score">
              <strong class="tabular">{rating.display}{#if rating.outOf}<small>{rating.outOf}</small>{/if}</strong>
              <span class="stars" role="img" aria-label="{rating.display}{rating.outOf ?? ''} on {rating.name}"><span class="meter" style:width="{rating.normalized * 10}%"></span></span>
              <span class="faint">{rating.name}{#if rating.votes} · {count(rating.votes)} votes{/if}</span>
            </div>
          {:else}
            {#if work.communityRating}
              <div class="score">
                <strong class="tabular">{work.communityRating.toFixed(1)}<small>/10</small></strong>
                <span class="stars" role="img" aria-label="{work.communityRating.toFixed(1)} out of 10"><span class="meter" style:width="{work.communityRating * 10}%"></span></span>
                <span class="faint">Community score</span>
              </div>
            {/if}
          {/each}
          {#if parental}
            <div class="score"><strong>{parental}</strong><span class="faint">Parental rating</span></div>
          {/if}
        </div>
      </section>
    {/if}

    {#if edition && !isContainer}
      <TechSpecs {edition} file={mediaFile} audio={chosenAudio} onchapter={(ms) => play(false, ms)} />
    {/if}

    <Attributions attributions={work.attributions} />
  </div>

  <NewListDialog bind:open={newList.open} kind={newList.kind} {work} onadded={() => refetch(playlists)} />

  {#if manageable}
    <AdminSheet bind:open={adminOpen} {work} {edition} media={mediaFile} onremoved={() => { refetch(detail); refetch(media); }} />
  {/if}
{/if}

<style>
  .backdrop { position: absolute; inset: 0 0 auto 0; height: min(78vh, 820px); z-index: -1; overflow: hidden; mask-image: linear-gradient(to bottom, #000 30%, transparent 100%); }
  .backdrop :global(.art) { position: absolute; inset: 0; aspect-ratio: auto; height: 100%; }
  .backdrop :global(img) { opacity: 0.55 !important; }
  .backdrop::after { content: ""; position: absolute; inset: 0; background: linear-gradient(90deg, rgb(7 8 11 / 0.92), rgb(7 8 11 / 0.5) 45%, rgb(7 8 11 / 0.2)), radial-gradient(80% 60% at 70% 20%, transparent, rgb(7 8 11 / 0.4)); }
  .detail { padding-top: calc(var(--topbar-h) + clamp(28px, 10vh, 120px)); }
  .crumbs { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; margin-bottom: 18px; color: var(--text-3); font-size: 0.88rem; font-weight: 550; }
  .crumbs a { color: var(--text-2); transition: color var(--t); }
  .crumbs a:hover { color: var(--text); }
  .layout { display: grid; grid-template-columns: clamp(180px, 20vw, 290px) minmax(0, 1fr); gap: clamp(24px, 4vw, 56px); align-items: start; }
  .poster { border-radius: var(--r-l); box-shadow: 0 40px 80px -30px rgb(0 0 0 / 0.95), 0 0 0 1px rgb(255 255 255 / 0.06); transform: perspective(900px) rotateX(var(--rx, 0deg)) rotateY(var(--ry, 0deg)); transition: transform 600ms var(--ease-out); }
  .poster:global([data-tilting]) { transition: transform 120ms linear; }
  .poster.skeleton { aspect-ratio: 2 / 3; }
  .skeleton.bar { border-radius: 8px; }
  .eyebrow-skel { width: 90px; height: 13px; }
  .title-skel { width: min(520px, 80%); height: clamp(2.2rem, 4.8vw, 4rem); }
  .meta-skel { width: 220px; height: 16px; }
  .overview-skel { width: min(640px, 90%); height: 78px; }
  .play-skel { width: 168px; height: 50px; border-radius: 999px; }
  .skeleton.lg-icon { border-radius: 50%; }
  .poster :global(.art) { border-radius: var(--r-l); }
  .info { display: grid; gap: 14px; max-width: 860px; }
  .unconfirmed { color: var(--warning); }
  h1 { font-size: clamp(2.2rem, 4.8vw, 4rem); font-weight: 750; letter-spacing: -0.045em; line-height: 1; animation: fade-up 600ms var(--ease-out) both; }
  h1.logo { width: min(460px, 90%); }
  h1.logo :global(.art) { aspect-ratio: 3 / 1; }
  .original { color: var(--text-3); font-size: 0.96rem; margin-top: -6px; }
  .meta { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 14px; color: var(--text-2); font-weight: 550; font-size: 0.94rem; }
  .meta .part + .part::before { content: "·"; margin-right: 14px; color: var(--text-3); }
  .rating { display: inline-flex; align-items: center; gap: 5px; color: var(--warning); }
  .meta :global(.rated) { margin-left: 2px; }
  .genres { color: var(--text-3); font-size: 0.92rem; margin-top: -6px; }
  .tech { display: flex; flex-wrap: wrap; gap: 6px; }
  .tracks { display: flex; flex-wrap: wrap; gap: 10px; margin-top: 6px; }
  .pick { display: flex; align-items: center; gap: 8px; width: min(100%, 230px); color: var(--text-3); }
  .pick :global(.nf-select) { min-height: 38px; font-size: 0.88rem; }
  .ratings { margin-top: 56px; }
  .scores { display: flex; flex-wrap: wrap; gap: 14px; }
  .score { display: grid; gap: 4px; min-width: 170px; padding: 16px 20px; border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); font-size: 0.84rem; }
  .score strong { font-size: 1.7rem; font-weight: 700; letter-spacing: -0.03em; line-height: 1.1; }
  .score strong small { font-size: 0.86rem; font-weight: 550; color: var(--text-3); letter-spacing: 0; margin-left: 2px; }
  .stars { height: 4px; border-radius: 9px; background: var(--surface-3); overflow: hidden; }
  .meter { display: block; height: 100%; background: var(--warning); }
  .tagline { font-size: 1.08rem; font-style: italic; color: var(--text-2); }
  .overview { text-align: left; color: var(--text-2); font-size: 1.02rem; line-height: 1.6; max-width: 720px; cursor: pointer; border-radius: 8px; }
  .overview:hover { color: var(--text); }
  .actions { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin-top: 8px; }
  .play-wrap { display: grid; gap: 7px; }
  .play { min-width: 168px; }
  .next-ep { font-weight: 500; opacity: 0.6; }
  .play-progress { height: 3px; border-radius: 9px; background: rgb(255 255 255 / 0.16); overflow: hidden; margin: 0 18px; }
  .play-progress span { display: block; height: 100%; background: var(--accent); }
  .lg-icon { width: 50px; height: 50px; }
  .lg-icon.on { color: var(--accent); }
  .heart { position: relative; }
  .heart.on { color: #ff6b8b; }
  .heart :global(svg) { transition: transform 400ms var(--ease-spring); }
  .heart:active :global(svg) { transform: scale(0.8); }
  .burst { position: absolute; inset: 0; border-radius: 50%; pointer-events: none; }
  .burst.go { animation: burst 600ms var(--ease-out); }
  @keyframes burst { 0% { box-shadow: 0 0 0 0 rgb(255 107 139 / 0.7); } 100% { box-shadow: 0 0 0 18px rgb(255 107 139 / 0); } }
  .burst.accent.go { animation-name: burst-accent; }
  @keyframes burst-accent { 0% { box-shadow: 0 0 0 0 rgb(212 255 90 / 0.6); } 100% { box-shadow: 0 0 0 18px rgb(212 255 90 / 0); } }
  .watched-btn { position: relative; }
  .watched-btn.on { color: var(--accent); }
  .pop { display: grid; place-items: center; }
  .pop.go { animation: pop 520ms var(--ease-spring); }
  @keyframes pop { 0% { transform: scale(0.6); } 100% { transform: scale(1); } }
  .versions { display: grid; gap: 12px; margin-top: 10px; }
  .choice { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .choice .eyebrow { width: 72px; }
  .note { display: flex; gap: 8px; align-items: center; color: var(--text-3); font-size: 0.9rem; }
  @media (max-width: 759px) {
    .layout { grid-template-columns: 1fr; }
    .poster-col { width: 44%; max-width: 200px; }
    .detail { padding-top: calc(var(--topbar-h) + 16px); }
    .play { flex: 1; }
    .play-wrap { flex: 1 1 100%; }
    .play-skel { flex: 1 1 100%; }
  }
</style>
