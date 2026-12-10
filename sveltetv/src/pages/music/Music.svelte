<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  // Where Music was left, so Back from an album returns to the same tab and order.
  const kept = new Map<string, { view: View; sort: string; type: string }>();
  type View = "home" | "artists" | "albums" | "tracks" | "browse" | "playlists";
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { Column, Row } from "svelte-tv-native";
  import { useNavigate } from "svelte-tv-native/primitives/router";
  import { albumsFilter, BROWSE_FACETS, browseValues, radioChoicesFromFacets, recentAlbumIds, RELEASE_TYPES } from "$music/browse";
  import { showActions } from "$lib/actionSheet.svelte.js";
  import { MUSIC_ALBUMS, MUSIC_ALBUMS_BY_ID, MUSIC_ARTISTS, MUSIC_BROWSE_FACETS, MUSIC_HOME, MUSIC_PLAYLISTS, MUSIC_RADIO_CHOICES, MUSIC_SHARED_PLAYLISTS, MUSIC_TRACK_SEARCH, MUSIC_TRACKS, MY_PLAY_QUEUES } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import { pickImage } from "$lib/images.js";
  import { loadQueue, music, playMusic, startRadio } from "$lib/music/engine.svelte.js";
  import { mix, openMix } from "$lib/music/mix.svelte.js";
  import { createPlaylist, playlistCard } from "$lib/music/playlists.js";
  import { askText } from "$lib/textPrompt.svelte.js";
  import type { RadioKind } from "$lib/music/types.js";
  import type { Work } from "$lib/types.js";
  import { toast } from "$lib/ui.svelte.js";
  import BrowseGrid from "$components/BrowseGrid.svelte";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import HeroRails, { type HeroRail } from "$components/HeroRails.svelte";
  import KeyboardSheet from "$components/keyboard/KeyboardSheet.svelte";
  import Sheet from "$components/Sheet.svelte";
  import SmartPlaylistEditor from "$components/music/SmartPlaylistEditor.svelte";
  import CatalogSkeleton from "../CatalogSkeleton.svelte";
  import TrackShelf from "./TrackShelf.svelte";
  import { color, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "$theme";

  /**
   * Music, one destination with its own tabs (DESIGN.md Music): Home (mixes,
   * radios, what was played and added, and queues to pick up), Artists,
   * Albums, Tracks and Playlists. Home is a hero over rails, as Home is; the
   * radios and Sonic Adventure and Sonic Sage launch from its first row.
   */
  let { historyKey }: { historyKey: string } = $props();
  const navigate = useNavigate();
  const saved = untrack(() => kept.get(historyKey));
  let view = $state<View>(saved?.view ?? "home");
  let sort = $state(saved?.sort ?? "TITLE_ASC");
  let sorting = $state(false);
  /** The Albums tab's release type (`RELEASE_TYPES`' value, "" for all). */
  let releaseType = $state(saved?.type ?? "");
  let pickingType = $state(false);
  let makingSmart = $state(false);
  $effect(() => { kept.set(historyKey, { view, sort, type: releaseType }); if (kept.size > 16) kept.delete(kept.keys().next().value!); });

  const TABS: { value: View; label: string; icon: string }[] = [
    { value: "home", label: "Home", icon: "house" },
    { value: "artists", label: "Artists", icon: "user" },
    { value: "albums", label: "Albums", icon: "disc" },
    { value: "tracks", label: "Tracks", icon: "music-notes" },
    { value: "browse", label: "Browse", icon: "compass" },
    { value: "playlists", label: "Playlists", icon: "playlist" },
  ];
  const SORTS: Record<"artists" | "albums" | "tracks", { value: string; label: string }[]> = {
    artists: [{ value: "TITLE_ASC", label: "Name" }, { value: "DATE_ADDED_DESC", label: "Recently added" }],
    albums: [{ value: "TITLE_ASC", label: "Title" }, { value: "YEAR_DESC", label: "Year" }, { value: "DATE_ADDED_DESC", label: "Recently added" }],
    tracks: [{ value: "TITLE_ASC", label: "Title" }, { value: "DATE_ADDED_DESC", label: "Recently added" }],
  };
  const sorts = $derived(view === "artists" || view === "albums" || view === "tracks" ? SORTS[view] : null);
  const sortLabel = $derived(sorts?.find((item) => item.value === sort)?.label ?? sorts?.[0]?.label);
  function show(next: View) {
    view = next;
    if (!(next === "artists" || next === "albums" || next === "tracks") || !SORTS[next].some((item) => item.value === sort)) sort = "TITLE_ASC";
  }

  // ---- home -------------------------------------------------------------------------

  const home = createQuery(MUSIC_HOME, () => (view === "home" ? {} as never : null));
  const queues = createQuery(MY_PLAY_QUEUES, () => (view === "home" ? {} as never : null));
  let recent = $state.raw<Work[]>([]);
  $effect(() => {
    const ids = recentAlbumIds(home.data()?.recentlyPlayed.nodes ?? []);
    if (!ids.length) { recent = []; return; }
    let stale = false;
    void request(MUSIC_ALBUMS_BY_ID, { ids }).then((data) => {
      const byId = new Map(data.worksById.map((album) => [album.id, album as unknown as Work]));
      if (!stale) recent = ids.flatMap((id) => byId.get(id) ?? []);
    }, () => {});
    return () => { stale = true; };
  });

  /** A card for something that isn't a title: a mix, a queue to pick up. */
  const card = (id: string, kind: string, title: string, images: Work["images"] | null | undefined, overview: string): Work =>
    ({ id, kind, title, images: images ?? [], overview, parentId: null, seriesId: null, libraryId: "", originalTitle: null, sortTitle: title,
      year: null, communityRating: null, indexNumber: null, indexEnd: null, parentIndex: null, runtimeMs: null, indexing: null, userData: null }) as unknown as Work;

  const mixes = $derived((home.data()?.musicMixes ?? []).map((mix) => ({ mix, work: card(`mix:${mix.key}`, "MIX", mix.title, mix.artwork[0]?.images, mix.subtitle) })));
  const resumes = $derived((queues.data()?.myPlayQueues ?? []).filter((queue) => queue.items.length).map((queue) => {
    const current = queue.items.find((item) => item.itemId === queue.currentItemId) ?? queue.items[0];
    return { queue, work: card(`queue:${queue.id}`, "QUEUE", queue.title, current?.track?.images, current?.track ? `Paused on ${current.track.title}` : "") };
  }));

  function playMix(work: Work) {
    const found = mixes.find((each) => each.work.id === work.id)?.mix;
    if (!found) return;
    if (found.radio) void startRadio({ kind: found.radio.kind as RadioKind, seed: found.radio.seed, value: found.radio.value, seeds: found.radio.seeds ? [...found.radio.seeds] : null }, { key: work.id });
    else if (found.tracks.length) void playMusic({ works: [...found.tracks] }, { key: work.id });
  }
  function resume(work: Work) {
    const found = resumes.find((each) => each.work.id === work.id)?.queue;
    if (found) void loadQueue(found.id);
  }

  const rails: HeroRail[] = $derived([
    { id: "music-resume", title: "Pick up where you left off", works: resumes.map((each) => each.work), square: true, onOpen: resume },
    { id: "music-mixes", title: "Mixes for you", works: mixes.map((each) => each.work), square: true, onOpen: playMix },
    { id: "music-recent", title: "Recently played", works: recent, square: true },
    { id: "music-added", title: "Recently added", works: (home.data()?.recentlyAddedAlbums.nodes ?? []) as unknown as Work[], square: true },
  ]);
  const empty = $derived(!!home.data() && !rails.some((rail) => rail.works?.length));

  // ---- radios, Sonic Adventure and Sonic Sage ----------------------------------------

  const choices = createQuery(MUSIC_RADIO_CHOICES, () => (view === "home" ? {} as never : null));
  const offered = $derived(radioChoicesFromFacets(choices.data()?.workFacets ?? []));

  function radioMenu() {
    const groups: { value: string; label: string; hint?: string; more?: boolean }[] = [
      { value: "library", label: "Library radio", hint: "What’s played and rated most, and what you haven’t heard in a while" },
      { value: "deep", label: "Deep cuts", hint: "The less-heard tracks of the artists you love" },
      { value: "albums", label: "Random albums", hint: "Whole albums picked at random, back to back" },
    ];
    if (offered.genre.length) groups.push({ value: "genre", label: "Genre radio", more: true });
    if (offered.mood.length) groups.push({ value: "mood", label: "Mood radio", more: true });
    if (offered.style.length) groups.push({ value: "style", label: "Style radio", more: true });
    if (offered.decades.length) groups.push({ value: "decade", label: "Decade radio", more: true });
    if (offered.earliest) groups.push({ value: "time", label: "Time travel", hint: `From the ${offered.earliest}s to now, year by year` });
    showActions({ title: "Radio", subtitle: "A station that keeps going", choices: groups, pick: (value) => {
      if (value === "library") void startRadio({ kind: "LIBRARY" });
      else if (value === "deep") void startRadio({ kind: "DEEP_CUTS" });
      else if (value === "albums") void startRadio({ kind: "RANDOM_ALBUM" });
      else if (value === "time") void startRadio({ kind: "TIME_TRAVEL", value: String(offered.earliest) });
      else if (value === "decade") pickFrom("Decade radio", offered.decades.map((decade) => ({ value: String(decade), label: `${decade}s` })), (picked) => void startRadio({ kind: "DECADE", value: picked }));
      else {
        const kind = value.toUpperCase() as RadioKind;
        const list = offered[value as "genre" | "mood" | "style"];
        pickFrom(`${value[0]!.toUpperCase()}${value.slice(1)} radio`, list.slice(0, 40).map((choice) => ({ value: choice.value, label: choice.label, hint: `${choice.count} ${choice.count === 1 ? "track" : "tracks"}` })),
          (picked) => void startRadio({ kind, value: picked }));
      }
    } });
  }
  // The action sheet closes on a pick; the next one opens once it has.
  const pickFrom = (title: string, list: { value: string; label: string; hint?: string }[], then: (value: string) => void) =>
    setTimeout(() => showActions({ title, choices: list, pick: then }));

  /** Text typed on the remote: the sheet that takes it, and what's done with it. */
  let typing = $state.raw<{ title: string; detail: string; placeholder: string; done: (text: string) => void; listenFirst?: boolean; acts?: boolean } | null>(null);

  function sage() {
    const ask = (text: string) => { if (text.trim()) void playMusic({ sage: text.trim() }, { key: "sage" }); };
    // Where the TV hears speech, it listens as the sheet opens and plays what's said; typing stays a key away.
    typing = { title: "Sonic Sage", detail: "Describe what you’d like to hear: a mood, a moment, a sound.", placeholder: "Rainy Sunday morning, warm and slow",
      done: ask, listenFirst: true, acts: true };
  }

  /** Sonic Adventure: a walk from one track to another through what sounds between them. */
  let adventure = $state.raw<{ from?: Work; to?: Work }>({});
  function findTrack(end: "from" | "to") {
    typing = { title: end === "from" ? "Start the adventure from…" : "…and end it at", detail: "Type part of a track’s title.", placeholder: "Track title", done: (text) => {
      void request(MUSIC_TRACK_SEARCH, { text }).then((data) => {
        const found = data.search.edges.flatMap((edge) => (edge.node.work ? [edge.node.work as unknown as Work] : []));
        if (!found.length) { toast(`No tracks match “${text}”.`); return; }
        pickFrom(end === "from" ? "Start from" : "End at", found.map((track) => ({ value: track.id, label: track.title, hint: track.musicTrack?.artistCredit ?? "" })), (id) => {
          adventure = { ...adventure, [end]: found.find((track) => track.id === id) };
          if (end === "from" && !adventure.to) setTimeout(() => findTrack("to"), 50);
          else if (adventure.from && adventure.to) startAdventure();
        });
      }, (cause) => toast(cause instanceof Error ? cause.message : String(cause), "error"));
    } };
  }
  function startAdventure() {
    const { from, to } = adventure;
    if (!from || !to) { findTrack(from ? "to" : "from"); return; }
    adventure = {};
    void playMusic({ adventure: { from: from.id, to: to.id } }, { key: "adventure" }).then((started) => {
      if (started) toast(`From “${from.title}” to “${to.title}”`);
    });
  }

  // ---- browse --------------------------------------------------------------------------

  const facets = createQuery(MUSIC_BROWSE_FACETS, () => (view === "browse" ? {} as never : null));
  const browsing = $derived(BROWSE_FACETS.map((facet) => ({ ...facet, values: browseValues(facets.data()?.workFacets ?? [], facet.key) })).filter((facet) => facet.values.length));
  const BROWSE_ROW = 64;
  const BROWSE_HEAD = 64;

  // ---- the other tabs -------------------------------------------------------------------

  const playlists = createQuery(MUSIC_PLAYLISTS, () => (view === "playlists" ? {} as never : null));
  const shared = createQuery(MUSIC_SHARED_PLAYLISTS, () => (view === "playlists" ? {} as never : null));
  // The viewer's own, then those shared with them, each saying whose.
  const playlistCards = $derived([...(playlists.data()?.playlists.edges ?? []), ...(shared.data()?.sharedPlaylists.edges ?? [])].map(({ node }) => playlistCard(node)));

  /** A new, empty playlist, named on the remote, opened to fill from the menus. */
  function newPlaylist() {
    askText({ title: "New playlist", detail: "Add to it from any track’s, album’s or artist’s menu.", placeholder: "Playlist name", done: (title) => {
      void createPlaylist(title).then((id) => navigate(`/playlists/${id}`), (cause) => toast(cause instanceof Error ? cause.message : String(cause), "error"));
    } });
  }
</script>

{#snippet tabs(primary: View)}
  <Row width={PAGE_WIDTH} height={68} gap={14} scroll="none" selected={TABS.findIndex((tab) => tab.value === primary)}>
    {#each TABS as tab (tab.value)}
      <Button id={`music-tab-${tab.value}`} label={tab.label} primary={tab.value === primary} autofocus={tab.value === primary} onPress={() => show(tab.value)} />
    {/each}
    {#if music.current}
      <Button id="music-now-playing" label="Now playing" icon="equalizer" quiet onPress={() => { music.expanded = true; }} />
    {/if}
    {#if sorts}
      <Button id="music-sort" label={`Sort: ${sortLabel}`} icon="funnel-simple" quiet onPress={() => { sorting = true; }} />
    {/if}
    {#if primary === "albums"}
      <Button id="music-type" label={releaseType ? RELEASE_TYPES.find((item) => item.value === releaseType)?.label ?? "Type" : "All types"} icon="disc" quiet
        onPress={() => { pickingType = true; }} />
    {/if}
    {#if primary === "playlists"}
      <Button id="music-new-playlist" label="New playlist" icon="plus" quiet onPress={newPlaylist} />
      <Button id="music-new-smart" label="New smart playlist" icon="sparkle" quiet onPress={() => { makingSmart = true; }} />
    {/if}
  </Row>
{/snippet}

{#if view === "home"}
  <view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
    <text y={44} height={44} lineHeight={44} fontSize={type.lead} fontWeight={weight.semibold} color={color.text2}>Music</text>
    {#if home.data() && !empty}
      <HeroRails id="music-home" {rails}>
        {#snippet top()}
          <view width={PAGE_WIDTH} height={168} forwardFocus={0}>
            <Column width={PAGE_WIDTH} height={160} gap={14} scroll="none">
              {@render tabs("home")}
              <Row width={PAGE_WIDTH} height={68} gap={14} scroll="auto">
                <Button id="music-radio" label="Radio" icon="radio" onPress={radioMenu} />
                <Button id="music-adventure" label="Sonic Adventure" icon="path" onPress={startAdventure} />
                <Button id="music-mix" label={mix.seeds.length ? `Mix builder · ${mix.seeds.length}` : "Mix builder"} icon="intersect-three" onPress={openMix} />
                <Button id="music-sage" label="Sonic Sage" icon="chat-circle-text" onPress={sage} />
                <Button id="music-shuffle-all" label="Shuffle the library" icon="shuffle" quiet onPress={() => void startRadio({ kind: "LIBRARY" })} />
                <Button id="music-listening" label="Your listening" icon="chart-bar" quiet onPress={() => navigate("/music/listening")} />
              </Row>
            </Column>
          </view>
        {/snippet}
      </HeroRails>
    {:else}
      <view y={136} width={PAGE_WIDTH} height={68} forwardFocus={0}>{@render tabs("home")}</view>
      {#if home.error()}
        <CatalogState error title="Music is out of reach" detail={home.error()} action={home.refetch} />
      {:else if empty}
        <CatalogState icon="music-notes" title="No music yet" detail="Albums show here once a music library has been scanned." />
      {:else}
        <view y={240} width={PAGE_WIDTH} height={600} skipFocus><CatalogSkeleton columns={5} width={300} height={300} /></view>
      {/if}
    {/if}
  </view>
{:else}
  <view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
    <Column width={PAGE_WIDTH} height={SCREEN.height} scroll="none" selected={1}>
      <view width={PAGE_WIDTH} height={200} forwardFocus={1}>
        <text y={44} fontSize={type.heading} fontWeight={weight.bold}>Music</text>
        <view y={120} width={PAGE_WIDTH} height={68} forwardFocus={0}>{@render tabs(view)}</view>
      </view>
      <view x={-28} width={PAGE_WIDTH + 28} height={SCREEN.height - 200} clipping forwardFocus={0}>
        <view x={28} y={28} width={PAGE_WIDTH} height={SCREEN.height - 228} forwardFocus={0}>
          {#if view === "artists"}
            {#key `${historyKey}:artists:${sort}`}
              <BrowseGrid historyKey={`${historyKey}:artists:${sort}`} round
                loadPage={(after) => request(MUSIC_ARTISTS, { sort: sort as never, after }) as never}
                emptyTitle="No artists yet" emptyDetail="Artists show once a music library has been scanned." errorTitle="Artists are out of reach" />
            {/key}
          {:else if view === "albums"}
            {#key `${historyKey}:albums:${sort}:${releaseType}`}
              <BrowseGrid historyKey={`${historyKey}:albums:${sort}:${releaseType}`} square
                loadPage={(after) => request(MUSIC_ALBUMS, { sort: sort as never, filter: albumsFilter(releaseType) as never, after }) as never}
                emptyTitle={releaseType ? "None of these yet" : "No albums yet"} emptyDetail={releaseType ? "Try another release type." : "Albums show once a music library has been scanned."}
                errorTitle="Albums are out of reach" />
            {/key}
          {:else if view === "tracks"}
            {#key `${historyKey}:tracks:${sort}`}
              <TrackShelf loadPage={(after) => request(MUSIC_TRACKS, { sort: sort as never, after })} />
            {/key}
          {:else if view === "browse"}
            {#if facets.error()}
              <CatalogState error title="Browsing is out of reach" detail={facets.error()} action={facets.refetch} />
            {:else if !facets.data()}
              <CatalogSkeleton columns={5} width={300} height={64} />
            {:else if !browsing.length}
              <CatalogState icon="compass" title="Nothing to browse by yet" detail="Genres, moods, styles, decades and labels show once albums carry them." />
            {:else}
              <Column id="music-browse" width={PAGE_WIDTH} height={SCREEN.height - 228} gap={28} scroll="auto">
                {#each browsing as facet (facet.key)}
                  <view width={PAGE_WIDTH} height={BROWSE_HEAD + BROWSE_ROW} forwardFocus={0}>
                    <Row id={`music-browse-${facet.key}`} y={BROWSE_HEAD} width={PAGE_WIDTH - 28} height={BROWSE_ROW} gap={14} scroll="auto">
                      {#each facet.values as choice (choice.value)}
                        <Button id={`music-browse-${facet.key}-${choice.value}`} label={`${choice.label}  ·  ${choice.count}`}
                          announce={`${choice.label}, ${choice.count} ${choice.count === 1 ? "album" : "albums"}`}
                          onPress={() => navigate(`/music/browse/${facet.key}/${encodeURIComponent(choice.value)}`)} />
                      {/each}
                    </Row>
                    <!-- After the row, so the wrapper's focus goes to the row. -->
                    <text height={BROWSE_HEAD - 12} lineHeight={BROWSE_HEAD - 12} fontSize={type.lead} fontWeight={weight.semibold} skipFocus>{facet.title}</text>
                  </view>
                {/each}
              </Column>
            {/if}
          {:else if playlists.error()}
            <CatalogState error title="Playlists are out of reach" detail={playlists.error()} action={playlists.refetch} />
          {:else if !playlists.data() || (!shared.data() && !shared.error())}
            <CatalogSkeleton columns={5} width={300} height={300} />
          {:else if !playlistCards.length}
            <CatalogState icon="playlist" title="No playlists yet" detail="Make one with New playlist above, or add to one from any track’s menu." />
          {:else}
            <BrowseGrid historyKey={`${historyKey}:playlists`} square onOpen={(work) => navigate(`/playlists/${work.id.slice("playlist:".length)}`)}
              loadPage={async () => ({ works: { nodes: playlistCards, pageInfo: { hasNextPage: false, endCursor: null } } }) as never}
              emptyTitle="No playlists yet" emptyDetail="" errorTitle="Playlists are out of reach" />
          {/if}
        </view>
      </view>
    </Column>
  </view>
{/if}

{#if makingSmart}
  <SmartPlaylistEditor onSaved={(id) => { makingSmart = false; navigate(`/playlists/${id}`); }} onDismiss={() => { makingSmart = false; }} />
{/if}
{#if pickingType}
  <Sheet title="Release type" value={releaseType} choices={RELEASE_TYPES} onPick={(value) => { releaseType = value; pickingType = false; }} onDismiss={() => { pickingType = false; }} />
{/if}
{#if sorting && sorts}
  <Sheet title="Sort" value={sort} choices={sorts} onPick={(value) => { sort = value; sorting = false; }} onDismiss={() => { sorting = false; }} />
{/if}
{#if typing}
  {@const ask = typing}
  <KeyboardSheet title={ask.title} detail={ask.detail} placeholder={ask.placeholder} max={200} listenFirst={ask.listenFirst} acts={ask.acts}
    onDone={(text) => {
      // Read before the sheet goes: `ask` follows `typing`, which is about to be null.
      const done = ask.done;
      typing = null;
      if (text.trim()) done(text.trim());
    }} onDismiss={() => { typing = null; }} />
{/if}
