<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  import { tick, untrack } from "svelte";
  import { Column, View, hasFocus, isElementNode, type ElementNode, type NavigableElement } from "svelte-tv-native";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import JumpRail from "$components/JumpRail.svelte";
  import WorkGrid from "$components/WorkGrid.svelte";
  import { cacheEpoch } from "$lib/graphql.svelte.js";
  import { fill, layout, openSections, sectionAt, startsOf, type Part, type Section } from "$lib/sections.js";
  import type { Connection, Work } from "$lib/types.js";
  import CatalogSkeleton from "$pages/CatalogSkeleton.svelte";
  import { color, GUTTER, PAGE_WIDTH, POSTER, SCREEN, SQUARE, type } from "$theme";

  type Page = { items: Work[]; cursor: string | null; epoch: number; parts?: Part<Work>[] };
  // Keeping the pages of this history entry lets Back find a card beyond the first page.
  const kept = new Map<string, Page>();
  const PAGE = 48;
  // The server's cap on `works(first:)`; one read can then reach the end of most sections above a jump.
  const MOST = 200;
  // Rows read beyond the grid's own window, so a scroll rarely meets a placeholder.
  const AHEAD = 2;
  // A held key or a run along the rail passes many sections; only where it stops is read.
  const SETTLE = 150;

  function keep(key: string, page: Page) {
    kept.delete(key);
    kept.set(key, page);
    if (kept.size > 16) kept.delete(kept.keys().next().value!);
  }

  // Ebooks have no reader on the TV; a mixed library's are left out rather than leading nowhere.
  const usable = (work: Work) => work.kind !== "BOOK";
</script>

