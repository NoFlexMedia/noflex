<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  import { onDestroy, tick, untrack } from "svelte";
  import { Column, View, hasFocus, isElementNode, type ElementNode, type NavigableElement } from "svelte-tv-native";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import JumpRail from "$components/JumpRail.svelte";
  import WorkGrid from "$components/WorkGrid.svelte";
  import { cacheEpoch } from "$lib/graphql.svelte.js";
  import { fill, layout, needed, openSections, PAGE, sectionAt, startsOf, type Part, type Section } from "$lib/sections.js";
  import type { Connection, Work } from "$lib/types.js";
  import CatalogSkeleton from "$pages/CatalogSkeleton.svelte";
  import { color, GUTTER, PAGE_WIDTH, POSTER, SCREEN, SQUARE, type } from "$theme";

  type Page = { epoch: number; parts: Part<Work>[]; position?: number };
  // Back needs the window around the card that opened a title and the cursors leading to it.
  const kept = new Map<string, Page>();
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
  const items = $derived(page ? layout(page.parts) : []);
  const starts = $derived(page ? startsOf(page.parts) : []);
  const sections = $derived(page && page.parts.length > 1 ? page.parts : undefined);
  /** The card at the top of the grid: the focused one, or the first of the section the rail last moved to. */
  let shown = $state(untrack(() => page?.position ?? 0));
  // Mount Back's window immediately, before focus recovery can pick a card in the buffer.
  onDestroy(() => { if (page) page.position = shown; });
  const current = $derived(sectionAt(starts, shown));
  const gridRight = $derived(columns * (size.width + 36) - 36);
  const RAIL_Y = 8;

  async function load() {
    if (page) return pump(true);
    if (busy) return;
    const run = ++ticket;
    const epoch = cacheEpoch();
    const key = historyKey;
    busy = true;
    try {
      // An older linked server has no sections; its grid is the plain list rather than a failure.
      const [found, { works }] = await Promise.all([
        loadSections ? loadSections().catch(() => []) : [],
        loadPage(null, PAGE),
      ]);
      if (run !== ticket || epoch !== cacheEpoch()) return;
      const parts = openSections<Work>(found);
      page = { epoch, parts: fill(parts, { index: 0, after: null, first: PAGE }, works, usable, 0) };
      error = "";
      keep(key, page);
      near(shown);
    } catch (cause) {
      if (run === ticket) error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      if (run === ticket) busy = false;
    }
  }

  // Sections load where the viewer is, a part at a time, nearest first.
  let pumping = -1;
  let settle: ReturnType<typeof setTimeout> | undefined;

  function near(index: number, rail = false) {
    shown = index;
    // Skip letters passed on the rail, but keep fetching during a held Down press.
    if (rail) clearTimeout(settle);
    else if (settle !== undefined) return;
    settle = setTimeout(() => { settle = undefined; void pump(); }, SETTLE);
  }

  async function pump(retrying = false) {
    if (pumping === ticket || (error && !retrying)) return;
    const run = (pumping = ticket);
    const epoch = cacheEpoch();
    const key = historyKey;
    try {
      for (;;) {
        if (!page) return;
        const next = needed(page.parts, shown, columns);
        if (!next) {
          if (retryButton && hasFocus(retryButton)) viewport?.setFocus();
          error = "";
          return;
        }
        busy = true;
        const { works } = await loadPage(next.after, next.first);
        if (run !== ticket || epoch !== cacheEpoch() || !page) return;
        page = { ...page, parts: fill(page.parts, next, works, usable, shown) };
        keep(key, page);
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
    grid?.scrollToIndex?.(start, { noFocus: true });
    near(start, true);
  }

  async function pick(section: number) {
    moveTo(section);
    // The grid takes focus at its cursor once the window around the section has mounted.
    await tick();
    grid?.setFocus();
  }

  $effect(() => { if (page || error) onAnswer?.(); });

  // Down can be thousands of rows away from the retry button.
  $effect(() => {
    if (error && !items[shown] && grid && hasFocus(grid)) retryButton?.setFocus();
  });

  $effect(() => {
    const epoch = cacheEpoch();
    untrack(() => {
      if (page?.epoch !== epoch) {
        page = undefined;
        shown = 0;
        settle = undefined;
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
        <WorkGrid {items} {square} {round} {onOpen} {columns} selected={page?.position} ref={(node) => { grid = node as NavigableElement; }}
          onEndReached={() => void pump()} onFocusItem={near} />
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
