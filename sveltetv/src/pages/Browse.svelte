<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { categoryBySlug } from "$lib/categories.js";
  import { CATEGORY_SHELVES, CATEGORY_WORKS } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import type { Work } from "$lib/types.js";
  import BrowseGrid from "$components/BrowseGrid.svelte";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import WorkRail from "$components/WorkRail.svelte";
  import CatalogPage from "./CatalogPage.svelte";
  import AudiobookShelf from "./books/AudiobookShelf.svelte";
  import CatalogSkeleton from "./CatalogSkeleton.svelte";
  import { PAGE_WIDTH, SCREEN } from "$theme";

  let { params, location }: RouteProps = $props();
  const navigate = useNavigate();
  const category = $derived(categoryBySlug(params.category ?? ""));
  const shelves = createQuery(CATEGORY_SHELVES, () => category?.shelves ? { category: category.value } : null);
  const open = (work: Work) => navigate(`/works/${work.id}`);
  const rows = $derived([
    { id: "recommended", title: "Recommended", works: shelves.data()?.recommendations.nodes },
    { id: "newly-released", title: "Newly released", works: shelves.data()?.newlyReleased.nodes },
    { id: "recently-added", title: "Recently added", works: shelves.data()?.recentlyAdded.nodes },
  ]);
</script>

{#if category?.value === "AUDIOBOOKS"}
  {#key location.key}
    <AudiobookShelf title={category.label} category={category.value} historyKey={location.key} />
  {/key}
{:else}
<CatalogPage title={category?.label ?? "Browse"}>
  {#if category}
    {@const known = category}
    {#key known.slug}
      {#if known.shelves}
        {#if shelves.data()}
          <Column id={`shelves-${known.slug}`} width={PAGE_WIDTH} height={SCREEN.height * 2} scroll="always" gap={8}>
            <Button id="browse-all" label={`All ${known.label}`} icon="caret-right" onPress={() => navigate(`/browse/${known.slug}/all`)} />
            {#each rows as row (row.id)}
              {#if row.works?.length}
                <WorkRail id={row.id} title={row.title} works={row.works} onOpen={open} onMenu={openWorkMenu} />
              {/if}
            {/each}
          </Column>
        {:else if shelves.error()}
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
