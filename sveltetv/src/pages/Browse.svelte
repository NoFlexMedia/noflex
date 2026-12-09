<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { categoryBySlug } from "$lib/categories.js";
  import { CATEGORY_SHELVES, CATEGORY_WORKS } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import BrowseGrid from "$components/BrowseGrid.svelte";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import HeroRails from "$components/HeroRails.svelte";
  import CatalogPage from "./CatalogPage.svelte";
  import AudiobookShelf from "./books/AudiobookShelf.svelte";
  import Music from "./music/Music.svelte";
  import CatalogSkeleton from "./CatalogSkeleton.svelte";
  import { color, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "$theme";

  let { params, location }: RouteProps = $props();
  const navigate = useNavigate();
  const category = $derived(categoryBySlug(params.category ?? ""));
  const shelves = createQuery(CATEGORY_SHELVES, () => category?.shelves ? { category: category.value } : null);
  const ALL_HEIGHT = 76;
  const rows = $derived([
    { id: "recommended", title: "Recommended", works: shelves.data()?.recommendations.nodes },
    { id: "newly-released", title: "Newly released", works: shelves.data()?.newlyReleased.nodes },
    { id: "recently-added", title: "Recently added", works: shelves.data()?.recentlyAdded.nodes },
  ]);
</script>

{#if category?.value === "MUSIC"}
  {#key location.key}
    <Music historyKey={location.key} />
  {/key}
{:else if category?.value === "AUDIOBOOKS"}
  {#key location.key}
    <AudiobookShelf title={category.label} category={category.value} historyKey={location.key} />
  {/key}
{:else if category?.shelves && shelves.data()}
  {@const known = category}
  {#key known.slug}
    <!-- A category's shelves read as Home does: the focused card described above them. -->
    <view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
      <text y={44} height={44} lineHeight={44} fontSize={type.lead} fontWeight={weight.semibold} color={color.text2}>{known.label}</text>
      <HeroRails id={`shelves-${known.slug}`} rails={rows}>
        {#snippet top()}
          <view width={PAGE_WIDTH} height={ALL_HEIGHT} forwardFocus={0}>
            <Button id="browse-all" label={`All ${known.label}`} icon="caret-right" onPress={() => navigate(`/browse/${known.slug}/all`)} />
          </view>
        {/snippet}
      </HeroRails>
    </view>
  {/key}
{:else}
<CatalogPage title={category?.label ?? "Browse"}>
  {#if category}
    {@const known = category}
    {#key known.slug}
      {#if known.shelves}
        {#if shelves.error()}
          <CatalogState error title={`${known.label} is out of reach`} detail={shelves.error()} action={shelves.refetch} />
        {:else}
          <CatalogSkeleton rows={1} />
        {/if}
      {:else}
        {#key location.key}
          <BrowseGrid historyKey={location.key} loadPage={(after) => request(CATEGORY_WORKS, { category: known.value, after })}
            emptyTitle={`No ${known.label.toLowerCase()} yet`} emptyDetail="Nothing here so far." errorTitle={`${known.label} is out of reach`} />
        {/key}
      {/if}
    {/key}
  {:else}
    <CatalogState error title="There’s nothing here" detail="This category doesn’t exist on this server." />
  {/if}
</CatalogPage>
{/if}
