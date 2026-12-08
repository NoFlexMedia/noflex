<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column } from "svelte-tv-native";
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { parseIdSegment } from "$lib/externalIds.js";
  import { DISCOVER_PERSON } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import type { DiscoverItem } from "$lib/types.js";
  import CatalogState from "$components/CatalogState.svelte";
  import DiscoverRail from "$components/discover/DiscoverRail.svelte";
  import PersonPhoto from "$components/PersonPhoto.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import { color, GUTTER, PAGE_WIDTH, PAGE_X, radius, SCREEN, type, weight } from "$theme";

  /** Someone from a provider's cast or crew, and what they've been in, in and out of the library. */
  let { params }: RouteProps = $props();
  const ids = $derived(parseIdSegment(params.id));
  const detail = createQuery(DISCOVER_PERSON, () => (ids ? { ids } : null));
  const data = $derived(detail.data());
  const person = $derived(data?.discoverPerson);
  const PHOTO = { width: 240, height: 360 };
  const INFO_X = PHOTO.width + 60;
  const INFO_WIDTH = PAGE_WIDTH - INFO_X - GUTTER;
  // Newest first; titles without a year lead, as they're still to come.
  const newest = (items: readonly DiscoverItem[]) => [...items].sort((a, b) => (b.year ?? 9999) - (a.year ?? 9999));
  const facts = $derived(person ? [person.knownFor, person.birthday ? `Born ${person.birthday}${person.placeOfBirth ? ` in ${person.placeOfBirth}` : ""}` : "", person.deathday ? `Died ${person.deathday}` : ""].filter(Boolean).join("  ·  ") : "");
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  {#if !ids || (!data && (detail.error() || !detail.fetching()))}
    <CatalogState y={380} error title="This person is out of reach" detail={detail.error() || undefined} action={ids ? detail.refetch : undefined} />
  {:else if !data || !person}
    <view y={72} width={PHOTO.width} height={PHOTO.height} borderRadius={radius.m} color={color.surface2} skipFocus />
    <view x={INFO_X} y={300} width={600} height={66} borderRadius={radius.s} color={color.surface2} skipFocus />
  {:else}
    <!-- Who they are stays put; only their titles scroll. -->
      <view width={PAGE_WIDTH} height={470} skipFocus>
        <view y={72} width={PHOTO.width} height={PHOTO.height}>
          <PersonPhoto name={person.person.name} url={person.person.photoUrl} width={PHOTO.width} height={PHOTO.height} rounded={radius.m} />
        </view>
        <view x={INFO_X} y={72} width={INFO_WIDTH} height={PHOTO.height} display="flex" flexDirection="column" justifyContent="flexEnd" gap={16}>
          <text fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>PERSON</text>
          <ScriptText width={INFO_WIDTH} maxLines={2} lineHeight={84} fontSize={72} fontWeight={weight.bold} text={person.person.name} />
          {#if facts}
            <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={color.text2}>{facts}</text>
          {/if}
          <text width={1180} contain="width" maxLines={3} lineHeight={40} fontSize={type.body} color={color.text2}>{person.biography ?? ""}</text>
        </view>
      </view>
    <view x={-28} y={470} width={PAGE_WIDTH + 28} height={SCREEN.height - 470} clipping forwardFocus={0}>
      <Column id="person" x={28} width={PAGE_WIDTH} height={SCREEN.height - 470} scroll="auto" gap={8}>
      <DiscoverRail id="person-movies" title="Films" items={newest(data.movies.items)} />
      <DiscoverRail id="person-series" title="Series" items={newest(data.series.items)} />
      {#if !data.movies.items.length && !data.series.items.length}
        <text width={PAGE_WIDTH} height={60} fontSize={type.body} color={color.text2} skipFocus>The provider lists nothing they’ve been in.</text>
      {/if}
      </Column>
    </view>
  {/if}
</view>
