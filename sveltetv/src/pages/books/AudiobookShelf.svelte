<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  // Where each shelf was left, so Back from a book returns to the same view and order.
  const kept = new Map<string, { view: View; sort: string }>();
  type View = "books" | "series" | "authors";
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { Column, Row } from "svelte-tv-native";
  import { useNavigate } from "svelte-tv-native/primitives/router";
  import { AUDIOBOOK_GROUPS, AUDIOBOOK_SHELF } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import type { ContentCategory } from "$lib/types.js";
  import BrowseGrid from "$components/BrowseGrid.svelte";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import GroupGrid, { type Group } from "$components/GroupGrid.svelte";
  import Sheet from "$components/Sheet.svelte";
  import CatalogSkeleton from "../CatalogSkeleton.svelte";
  import { color, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "$theme";

  /** A category's or a library's audiobooks, by title, series or author, in the server's order. */
  let { title, category, library, historyKey }: { title: string; category?: ContentCategory; library?: string; historyKey: string } = $props();
  const navigate = useNavigate();
  const SORTS = [
    { value: "TITLE_ASC", label: "Title" },
    { value: "AUTHOR_ASC", label: "Author" },
    { value: "SERIES_ASC", label: "Series" },
    { value: "DATE_ADDED_DESC", label: "Recently added" },
    { value: "DATE_RELEASED_DESC", label: "Release date" },
  ] as const;
  const saved = untrack(() => kept.get(historyKey));
  let view = $state<View>(saved?.view ?? "books");
  let sort = $state(saved?.sort ?? "TITLE_ASC");
  let sorting = $state(false);
  $effect(() => { kept.set(historyKey, { view, sort }); if (kept.size > 16) kept.delete(kept.keys().next().value!); });

  // Series and authors, a page at a time.
  let groups = $state.raw<Group[] | null>(null);
  let cursor: string | null = null;
  let more = true;
  let loading = false;
  let error = $state("");
  $effect(() => {
    const by = view === "series" ? "SERIES" : view === "authors" ? "AUTHOR" : null;
    untrack(() => { groups = null; cursor = null; more = true; error = ""; if (by) void loadGroups(by); });
  });
  const count = (n: number) => (n === 1 ? "1 audiobook" : `${n} audiobooks`);
  async function loadGroups(by: "SERIES" | "AUTHOR") {
    if (loading || !more) return;
    loading = true;
    const asked = view;
    try {
      const page = (await request(AUDIOBOOK_GROUPS, { by, category: category ?? null, library: library ?? null, after: cursor })).bookGroups;
      if (asked !== view) return;
      groups = [...(groups ?? []), ...page.nodes.map((group) => ({ id: group.tag.id, name: by === "AUTHOR" ? group.tag.display : group.sortName, detail: count(group.workCount), works: group.works }))];
      cursor = page.pageInfo.endCursor ?? null;
      more = page.pageInfo.hasNextPage;
    } catch (cause) {
      if (asked === view) error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      loading = false;
    }
  }
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  <Column width={PAGE_WIDTH} height={SCREEN.height} scroll="none" selected={1}>
    <view width={PAGE_WIDTH} height={168} forwardFocus={1}>
      <text y={48} fontSize={type.heading} fontWeight={weight.bold}>{title}</text>
      <Row x={PAGE_WIDTH - 1000} y={56} width={940} height={68} gap={14} scroll="none">
        <Button id="shelf-books" label="Audiobooks" primary={view === "books"} onPress={() => { view = "books"; }} />
        <Button id="shelf-series" label="Series" primary={view === "series"} onPress={() => { view = "series"; }} />
        <Button id="shelf-authors" label="Authors" primary={view === "authors"} onPress={() => { view = "authors"; }} />
        {#if view === "books"}
          <Button id="shelf-sort" label={`Sort: ${SORTS.find((item) => item.value === sort)?.label}`} icon="funnel-simple" onPress={() => { sorting = true; }} />
        {/if}
      </Row>
    </view>
    <view x={-28} width={PAGE_WIDTH + 28} height={SCREEN.height - 168} clipping forwardFocus={0}>
      <view x={28} y={28} width={PAGE_WIDTH} height={SCREEN.height - 196} forwardFocus={0}>
        {#if view === "books"}
          {#key `${historyKey}:${sort}`}
            <BrowseGrid historyKey={`${historyKey}:${sort}`} square
              loadPage={(after) => request(AUDIOBOOK_SHELF, { category: category ?? null, library: library ?? null, sort: sort as never, after })}
              emptyTitle="No audiobooks here yet" emptyDetail="Check back after the next scan." errorTitle="This shelf is out of reach" />
          {/key}
        {:else if error && !groups}
          <CatalogState error title="This shelf is out of reach" detail={error} action={() => { error = ""; void loadGroups(view === "series" ? "SERIES" : "AUTHOR"); }} />
        {:else if !groups}
          <CatalogSkeleton columns={5} width={300} height={300} />
        {:else if !groups.length}
          <CatalogState icon="books" title={view === "series" ? "No series yet" : "No authors yet"}
            detail={view === "series" ? "Books join a series when their files or a metadata provider say which one they’re in." : "Authors show once a book’s files or a metadata provider name them."} />
        {:else}
          {#key view}
            <GroupGrid id={`shelf-${view}`} items={groups} onOpen={(group) => navigate(view === "series" ? `/book-series/${group.id}` : `/people/${group.id}`)}
              onEndReached={() => void loadGroups(view === "series" ? "SERIES" : "AUTHOR")} />
          {/key}
        {/if}
      </view>
    </view>
  </Column>
</view>

{#if sorting}
  <Sheet title="Sort audiobooks" value={sort} choices={SORTS.map((item) => ({ value: item.value, label: item.label }))}
    onPick={(value) => { sort = value; sorting = false; }} onDismiss={() => { sorting = false; }} />
{/if}
