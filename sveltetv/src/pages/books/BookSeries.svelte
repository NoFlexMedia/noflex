<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { positionValue } from "$lib/books.js";
  import { TAG_WORKS } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import CatalogState from "$components/CatalogState.svelte";
  import WorkGrid from "$components/WorkGrid.svelte";
  import CatalogPage from "../CatalogPage.svelte";
  import CatalogSkeleton from "../CatalogSkeleton.svelte";

  /** A series' books, in their order in it. */
  let { params }: RouteProps = $props();
  const series = createQuery(TAG_WORKS, () => (params.id ? { id: params.id } : null));
  const tag = $derived(series.data()?.tag);
  const books = $derived.by(() => {
    if (!tag) return [];
    const placeIn = (work: (typeof tag.works.nodes)[number]) => work.bookSeries.find((place) => place.series.id === tag.id)?.position;
    return [...tag.works.nodes].filter((work) => work.kind !== "BOOK")
      .sort((a, b) => positionValue(placeIn(a)) - positionValue(placeIn(b)) || a.title.localeCompare(b.title));
  });
</script>

<CatalogPage title={tag?.display ?? "Series"}>
  {#if books.length}
    <WorkGrid id="series-books" items={books} square columns={5} />
  {:else if series.error()}
    <CatalogState error title="This series is out of reach" detail={series.error()} action={series.refetch} />
  {:else if tag}
    <CatalogState icon="books" title="Nothing here to listen to" detail="This series has no audiobooks in your libraries." />
  {:else}
    <CatalogSkeleton columns={5} width={300} height={300} />
  {/if}
</CatalogPage>