<script lang="ts">
  /**
   * `loadSections`: where an order's sections start; with some, the grid holds every work's place from the start.
   * `onAnswer`: the first page, or the failure to read it, is in.
   */
  let { historyKey, loadPage, loadSections, onAnswer, emptyTitle, emptyDetail, errorTitle, square = false, round = false, onOpen }: {
    historyKey: string; square?: boolean; round?: boolean; onOpen?: (work: Work) => void;
    loadPage: (after: string | null, first?: number) => Promise<{ works: Connection<Work> }>;
    loadSections?: () => Promise<readonly Section[]>; onAnswer?: () => void;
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
  let grid: NavigableElement | undefined;
  const columns = $derived(square || round ? 5 : 6);
  const size = $derived(square || round ? SQUARE : POSTER);
  const items = $derived(page?.parts ? layout(page.parts) : page?.items ?? []);
  const starts = $derived(page?.parts ? startsOf(page.parts) : []);
  const sections = $derived(page?.parts && page.parts.length > 1 ? page.parts : undefined);
  /** The card at the top of the grid: the focused one, or the first of the section the rail last moved to. */
  let shown = $state(0);
  const current = $derived(sectionAt(starts, shown));
  const gridRight = $derived(columns * (size.width + 36) - 36);
  const RAIL_Y = 8;

  async function load() {
    if (page?.parts) return void pump(true);
    if (busy || (page && !page.cursor)) return;
    const run = ++ticket;
    const epoch = cacheEpoch();
    const key = historyKey;
    const cursor = page?.cursor ?? null;
    busy = true;
    try {
      // An older linked server has no sections; its grid is the plain list rather than a failure.
      const [found, { works }] = await Promise.all([
        !page && loadSections ? loadSections().catch(() => []) : [],
        loadPage(cursor, PAGE),
      ]);
      if (run !== ticket || epoch !== cacheEpoch()) return;
      const parts = openSections<Work>(found);
      if (parts.length) {
        page = { items: [], cursor: null, epoch, parts: fill(parts, 0, works, usable) };
      } else {
        const items = new Map(page?.items.map((work) => [work.id, work] as const));
        for (const work of works.nodes) if (usable(work)) items.set(work.id, work);
        const next = works.pageInfo?.hasNextPage ? works.pageInfo.endCursor ?? null : null;
        page = { items: [...items.values()], cursor: next === cursor ? null : next, epoch };
      }
      if (retryButton && hasFocus(retryButton)) viewport?.setFocus();
      error = "";
      keep(key, page);
      if (page.parts) near(shown);
    } catch (cause) {
      if (run === ticket) error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      if (run === ticket) busy = false;
    }
  }

  // Sections load where the viewer is, a part at a time, nearest first.
  let want = 0;
  let pumping = -1;
  let settle: ReturnType<typeof setTimeout> | undefined;

  function near(index: number) {
    want = index;
    clearTimeout(settle);
    settle = setTimeout(() => void pump(), SETTLE);
  }

  /** The section with an unread place nearest the viewer, and how many works reach the far side of what they can see. */
  function needed(parts: readonly Part<Work>[], starts: readonly number[]) {
    const row = Math.floor(want / columns);
    const low = Math.max(0, (row - 2 - AHEAD) * columns);
    const high = (row + 2 + 2 + AHEAD) * columns - 1;
    const at = sectionAt(starts, want);
    const order = [...parts.keys()].filter((index) => index >= at).concat([...parts.keys()].filter((index) => index < at).reverse());
    for (const index of order) {
      const part = parts[index]!;
      const start = starts[index]!;
      if (part.done || start > high || start + part.count <= low) continue;
      const missing = Math.min(high, start + part.count - 1) - (start + part.works.length) + 1;
      if (missing > 0) return { index, first: Math.min(MOST, Math.max(PAGE, missing)) };
    }
  }

  async function pump(retrying = false) {
    if (pumping === ticket || (error && !retrying)) return;
    const run = (pumping = ticket);
    const epoch = cacheEpoch();
    const key = historyKey;
    try {
      for (;;) {
        if (!page?.parts) return;
        const next = needed(page.parts, startsOf(page.parts));
        if (!next) return;
        const part = page.parts[next.index]!;
        busy = true;
        const { works } = await loadPage(part.taken ? part.next : part.after ?? null, next.first);
        if (run !== ticket || epoch !== cacheEpoch() || !page?.parts) return;
        page = { ...page, parts: fill(page.parts, next.index, works, usable) };
        keep(key, page);
        error = "";
        if (retryButton && hasFocus(retryButton)) viewport?.setFocus();
      }
    } catch (cause) {
      if (run === ticket) error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      if (pumping === run) { pumping = -1; busy = false; }
    }
  }

  function focusRail(this: ElementNode) {
    const rail = this.children[1];
    if (!sections || !isElementNode(rail)) return false;
    rail.setFocus();
    return true;
  }

  function moveTo(section: number) {
    const start = starts[section];
    if (start === undefined) return;
    shown = start;
    grid?.scrollToIndex?.(start, { noFocus: true });
    near(start);
  }

  async function pick(section: number) {
    moveTo(section);
    // The grid takes focus at its cursor once the window around the section has mounted.
    await tick();
    grid?.setFocus();
  }

  $effect(() => { if (page || error) onAnswer?.(); });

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
    return () => { ++ticket; clearTimeout(settle); };
  });
</script>

{#if items.length}
  <Column y={-28} width={PAGE_WIDTH} height={SCREEN.height - 136} scroll="none" gap={8}>
    <view x={-28} width={PAGE_WIDTH + 28} height={SCREEN.height - 136 - (error ? 132 : 0)} clipping forwardFocus={0}>
      <View x={28} y={28} width={PAGE_WIDTH} height={SCREEN.height - 164 - (error ? 132 : 0)} forwardFocus={0}
        ref={(node) => { viewport = node; }} onRight={focusRail}>
        <WorkGrid {items} {square} {round} {onOpen} {columns} ref={(node) => { grid = node as NavigableElement; }}
          onEndReached={() => { if (!error && !page?.parts) void load(); }}
          onFocusItem={(index) => { shown = index; if (page?.parts) near(index); }} />
        {#if sections}
          <JumpRail x={gridRight} room={PAGE_WIDTH - GUTTER - gridRight} y={RAIL_Y}
            height={SCREEN.height - 164 - RAIL_Y - 24 - (error ? 132 : 0)} {sections} {current} onMove={moveTo} onPick={pick} />
        {/if}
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
