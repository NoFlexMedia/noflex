<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, Row } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { browseFacet, browseFilter, browseRadio, browseValues, type BrowseKey } from "$music/browse";
  import { MUSIC_ALBUMS, MUSIC_BROWSE_FACETS } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import { music, startRadio } from "$lib/music/engine.svelte.js";
  import type { RadioKind } from "$lib/music/types.js";
  import BrowseGrid from "$components/BrowseGrid.svelte";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import { color, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "$theme";

  /**
   * One genre's, mood's, style's, decade's or label's albums (DESIGN.md Music, Browse),
   * with its radio first: Music's Browse tab opens one from its values.
   */
  let { params }: RouteProps = $props();
  const navigate = useNavigate();
  const key = $derived((params.key ?? "genre") as BrowseKey);
  const value = $derived(decodeURIComponent(params.value ?? ""));
  const facet = $derived(browseFacet(key));
  const facets = createQuery(MUSIC_BROWSE_FACETS, () => ({} as never));
  const choice = $derived(browseValues(facets.data()?.workFacets ?? [], key).find((each) => each.value === value));
  const label = $derived(choice?.label ?? (key === "decade" ? `${Number.parseInt(value, 10)}s` : value));
  const radio = $derived(browseRadio(key, value));
  const busy = $derived(music.preparing === radio.value);
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  {#if !facet}
    <CatalogState icon="compass" title="Nothing to browse here" detail="Pick a genre, mood, style, decade or label from Music’s Browse tab." />
  {:else}
    <Column width={PAGE_WIDTH} height={SCREEN.height} gap={0} scroll="none" selected={0}>
      <view width={PAGE_WIDTH} height={262} forwardFocus={0}>
        <Row y={170} width={PAGE_WIDTH} height={64} gap={14} scroll="none">
          <Button id="browse-radio" label={busy ? "Starting…" : `${label} radio`} icon="radio" primary autofocus
            onPress={() => void startRadio({ kind: radio.kind as RadioKind, value: radio.value })} />
        </Row>
        <!-- After the row, so the wrapper's focus goes to the row. -->
        <text y={44} fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3} skipFocus>{facet.one.toUpperCase()}</text>
        <text y={80} width={PAGE_WIDTH - 64} contain="width" maxLines={1} fontSize={type.heading} fontWeight={weight.bold} skipFocus>{label}</text>
      </view>
      <view x={-28} width={PAGE_WIDTH + 28} height={SCREEN.height - 262} clipping forwardFocus={0}>
        <view x={28} y={28} width={PAGE_WIDTH} height={SCREEN.height - 290} forwardFocus={0}>
          {#key `${key}:${value}`}
            <BrowseGrid historyKey={`music-browse:${key}:${value}`} square onOpen={(work) => navigate(`/works/${work.id}`)}
              loadPage={(after) => request(MUSIC_ALBUMS, { sort: "TITLE_ASC" as never, filter: browseFilter(key, value) as never, after }) as never}
              emptyTitle="No albums here" emptyDetail="Albums show here once they carry it." errorTitle="These albums are out of reach" />
          {/key}
        </view>
      </view>
    </Column>
  {/if}
</view>
