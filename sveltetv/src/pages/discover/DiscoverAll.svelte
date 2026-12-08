<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { untrack } from "svelte";
  import { Column, Row } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { activeCount, filterHeading, emptyFilter, filterInput, filterOfList, filterPath, FIXED_LISTS, isFiltered, kindOf, LISTS, listOf, parseFilter, SORTS, yearsLabel, type DiscoverFilter } from "$lib/discoverFilter.js";
  import { titleKeys } from "$lib/externalIds.js";
  import { DISCOVER, DISCOVER_BROWSE_BY, DISCOVER_CHOICES } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import type { DiscoverItem } from "$lib/types.js";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import DiscoverGrid from "$components/discover/DiscoverGrid.svelte";
  import Sheet, { type SheetChoice } from "$components/Sheet.svelte";
  import CatalogSkeleton from "../CatalogSkeleton.svelte";
  import { color, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "$theme";

  let { location }: RouteProps = $props();
  const navigate = useNavigate();
  const query = $derived(location.query);
  const filtered = $derived(isFiltered(query));
  const kind = $derived(kindOf(query));
  const list = $derived(filtered ? "FILTERED" : listOf(query));
  const filter = $derived(filtered ? parseFilter(query) : filterOfList(list, kind));
  const asking = $derived(filtered ? filterPath(filter) : `${kind}:${list}`);
  const plural = $derived(kind === "SERIES" ? "series" : "films");

  // What genres, studios, networks and services are called, for the heading and the panel.
  let genres = $state.raw<{ value: string; name: string }[]>([]);
  let named = $state.raw<Record<string, string>>({});
  $effect(() => {
    const asked = kind;
    void request(DISCOVER_CHOICES, { kind: asked, facet: "GENRE" }).then((data) => { if (asked === kind) genres = data.discoverChoices; }, () => {});
  });
  $effect(() => {
    void request(DISCOVER_BROWSE_BY).then((data) => {
      named = Object.fromEntries([...data.studios, ...data.networks, ...data.services].map((choice) => [choice.value, choice.name]));
    }, () => {});
  });
  const nameOf = (key: (typeof LISTS)[number]["key"], value: string) => key === "genres" ? genres.find((genre) => genre.value === value)?.name : named[value];

  const heading = $derived.by(() => {
    if (!filtered) { const title = FIXED_LISTS[list]!; return typeof title === "string" ? title : title[kind]; }
    return filterHeading(filter, nameOf);
  });

  // Pages are numbered, and every page is a fresh ask of the provider.
  let items = $state.raw<DiscoverItem[]>([]);
  let next = $state(1);
  let total = $state(1);
  let results = $state<number | null>(null);
  let loading = $state(false);
  let error = $state("");
  const keyOf = (item: DiscoverItem) => titleKeys(item.kind, item.externalIds).join();

  $effect(() => {
    asking;
    untrack(() => {
      items = []; next = 1; total = 1; results = null; error = ""; loading = false;
      void more();
    });
  });

  async function more() {
    if (loading || next > total) return;
    loading = true;
    const asked = asking;
    const input = { ids: [], query: null, filter: filtered ? filterInput(filter) : null };
    try {
      const data = await request(DISCOVER, { kind, list: list as never, input, page: next });
      if (asked !== asking) return;
      const seen = new Set(items.map(keyOf));
      items = [...items, ...data.discover.items.filter((item) => !seen.has(keyOf(item)))];
      total = data.discover.totalPages;
      results = data.discover.totalResults ?? null;
      next = data.discover.page + 1;
    } catch (cause) {
      if (asked === asking) error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      if (asked === asking) loading = false;
    }
  }

  const summary = $derived(results == null ? `${kind === "SERIES" ? "Series" : "Films"}, in and out of your library.`
    : results === 0 ? `No ${plural} match.` : `${results.toLocaleString()} ${results === 1 ? plural.replace(/s$/, "") : plural}, in and out of your library.`);

  // ---- the filter panel: a draft, applied as it closes ----------------------------
  type Page = "main" | "kind" | "sort" | "genres" | "from" | "to" | "rating";
  let panel = $state<Page | null>(null);
  // Back on the panel's first page lands on the row just left.
  let lastPage = $state<Page>("kind");
  let draft = $state.raw<DiscoverFilter>(emptyFilter());
  const thisYear = new Date().getFullYear();
  const YEARS = [thisYear, thisYear - 1, ...[2020, 2015, 2010, 2005, 2000, 1990, 1980, 1970, 1960, 1950].filter((year) => year < thisYear - 1)];
  const RATINGS = [5, 6, 7, 8, 9];
  const count = $derived(activeCount(filter));

  function openPanel() { draft = { ...filter, genres: [...filter.genres] }; lastPage = "kind"; panel = "main"; }
  function closePanel() {
    panel = null;
    const path = filterPath(draft);
    if (path !== filterPath(filter) || !filtered) navigate(path, { replace: filtered });
  }
  const set = (change: Partial<DiscoverFilter>) => { draft = { ...draft, ...change }; };
  const extras = $derived(LISTS.filter((entry) => entry.key !== "genres").flatMap((entry) => draft[entry.key].map((value) => ({ key: entry.key, value }))));

  const sheet = $derived.by((): { title: string; subtitle?: string; choices: SheetChoice[]; value: string; pick: (value: string) => void } | null => {
    switch (panel) {
      case null: return null;
      case "main": return {
        title: "Filters", subtitle: "Back shows the results", value: lastPage,
        choices: [
          { value: "kind", label: "Films or series", hint: draft.kind === "SERIES" ? "Series" : "Films", more: true },
          { value: "sort", label: "Sort by", hint: `${SORTS.find((sort) => sort.value === draft.sort)!.label}, ${draft.ascending ? "lowest first" : "highest first"}`, more: true },
          { value: "genres", label: "Genres", hint: draft.genres.length ? draft.genres.map((value) => nameOf("genres", value) ?? value).join(", ") : "Any genre", more: true },
          { value: "from", label: "Released from", hint: draft.fromYear ? String(draft.fromYear) : "Any year", more: true },
          { value: "to", label: "Released up to", hint: draft.toYear ? String(draft.toYear) : "Any year", more: true },
          { value: "rating", label: "Rating at least", hint: draft.minRating ? `${draft.minRating} out of 10` : "Any rating", more: true },
          ...extras.map((extra) => ({ value: `drop:${extra.key}:${extra.value}`, label: `Remove ${nameOf(extra.key, extra.value) ?? "this filter"}`, hint: extra.key === "services" ? "Streaming service" : extra.key === "studios" ? "Studio" : "Network" })),
          ...(activeCount(draft) ? [{ value: "clear", label: "Clear filters", hint: "Start again from everything" }] : []),
        ],
        pick: (value) => {
          if (value === "clear") set({ ...emptyFilter(draft.kind), sort: draft.sort, ascending: draft.ascending });
          else if (value.startsWith("drop:")) {
            const [, key, id] = value.split(":") as [string, "studios" | "networks" | "services", string];
            set({ [key]: draft[key].filter((other) => other !== id) });
          } else { lastPage = value as Page; panel = value as Page; }
        },
      };
      case "kind": return { title: "Films or series", value: draft.kind, choices: [{ value: "MOVIE", label: "Films" }, { value: "SERIES", label: "Series" }],
        // Genre ids differ between films and series, and only series have networks.
        pick: (value) => { if (value !== draft.kind) set({ kind: value as DiscoverFilter["kind"], genres: [], networks: [] }); panel = "main"; } };
      case "sort": return { title: "Sort by", value: `${draft.sort}:${draft.ascending}`,
        choices: SORTS.flatMap((sort) => [false, true].map((ascending) => ({ value: `${sort.value}:${ascending}`, label: `${sort.label}, ${sort.value === "TITLE" ? (ascending ? "A to Z" : "Z to A") : ascending ? "lowest first" : "highest first"}` }))),
        pick: (value) => { const [sort, ascending] = value.split(":"); set({ sort: sort as DiscoverFilter["sort"], ascending: ascending === "true" }); panel = "main"; } };
      case "genres": return { title: "Genres", subtitle: "Titles in any of those picked · Back when done", value: "",
        choices: genres.map((genre) => ({ value: genre.value, label: genre.name, on: draft.genres.includes(genre.value) })),
        pick: (value) => set({ genres: draft.genres.includes(value) ? draft.genres.filter((other) => other !== value) : [...draft.genres, value] }) };
      case "from": case "to": {
        const field = panel === "from" ? "fromYear" : "toYear";
        return { title: panel === "from" ? "Released from" : "Released up to", subtitle: yearsLabel(draft), value: String(draft[field] ?? ""),
          choices: [{ value: "", label: "Any year" }, ...YEARS.map((year) => ({ value: String(year), label: String(year) }))],
          pick: (value) => { set({ [field]: value ? Number(value) : null }); panel = "main"; } };
      }
      case "rating": return { title: "Rating at least", value: String(draft.minRating ?? ""),
        choices: [{ value: "", label: "Any rating" }, ...RATINGS.map((rating) => ({ value: String(rating), label: `${rating} out of 10` }))],
        pick: (value) => { set({ minRating: value ? Number(value) : null }); panel = "main"; } };
    }
  });
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  <!-- Up from the grid's first row reaches Filters. -->
  <Column width={PAGE_WIDTH} height={SCREEN.height} scroll="none" selected={1}>
    <view width={PAGE_WIDTH} height={168} forwardFocus={2}>
      <text y={48} width={PAGE_WIDTH - 420} contain="width" maxLines={1} fontSize={type.heading} fontWeight={weight.bold}>{heading}</text>
      <text y={122} width={PAGE_WIDTH - 420} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>{summary}</text>
      <Row x={PAGE_WIDTH - 400} y={56} width={340} height={68} scroll="none">
        <Button id="discover-filters" label={count && filtered ? `Filters · ${count}` : "Filters"} icon="funnel-simple" onPress={openPanel} />
      </Row>
    </view>
    <view x={-28} width={PAGE_WIDTH + 28} height={SCREEN.height - 168} clipping forwardFocus={0}>
      <view x={28} y={28} width={PAGE_WIDTH} height={SCREEN.height - 196} forwardFocus={0}>
        {#if error && !items.length}
          <CatalogState error title="This list couldn’t load" detail={error} action={() => { error = ""; void more(); }} />
        {:else if !items.length && (loading || next === 1)}
          <CatalogSkeleton />
        {:else if !items.length && filtered}
          <CatalogState icon="funnel-simple" title="Nothing matches these filters" detail="Loosen one, or start again from everything." actionLabel="Change filters" action={openPanel} />
        {:else if !items.length}
          <CatalogState icon="compass" title="Nothing here right now" detail="The provider has nothing on this list. Try another from Discover." />
        {:else}
          {#key asking}
            <DiscoverGrid id="discover-all" {items} onEndReached={() => { if (!error) void more(); }} />
          {/key}
        {/if}
      </view>
    </view>
  </Column>
</view>

{#if sheet}
  {@const open = sheet}
  <Sheet title={open.title} subtitle={open.subtitle} page={panel ?? ""} choices={open.choices} value={open.value}
    onPick={open.pick} onDismiss={() => { if (panel === "main") closePanel(); else panel = "main"; }} />
{/if}
