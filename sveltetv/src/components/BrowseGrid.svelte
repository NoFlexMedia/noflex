<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  import { untrack } from "svelte";
  import { Column, View, hasFocus, type ElementNode } from "svelte-tv-native";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import WorkGrid from "$components/WorkGrid.svelte";
  import { cacheEpoch } from "$lib/graphql.svelte.js";
  import type { Connection, Work } from "$lib/types.js";
  import CatalogSkeleton from "$pages/CatalogSkeleton.svelte";
  import { color, PAGE_WIDTH, SCREEN, type } from "$theme";

  type Page = { items: Work[]; cursor: string | null; epoch: number };
  // Keeping the pages of this history entry lets Back find a card beyond the first page.
  const kept = new Map<string, Page>();
</script>

<script lang="ts">
  let { historyKey, loadPage, emptyTitle, emptyDetail, errorTitle, square = false }: {
    historyKey: string; square?: boolean;
    loadPage: (after: string | null) => Promise<{ works: Connection<Work> }>;
    emptyTitle: string; emptyDetail: string; errorTitle: string;
  } = $props();

  let page = $state.raw<Page | undefined>(untrack(() => {
    const saved = kept.get(historyKey);
    return saved?.epoch === cacheEpoch() ? saved : undefined;
  }));
  let busy = $state(false);
  let error = $state("");
  let ticket = 0;
  let viewport: ElementNode | undefined;
  let retryButton: ElementNode | undefined;

  async function load() {
    if (busy || (page && !page.cursor)) return;
    const run = ++ticket;
    const epoch = cacheEpoch();
    const key = historyKey;
    const cursor = page?.cursor ?? null;
    busy = true;
    try {
      const { works } = await loadPage(cursor);
      if (run !== ticket || epoch !== cacheEpoch()) return;
      const items = new Map(page?.items.map((work) => [work.id, work] as const));
      // Ebooks have no reader on the TV; a mixed library's are left out rather than leading nowhere.
      for (const work of works.nodes) if (work.kind !== "BOOK") items.set(work.id, work);
      const next = works.pageInfo?.hasNextPage ? works.pageInfo.endCursor ?? null : null;
      page = { items: [...items.values()], cursor: next === cursor ? null : next, epoch };
      if (retryButton && hasFocus(retryButton)) viewport?.setFocus();
      error = "";
      kept.delete(key);
      kept.set(key, page);
      if (kept.size > 16) kept.delete(kept.keys().next().value!);
    } catch (cause) {
      if (run === ticket) error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      if (run === ticket) busy = false;
    }
  }

  $effect(() => {
    const epoch = cacheEpoch();
    untrack(() => {
      if (page?.epoch !== epoch) {
        page = undefined;
        error = "";
        busy = false;
        void load();
      }
    });
    return () => { ++ticket; };
  });
</script>

{#if page?.items.length}
  <Column y={-28} width={PAGE_WIDTH} height={SCREEN.height - 136} scroll="none" gap={8}>
    <view x={-28} width={PAGE_WIDTH + 28} height={SCREEN.height - 136 - (error ? 132 : 0)} clipping forwardFocus={0}>
      <View x={28} y={28} width={PAGE_WIDTH} height={SCREEN.height - 164 - (error ? 132 : 0)} forwardFocus={0}
        ref={(node) => { viewport = node; }}>
        <WorkGrid items={page.items} {square} columns={square ? 5 : 6} onEndReached={() => { if (!error) void load(); }} />
      </View>
    </view>
    {#if error}
      <view width={PAGE_WIDTH} height={116} forwardFocus={0}>
        <View y={42} width={260} height={68} forwardFocus={0} ref={(node) => { retryButton = node; }}>
          <Button label={busy ? "Retrying…" : "Try again"} onPress={load} />
        </View>
        <text width={PAGE_WIDTH - 64} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>{error}</text>
      </view>
    {/if}
  </Column>
{:else if error}
  <CatalogState error title={errorTitle} detail={error} action={load} {busy} />
{:else if page}
  <CatalogState title={emptyTitle} detail={emptyDetail} />
{:else}
  <CatalogSkeleton />
{/if}
