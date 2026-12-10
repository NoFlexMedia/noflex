<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { Column, hasFocus, Row, View, type ElementNode } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import { DISCOVER, DISCOVER_SEARCH, SEARCH, SEARCH_PLAYLISTS } from "$lib/graphql/documents.js";
  import { playlistCard } from "$lib/music/playlists.js";
  import { cacheEpoch, request } from "$lib/graphql.svelte.js";
  import { canDictate } from "$lib/speech.svelte.js";
  import { discovery } from "$lib/requests.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import type { DiscoverItem, Work } from "$lib/types.js";
  import Button from "$components/Button.svelte";
  import DiscoverRail from "$components/discover/DiscoverRail.svelte";
  import Keyboard, { KEYBOARD_WIDTH } from "$components/keyboard/Keyboard.svelte";
  import TextField from "$components/keyboard/TextField.svelte";
  import VoiceButton, { VOICE_SIZE } from "$components/keyboard/VoiceButton.svelte";
  import Sheet, { type SheetChoice } from "$components/Sheet.svelte";
  import WorkGrid from "$components/WorkGrid.svelte";
  import WorkRail from "$components/WorkRail.svelte";
  import { color, COMPACT_POSTER, MATCH_LINE, motion, PAGE_WIDTH, PAGE_X, RAIL_HEADING, railHeight, richMotion, SCREEN, type, weight } from "$theme";

  let { location, isAlive }: RouteProps = $props();
  const navigate = useNavigate();
  const DEBOUNCE_MS = 300;
  const FIELD_HEIGHT = 88;
  const MIC = VOICE_SIZE;
  const MIC_GAP = 16;
  const CAN_LISTEN = canDictate();
  const FIELD_WIDTH = KEYBOARD_WIDTH - (CAN_LISTEN ? MIC + MIC_GAP : 0);
  const RESULTS_X = KEYBOARD_WIDTH + 48;
  const RESULTS_WIDTH = PAGE_WIDTH - RESULTS_X;
  const BODY_Y = 180;
  const BODY_HEIGHT = SCREEN.height - BODY_Y;
  const CONTROL_GAP = 24;
  const LIFT_X = 28;
  // A focused card grows by its scale and draws its ring outside that: room for both under the field.
  const LIFT_Y = 34;
  const GRID_GAP = 28;
  const CELL = COMPACT_POSTER.width + GRID_GAP;
  // Beside the keyboard while typing; the whole width under the field once browsing.
  const NARROW_COLUMNS = Math.floor((RESULTS_WIDTH + GRID_GAP) / CELL);
  const WIDE_WIDTH = PAGE_WIDTH - 48;
  const WIDE_COLUMNS = Math.floor((WIDE_WIDTH + GRID_GAP) / CELL);
  const slide = { x: motion.out, alpha: motion.out };

  const MEDIA = [
    { value: "films", label: "Films", kinds: ["MOVIE"] },
    { value: "series", label: "Series", kinds: ["SERIES", "SEASON", "EPISODE"] },
    { value: "music", label: "Music", kinds: ["ALBUM", "TRACK", "ARTIST"] },
    { value: "audiobooks", label: "Audiobooks", kinds: ["AUDIO_BOOK"] },
    { value: "photos", label: "Photos", kinds: ["PHOTO"] },
  ] as const satisfies readonly { value: string; label: string; kinds: readonly Work["kind"][] }[];
  // Shared photo works can open as stills. The TV plays audiobooks, but has no ebook reader.
  const TV_KINDS = MEDIA.flatMap(({ kinds }): readonly Work["kind"][] => kinds);
  type Media = "" | (typeof MEDIA)[number]["value"];
  type Filters = { media: Media; libraryId: string; year: number | null };
  const emptyFilters = (): Filters => ({ media: "", libraryId: "", year: null });
  const media = $derived(MEDIA.find((item) => item.value === location.query.media));
  const libraryId = $derived(app.libraries.find((library) => library.id === location.query.library)?.id ?? "");
  const year = $derived(/^[1-9]\d{3}$/.test(location.query.year ?? "") ? Number(location.query.year) : null);
  const filterCount = $derived(Number(!!media) + Number(!!libraryId) + Number(year != null));
  const text = $derived(location.query.text ?? location.query.q ?? "");
  const mode = $derived(text === location.query.q ? "LEXICAL" : "HYBRID");
  const scope = $derived(JSON.stringify([text, mode, cacheEpoch(), media?.value, libraryId, year]));
  const outsideKinds: readonly ("MOVIE" | "SERIES")[] = $derived(libraryId ? [] :
    !media ? ["MOVIE", "SERIES"] : media.value === "films" ? ["MOVIE"] : media.value === "series" ? ["SERIES"] : []);
  const canSearchOutside = $derived(!!text.trim() && discovery.enabled && outsideKinds.length > 0);

  let caret = $state<number>();
  let keyboard: Keyboard | undefined;
  let mic: ElementNode | undefined;
  let panel: ElementNode | undefined;
  let filterControl: ElementNode | undefined;
  let outsideControl: ElementNode | undefined;
  let results = $state.raw<Work[]>([]);
  /** The viewer's playlists and those shared with them whose names match, as cards. */
  let playlistHits = $state.raw<Work[]>([]);
  const playlistsWanted = $derived((!media || media.value === "music") && !libraryId && year == null);
  let meaning = $state.raw(new Set<string>());
  let outsideReply = $state.raw<{ scope: string; state: "loading" | "done" | "error"; items: DiscoverItem[] } | null>(null);
  const reply = $derived(canSearchOutside && outsideReply?.scope === scope ? outsideReply : null);
  const outside = $derived(reply?.items ?? []);
  const outsideNote = $derived(reply?.state === "error" ? "Couldn’t search outside your library. Try again."
    : reply?.state === "done" && !outside.length ? "No titles found outside your library." : "");
  let error = $state("");
  let pending = $state(false);
  let retries = $state(0);
  let browsing = $state(false);
  const columns = $derived(browsing ? WIDE_COLUMNS : NARROW_COLUMNS);
  const panelWidth = $derived(browsing ? WIDE_WIDTH : RESULTS_WIDTH);
  const gridRows = $derived(Math.max(1, Math.min(3, Math.ceil(results.length / columns))));
  const gridHeight = $derived(gridRows * (COMPACT_POSTER.total + GRID_GAP + (meaning.size ? MATCH_LINE : 0)) + LIFT_Y);
  const emptyHeight = $derived(error ? 248 : 128);
  // With titles outside the library too, each kind gets its own labelled rail, one above the
  // other, both on screen: Down always moves from one to the next.
  const split = $derived(results.length > 0 && outside.length > 0);
  // Tighter than Home's rails, so the second clears the bottom's title-safe edge.
  const SPLIT_RISE = 16;
  const SPLIT_GAP = 28;
  const libraryHeight = $derived(RAIL_HEADING + COMPACT_POSTER.total + (meaning.size ? MATCH_LINE : 0) + SPLIT_GAP);
  const contentHeight = $derived(outside.length && !split ? emptyHeight + railHeight("compact") : BODY_HEIGHT);
  const matchFor = (work: Work) => meaning.has(work.id) ? "Meaning match" : undefined;
  let destroyed = false;
  onDestroy(() => { destroyed = true; });

  function focus(node: ElementNode | undefined) {
    if (!node || node.destroyed || node.skipFocus) return false;
    node.setFocus();
    return true;
  }
  function focusKeyboard() { keyboard?.focus(); return true; }
  function enterResults() { return focus(panel) || focusKeyboard(); }

  function replaceQuery(query: URLSearchParams) {
    const search = query.toString();
    navigate(`${location.pathname}${search ? `?${search}` : ""}${location.hash}`, { replace: true, state: location.state });
  }

  function setText(value: string) {
    if (value === text) return;
    if ((panel && hasFocus(panel)) || (outsideControl && hasFocus(outsideControl))) keyboard?.focus();
    outsideReply = null;
    const query = new URLSearchParams(location.search);
    if (value === location.query.q || (!value && !query.has("q"))) query.delete("text");
    else query.set("text", value);
    replaceQuery(query);
  }

  let hearing = $state(false);

  let previousInput: string | undefined;
  $effect(() => {
    const asked = scope;
    const value = text.trim();
    const searchMode = mode;
    const kinds = media?.kinds ?? TV_KINDS;
    const constraints = libraryId || year != null ? { libraryId: libraryId || null, year } : null;
    retries;
    if (asked !== previousInput) {
      untrack(() => {
        if (panel && hasFocus(panel)) focusKeyboard();
        if (!canSearchOutside && outsideControl && hasFocus(outsideControl)) focus(filterControl);
      });
      results = [];
      playlistHits = [];
      meaning = new Set();
      error = "";
      outsideReply = null;
      previousInput = asked;
    }
    pending = !!value;
    if (!value) return;
    let active = true;
    // The scope also catches replies arriving before the next effect has cleaned up.
    const current = () => active && asked === scope && isAlive();
    const timer = setTimeout(async () => {
      if (untrack(() => playlistsWanted)) {
        request(SEARCH_PLAYLISTS, { text: value }, { isCurrent: current }).then(
          (data) => { if (current()) playlistHits = data.searchPlaylists.map(playlistCard); },
          () => { if (current()) playlistHits = []; },
        );
      }
      try {
        const data = await request(SEARCH, { text: value, mode: searchMode, kinds: [...kinds], filters: constraints }, { isCurrent: current });
        if (!current()) return;
        const works = new Map<string, Work>();
        const semantic = new Set<string>();
        for (const { node } of data.search.edges) {
          if (!node.work || works.has(node.work.id)) continue;
          works.set(node.work.id, node.work);
          if (searchMode === "HYBRID" && node.matchedFields.length === 1 && node.matchedFields[0] === "meaning") semantic.add(node.work.id);
        }
        if (error && panel && hasFocus(panel)) focusKeyboard();
        results = [...works.values()];
        meaning = semantic;
        error = "";
      } catch (cause) {
        if (current()) error = cause instanceof Error ? cause.message : String(cause);
      } finally {
        if (current()) pending = false;
      }
    }, DEBOUNCE_MS);
    return () => { active = false; clearTimeout(timer); };
  });

  async function searchOutside() {
    if (!canSearchOutside || reply?.state === "loading") return;
    const query = text.trim();
    const releaseYear = year;
    const loading = { scope, state: "loading", items: [] as DiscoverItem[] } as const;
    outsideReply = loading;
    // Only the press can start a provider request; neither retries on a new session nor late replies may cross scopes.
    const current = () => !destroyed && isAlive() && canSearchOutside && scope === loading.scope && outsideReply === loading;
    try {
      const kind = outsideKinds.length === 1 ? outsideKinds[0] : undefined;
      const lists = kind
        ? await request(DISCOVER, { kind, list: "SEARCH", input: { ids: [], query }, page: 1 }, { isCurrent: current })
          .then(({ discover }) => [discover.items])
        : await request(DISCOVER_SEARCH, { query }, { isCurrent: current }).then(({ movies, series }) => [movies.items, series.items]);
      if (!current()) return;
      const items: DiscoverItem[] = [];
      for (let index = 0; index < Math.max(...lists.map((list) => list.length)); index++) {
        for (const list of lists) {
          const item = list[index];
          if (item && !item.work && (releaseYear == null || item.year === releaseYear)) items.push(item);
        }
      }
      outsideReply = { scope, state: "done", items: items.slice(0, 30) };
    } catch {
      if (current()) outsideReply = { scope, state: "error", items: [] };
    }
  }

  type FilterPage = "main" | "media" | "library" | "year" | "decade";
  type Facet = Exclude<FilterPage, "main" | "decade">;
  let filterPage = $state<FilterPage | null>(null);
  let lastFacet = $state<Facet>("media");
  let draft = $state.raw(emptyFilters());
  const LATEST_YEAR = new Date().getFullYear() + 2;
  const FIRST_DECADE = 1870;
  const LATEST_DECADE = Math.floor(LATEST_YEAR / 10) * 10;
  const DECADES = Array.from({ length: (LATEST_DECADE - FIRST_DECADE) / 10 + 1 }, (_, i) => LATEST_DECADE - i * 10);
  let decade = $state(LATEST_DECADE);

  function openFilters() {
    draft = { media: media?.value ?? "", libraryId, year };
    lastFacet = "media";
    filterPage = "main";
  }
  function closeFilters() {
    filterPage = null;
    if (draft.media === (media?.value ?? "") && draft.libraryId === libraryId && draft.year === year) return;
    outsideReply = null;
    const query = new URLSearchParams(location.search);
    for (const [key, value] of Object.entries({ media: draft.media, library: draft.libraryId, year: draft.year })) {
      if (value) query.set(key, String(value));
      else query.delete(key);
    }
    replaceQuery(query);
  }
  function dismissFilters() {
    if (filterPage === "main") closeFilters();
    else filterPage = filterPage === "decade" ? "year" : "main";
  }
  function pick(change: Partial<Filters>) {
    draft = { ...draft, ...change };
    filterPage = "main";
  }

  const sheet = $derived.by((): { title: string; subtitle?: string; choices: SheetChoice[]; value: string; onPick: (value: string) => void } | null => {
    switch (filterPage) {
      case null: return null;
      case "main": return {
        title: "Filters", subtitle: "Back shows the results", value: lastFacet,
        choices: [
          { value: "media", label: "Media type", hint: MEDIA.find((item) => item.value === draft.media)?.label ?? "All media", more: true, on: false },
          { value: "library", label: "Library", hint: app.libraries.find((library) => library.id === draft.libraryId)?.name ?? "All libraries", more: true, on: false },
          { value: "year", label: "Year", hint: String(draft.year ?? "Any year"), more: true, on: false },
          ...(draft.media || draft.libraryId || draft.year != null ? [{ value: "clear", label: "Clear filters" }] : []),
        ],
        onPick: (value) => {
          if (value === "clear") { draft = emptyFilters(); closeFilters(); }
          else {
            lastFacet = value as Facet;
            if (lastFacet === "year") decade = draft.year == null ? LATEST_DECADE : Math.floor(draft.year / 10) * 10;
            filterPage = lastFacet;
          }
        },
      };
      case "media": return {
        title: "Media type", value: draft.media, choices: [{ value: "", label: "All media" }, ...MEDIA],
        onPick: (value) => pick({ media: value as Media }),
      };
      case "library": return {
        title: "Library", value: draft.libraryId,
        choices: [{ value: "", label: "All libraries" }, ...app.libraries.map(({ id, name }) => ({ value: id, label: name }))],
        onPick: (value) => pick({ libraryId: value }),
      };
      case "year": return {
        title: "Year", value: draft.year == null && decade === LATEST_DECADE ? "" : String(decade),
        choices: [{ value: "", label: "Any year", on: draft.year == null }, ...DECADES.map((year) => ({
          value: String(year), label: `${year}s`, more: true, on: false,
          hint: draft.year != null && Math.floor(draft.year / 10) * 10 === year ? String(draft.year) : undefined,
        }))],
        onPick: (value) => { if (!value) pick({ year: null }); else { decade = Number(value); filterPage = "decade"; } },
      };
      case "decade": return {
        title: `Year · ${decade}s`, value: String(draft.year ?? ""),
        choices: Array.from({ length: Math.min(decade + 9, LATEST_YEAR) - decade + 1 }, (_, i) => {
          const year = String(Math.min(decade + 9, LATEST_YEAR) - i);
          return { value: year, label: year };
        }),
        onPick: (value) => pick({ year: Number(value) }),
      };
    }
  });
