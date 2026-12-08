<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { idInputs } from "$lib/externalIds.js";
  import { DISCOVER, LIBRARY_PERSON } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import { discovery } from "$lib/requests.svelte.js";
  import type { DiscoverItem } from "$lib/types.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import CatalogState from "$components/CatalogState.svelte";
  import DiscoverRail from "$components/discover/DiscoverRail.svelte";
  import WorkRail from "$components/WorkRail.svelte";
  import PersonPhoto from "$components/PersonPhoto.svelte";
  import { color, GUTTER, PAGE_WIDTH, PAGE_X, radius, SCREEN, type, weight } from "$theme";

  /** Someone credited in the library: what's known of them, their titles here and, with Discover on, beyond. */
  let { params }: RouteProps = $props();
  const navigate = useNavigate();
  const query = createQuery(LIBRARY_PERSON, () => (params.id ? { id: params.id } : null));
  const tag = $derived(query.data()?.tag);
  const person = $derived(tag?.person);
  // Ebooks have no reader here.
  const works = $derived((tag?.works.nodes ?? []).filter((work) => work.kind !== "BOOK"));
  const books = $derived(works.filter((work) => work.kind === "AUDIO_BOOK"));
  const titles = $derived(works.filter((work) => work.kind !== "AUDIO_BOOK"));
  const PHOTO = { width: 240, height: 360 };
  const INFO_X = PHOTO.width + 60;
  const INFO_WIDTH = PAGE_WIDTH - INFO_X - GUTTER;
  const facts = $derived(person ? [person.born ? `Born ${person.born}${person.birthplace ? ` in ${person.birthplace}` : ""}` : "", person.died ? `Died ${person.died}` : ""].filter(Boolean).join("  ·  ") : "");

  let outside = $state.raw<{ movies: DiscoverItem[]; series: DiscoverItem[] }>({ movies: [], series: [] });
  $effect(() => {
    outside = { movies: [], series: [] };
    const ids = idInputs(person?.externalIds ?? []);
    if (!discovery.enabled || !ids.length) return;
    let stale = false;
    const credits = (kind: "MOVIE" | "SERIES") => request(DISCOVER, { kind, list: "PERSON_CREDITS", input: { ids, query: null }, page: 1 })
      .then((data) => data.discover.items.filter((item) => !item.work), () => []);
    void Promise.all([credits("MOVIE"), credits("SERIES")]).then(([movies, series]) => { if (!stale) outside = { movies, series }; });
    return () => { stale = true; };
  });
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  {#if !tag && (query.error() || !query.fetching())}
    <CatalogState y={380} error title="This person is out of reach" detail={query.error() || undefined} action={query.refetch} />
  {:else if !tag}
    <view y={72} width={PHOTO.width} height={PHOTO.height} borderRadius={radius.m} color={color.surface2} skipFocus />
  {:else}
    <!-- Who they are stays put; only their titles scroll. -->
      <view width={PAGE_WIDTH} height={470} skipFocus>
        <view y={72} width={PHOTO.width} height={PHOTO.height}>
          <PersonPhoto name={tag.display} url={person?.photo?.url} width={PHOTO.width} height={PHOTO.height} rounded={radius.m} />
        </view>
        <view x={INFO_X} y={72} width={INFO_WIDTH} height={PHOTO.height} display="flex" flexDirection="column" justifyContent="flexEnd" gap={16}>
          <text fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>PERSON</text>
          <text width={INFO_WIDTH} contain="width" maxLines={2} lineHeight={84} fontSize={72} fontWeight={weight.bold}>{tag.display}</text>
          {#if facts}<text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={color.text2}>{facts}</text>{/if}
          <text width={1180} contain="width" maxLines={3} lineHeight={40} fontSize={type.body} color={color.text2}>{person?.biography ?? ""}</text>
        </view>
      </view>
    <view x={-28} y={470} width={PAGE_WIDTH + 28} height={SCREEN.height - 470} clipping forwardFocus={0}>
      <Column id="library-person" x={28} width={PAGE_WIDTH} height={SCREEN.height - 470} scroll="auto" gap={8}>
      {#if books.length}
        <WorkRail id="person-books" title="Audiobooks" works={books} square onOpen={(work) => navigate(`/works/${work.id}`)} onMenu={openWorkMenu} />
      {/if}
      {#if titles.length}
        <WorkRail id="person-library" title="In your library" works={titles} onOpen={(work) => navigate(`/works/${work.id}`)} onMenu={openWorkMenu} />
      {/if}
      <DiscoverRail id="person-movies" title="Films" items={outside.movies} />
      <DiscoverRail id="person-series" title="Series" items={outside.series} />
      </Column>
    </view>
  {/if}
</view>
