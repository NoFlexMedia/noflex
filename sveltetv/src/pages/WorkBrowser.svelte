<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  import { CATEGORY_WORKS, LIBRARY_WORKS, WORK_SECTIONS } from "$lib/graphql/documents.js";
  import type { VariablesOf } from "$lib/graphql/document.js";

  type SortOrder = NonNullable<VariablesOf<typeof LIBRARY_WORKS>["sort"]>;
  // The web's orders, in its order.
  const SORTS: readonly { value: SortOrder; label: string }[] = [
    { value: "DATE_ADDED_DESC", label: "Recently added" },
    { value: "TITLE_ASC", label: "Title A–Z" },
    { value: "TITLE_DESC", label: "Title Z–A" },
    { value: "YEAR_DESC", label: "Newest release" },
    { value: "YEAR_ASC", label: "Oldest release" },
    { value: "DATE_RELEASED_DESC", label: "Release date" },
    { value: "RANDOM", label: "Shuffle" },
  ];
</script>

<script lang="ts">
  import type { ElementNode } from "svelte-tv-native";
  import { request } from "$lib/graphql.svelte.js";
  import { app, BROWSE_SORT_KEY, saveBrowseSort } from "$lib/session.svelte.js";
  import type { ContentCategory } from "$lib/types.js";
  import { attempt } from "$lib/ui.svelte.js";
  import BrowseGrid from "$components/BrowseGrid.svelte";
  import Button from "$components/Button.svelte";
  import Sheet from "$components/Sheet.svelte";
  import { PAGE_WIDTH, PAGE_X, POSTER, SCREEN, type, weight } from "$theme";

  /** A library's or a category's works in the order the viewer last chose for it, on any device. */
  let { title, library, category, historyKey, emptyTitle, emptyDetail, errorTitle }: {
    title: string; library?: string; category?: ContentCategory; historyKey: string;
    emptyTitle: string; emptyDetail: string; errorTitle: string;
  } = $props();
  const key = $derived(`${BROWSE_SORT_KEY}${library ? `library.${library}` : `category.${category}`}`);
  const sort = $derived(SORTS.find((item) => item.value === app.browseSorts[key]) ?? SORTS[1]!);
  let sorting = $state(false);
  let answered = $state(false);
  let body: ElementNode | undefined;
  let sortButton: ElementNode | undefined;
  // Right-aligned over the grid's last column, clear of the clock above the rail.
  const SORT_RIGHT = 6 * (POSTER.width + 36) - 36;

  function loadPage(order: SortOrder, after: string | null, first?: number) {
    return library ? request(LIBRARY_WORKS, { library, sort: order, first, after }) : request(CATEGORY_WORKS, { category: category!, sort: order, first, after });
  }
  async function loadSections(order: SortOrder) {
    return (await request(WORK_SECTIONS, { library: library ?? null, category: category ?? null, sort: order })).workSections;
  }
</script>

<!-- The grid comes before the order in the scene, so the page opens on its first title. -->
<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  <view x={-28} y={136} width={PAGE_WIDTH + 28} height={SCREEN.height - 136} clipping forwardFocus={0}
    ref={(node) => { body = node; }} onUp={() => { sortButton?.setFocus(); return true; }}>
    <view x={28} y={28} width={PAGE_WIDTH} height={SCREEN.height - 164} forwardFocus={0}>
      {#key sort.value}
        {@const order = sort.value}
        <BrowseGrid historyKey={`${historyKey}:${order}`} loadPage={(after, first) => loadPage(order, after, first)}
          loadSections={() => loadSections(order)} onAnswer={() => { answered = true; }} {emptyTitle} {emptyDetail} {errorTitle} />
      {/key}
    </view>
  </view>
  <text y={48} fontSize={type.heading} fontWeight={weight.bold}>{title}</text>
  <!-- Until the grid answers, the order would be the page's only control and keep the focus meant for its first title. -->
  <view y={52} width={SORT_RIGHT} height={64} display="flex" justifyContent="flexEnd" flexBoundary="fixed" forwardFocus={0}
    skipFocus={!answered} onDown={() => { body?.setFocus(); return true; }}>
    <Button id="browse-sort" label={`Sort: ${sort.label}`} icon="funnel-simple" ref={(node) => { sortButton = node; }}
      onPress={() => { sorting = true; }} />
  </view>
</view>

{#if sorting}
  <Sheet title="Sort by" value={sort.value} choices={SORTS.map((item) => ({ value: item.value, label: item.label }))}
    onPick={(value) => { sorting = false; if (value !== sort.value) void attempt(() => saveBrowseSort(key, value)); }}
    onDismiss={() => { sorting = false; }} />
{/if}