</script>

<View x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}
  onCaptureKey={(event) => keyboard?.captureKey(event)}>
  <view id="search-typing" x={browsing ? -48 : 0} y={BODY_Y} width={KEYBOARD_WIDTH} height={BODY_HEIGHT} forwardFocus={0}
    alpha={browsing ? 0 : 1} transition={richMotion() ? slide : undefined}
    onUp={() => focus(mic) || focus(filterControl)}
    onRight={() => focus(panel) || (canSearchOutside && focus(outsideControl)) || focus(filterControl)}>
    <Keyboard bind:this={keyboard} id="search-keys" value={text} onChange={setText} onCaret={(index) => { caret = index; }} />
  </view>
  <View id="search-results" x={(browsing ? 0 : RESULTS_X) - LIFT_X} y={BODY_Y - LIFT_Y} width={panelWidth + 2 * LIFT_X} height={BODY_HEIGHT + LIFT_Y}
    clipping forwardFocus={0} transition={richMotion() ? slide : undefined}
    ref={(node) => { panel = node; }} skipFocus={!results.length && !outside.length && !playlistHits.length && !error}
    onFocusChanged={(has) => { browsing = has && results.length + outside.length + playlistHits.length > 0; }}
    onUp={() => (!results.length && outside.length > 0 && focus(outsideControl)) || focus(filterControl)} onLeft={() => { keyboard?.focus(true); return true; }}>
    <Column x={LIFT_X} y={split ? LIFT_Y - SPLIT_RISE : LIFT_Y} width={panelWidth} height={contentHeight} scroll={playlistHits.length ? "auto" : "none"} gap={0}>
      {#if playlistHits.length}
        <View width={panelWidth} height={RAIL_HEADING + COMPACT_POSTER.total + SPLIT_GAP} forwardFocus={0}>
          <WorkRail id="search-playlists" title="Playlists" works={playlistHits} compact width={panelWidth}
            onOpen={(work) => navigate(`/playlists/${work.id.slice("playlist:".length)}`)} />
        </View>
      {/if}
      {#if split}
        <View width={panelWidth} height={libraryHeight} forwardFocus={0}>
          <WorkRail id="search-library" title="In your library" works={results} compact width={panelWidth}
            matchFor={meaning.size ? matchFor : undefined} onOpen={(work) => navigate(`/works/${work.id}`)} onMenu={openWorkMenu} />
        </View>
      {:else if results.length}
        <View width={panelWidth} height={gridHeight} forwardFocus={0}>
          <WorkGrid id="search-grid" items={results} compact gap={GRID_GAP} rows={gridRows} {columns}
            captionFor={meaning.size ? matchFor : undefined} />
        </View>
      {:else}
        <View width={panelWidth} height={emptyHeight} forwardFocus={0} skipFocus={!error}>
          {#if error}
            <view y={144} width={RESULTS_WIDTH} height={64} forwardFocus={0}>
              <Button id="search-retry" label={pending ? "Retrying…" : "Try again"} disabled={pending} onPress={() => { retries++; }} />
            </view>
            <text y={8} fontSize={type.lead} fontWeight={weight.semibold}>Search is out of reach</text>
            <text y={58} width={RESULTS_WIDTH} contain="width" maxLines={2} fontSize={type.caption} color={color.text2}>{error}</text>
          {:else}
            <text y={8} width={RESULTS_WIDTH} contain="width" maxLines={1} fontSize={type.lead} fontWeight={weight.semibold} color={color.text2}>
              {!text.trim() ? (CAN_LISTEN ? "Type or speak to search your library." : "Type to search your library.") : pending ? "Searching…" : "No library titles match"}
            </text>
            {#if text.trim() && !pending}
              <text y={58} width={RESULTS_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>
                {filterCount ? "Change the filters or try another search." : "Try a different title, person or description."}
              </text>
            {/if}
          {/if}
        </View>
      {/if}
      {#if outside.length}
        <DiscoverRail id="search-outside" title="Not in your library" items={outside} width={panelWidth} compact />
      {/if}
    </Column>
  </View>
  <TextField y={56} width={FIELD_WIDTH} height={FIELD_HEIGHT} icon="magnifying-glass" fontSize={type.lead}
    value={text} {caret} placeholder={hearing ? "Listening…" : "Search titles, people, moods"} active={!browsing} />
  {#if CAN_LISTEN}
    <View id="search-mic" x={KEYBOARD_WIDTH - MIC} y={62} width={MIC} height={MIC} forwardFocus={0}
      ref={(node) => { mic = node; }} onRight={() => focus(filterControl)} onDown={focusKeyboard}>
      <VoiceButton id="search-voice" value={text} prompt="Search NoFlex" active={!browsing && isAlive()}
        onText={(next) => { if (!destroyed && isAlive()) setText(next); }} onListening={(on) => { hearing = on; }} />
    </View>
  {/if}
  <!-- Each button sizes to its label, so their padding stays even. -->
  <View x={RESULTS_X} y={62} width={RESULTS_WIDTH} height={MIC} forwardFocus={0}
    onLeft={() => focus(mic) || focusKeyboard()} onDown={enterResults}>
    <Row width={RESULTS_WIDTH} height={MIC} gap={CONTROL_GAP} scroll="none">
      <Button id="search-filters" height={MIC} icon="funnel-simple" label={filterCount ? `Filters · ${filterCount}` : "Filters"}
        ref={(node) => { filterControl = node; }} onPress={openFilters} />
      {#if canSearchOutside}
        <Button id="search-outside-action" height={MIC} label={reply?.state === "loading" ? "Searching outside your library…" : "Search outside your library"}
          ref={(node) => { outsideControl = node; }} disabled={reply?.state === "loading"} onPress={() => void searchOutside()} />
      {/if}
    </Row>
    {#if outsideNote}
      <text y={82} width={RESULTS_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>{outsideNote}</text>
    {/if}
  </View>
</View>

{#if sheet}
  <Sheet {...sheet} page={filterPage ?? "main"} onDismiss={dismissFilters} fallbackFocus={() => filterControl} />
{/if}
