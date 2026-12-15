<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { tick, untrack } from "svelte";
  import { fade } from "svelte/transition";
  import { expoOut } from "svelte/easing";
  import { sectionAt, sectionAtOffset, sectionForKey, sectionStarts } from "$lib/jumpRail.js";
  import { motionMs } from "$lib/ui.svelte.js";
  import JumpRail from "$components/JumpRail.svelte";
  import PosterSkeleton from "$components/PosterSkeleton.svelte";
  import WorkCard from "$components/WorkCard.svelte";

  /**
   * A poster grid in an order with sections, laid out whole: every section
   * holds its count of places from the start, its titles paged in as it nears
   * the screen, and only rows near the screen are in the page. The jump rail
   * runs beside it, and typing a letter while the grid has focus jumps there.
   * `listing` is a `SectionedListing` once its sections are read; until then
   * `items`, the list's first pages, stand alone. `descending` says letters
   * run Z to A; `railLabel` names the rail.
   */
  let { listing = null, items = [], refreshing = false, descending = false, railLabel } = $props();

  // A jump puts its row this far under the top bar.
  const MARGIN = 16;

  let root = $state();
  let probe = $state();
  let columns = $state(1);
  let cardHeight = $state(0);
  let rowGap = $state(0);
  /** How far the page has scrolled into the grid from under the top bar, and the window's height. */
  let offset = $state(0);
  let viewport = $state(800);

  let blocks = $derived(listing?.sections ?? [{ count: items.length, items }]);
  let starts = $derived(sectionStarts(blocks));
  let total = $derived(blocks.reduce((sum, block) => sum + block.count, 0));
  let pitch = $derived(cardHeight + rowGap);
  let rows = $derived(Math.ceil(total / columns));
  let height = $derived(rows && cardHeight ? rows * pitch - rowGap : 0);

  // Drawn: most of a screen above and two below. Read: further still.
  let firstRow = $derived(pitch ? Math.max(0, Math.floor((offset - viewport * 0.75) / pitch)) : 0);
  let lastRow = $derived(pitch ? Math.min(rows, Math.ceil((offset + viewport * 1.75) / pitch)) : 0);
  let slots = $derived(Array.from({ length: Math.max(0, Math.min(total, lastRow * columns) - firstRow * columns) }, (_, i) => firstRow * columns + i));

  $effect(() => {
    if (!listing || !pitch) return;
    const from = Math.max(0, Math.floor((offset - viewport * 1.5) / pitch)) * columns;
    const to = Math.min(total, Math.ceil((offset + viewport * 3) / pitch) * columns) - 1;
    // Scrubbing sweeps past sections it doesn't stop at: read what's near once the grid settles.
    const timer = setTimeout(() => untrack(() => {
      if (to < from) return;
      for (let index = sectionAt(starts, from); index < blocks.length && starts[index] <= to; index++) {
        void listing.load(index, to - starts[index] + 1);
      }
    }), 90);
    return () => clearTimeout(timer);
  });

  // Seeds are read only once the first pages match the order being shown.
  $effect(() => {
    if (listing && !refreshing) {
      const first = items;
      untrack(() => listing.seed(first));
    }
  });

  const covered = () => parseFloat(getComputedStyle(root).getPropertyValue("--topbar-h")) || 0;
  function measure() {
    if (!root) return;
    offset = covered() - root.getBoundingClientRect().top;
    viewport = window.innerHeight;
  }

  // A new width can change the columns and the cards' height; the title at
  // the top of the screen stays where it was.
  async function layOut() {
    if (!probe?.firstElementChild) return;
    const style = getComputedStyle(probe);
    const nextColumns = Math.max(1, style.gridTemplateColumns.split(" ").filter(Boolean).length);
    const nextHeight = probe.firstElementChild.getBoundingClientRect().height;
    const nextGap = parseFloat(style.rowGap) || 0;
    if (nextColumns === columns && nextHeight === cardHeight && nextGap === rowGap) return;
    const reading = offset + MARGIN;
    const anchor = pitch && reading > 0 ? { index: Math.floor(reading / pitch) * columns, into: (reading % pitch) / pitch } : null;
    columns = nextColumns;
    cardHeight = nextHeight;
    rowGap = nextGap;
    if (!anchor) return;
    await tick();
    scrollToY((Math.floor(anchor.index / columns) + anchor.into) * pitch - MARGIN);
  }
  $effect(() => {
    const observer = new ResizeObserver(() => void layOut());
    observer.observe(probe);
    observer.observe(probe.firstElementChild);
    void layOut();
    return () => observer.disconnect();
  });

  let frame = 0;
  function onscroll() {
    if (frame) return;
    frame = requestAnimationFrame(() => { frame = 0; measure(); });
  }
  $effect(() => {
    measure();
    return () => cancelAnimationFrame(frame);
  });

  function scrollToY(y) {
    window.scrollTo({ top: root.getBoundingClientRect().top + window.scrollY - covered() + y, behavior: "instant" });
  }

  /**
   * The section a jump went to stays lit while the grid stays there, though
   * a small one may share its row with the end of the one before, and the
   * last few can't reach the top.
   */
  let jumped = $state(null);
  let reading = $derived(sectionAtOffset(starts, offset + MARGIN, pitch, columns));
  let current = $derived(jumped && Math.abs(offset - jumped.offset) < pitch / 2 ? jumped.index : reading);
  function jump(index) {
    if (!pitch || !blocks[index]) return;
    scrollToY(Math.floor(starts[index] / columns) * pitch - MARGIN);
    measure();
    jumped = { index, offset };
  }

  function keydown(event) {
    if (!listing || event.ctrlKey || event.metaKey || event.altKey || event.key.length !== 1) return;
    if (event.target.closest("input, textarea, select, [contenteditable]")) return;
    const index = sectionForKey(blocks, event.key, descending);
    if (index < 0) return;
    event.preventDefault();
    jump(index);
    // The card that had focus may be scrolled out of the page: the grid keeps it, so the next letter lands too.
    if (!event.target.closest(".jump-rail")) root.focus({ preventScroll: true });
  }

  // Cards present when the grid opens roll in; ones scrolled to later just appear, or fade in as they arrive.
  let intro = $state(true);
  $effect(() => {
    const timer = setTimeout(() => (intro = false), 1000);
    return () => clearTimeout(timer);
  });

  let railed = $derived(!!listing && blocks.length > 1 && height > viewport);
</script>

<svelte:window {onscroll} onresize={measure} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="sectioned" class:railed bind:this={root} tabindex="-1" onkeydown={keydown}>
  <div class="body" style:height="{height}px">
    <div class="poster-grid probe" bind:this={probe} aria-hidden="true"><PosterSkeleton /></div>
    {#if cardHeight}
      <div class="poster-grid rows" class:stagger={intro} class:refreshing style:top="{firstRow * pitch}px" style:grid-auto-rows="{cardHeight}px">
        {#each slots as index (index)}
          {@const at = sectionAt(starts, index)}
          {@const work = blocks[at].items?.[index - starts[at]]}
          <div class="slot" style:--i={index % 24}>
            {#if work}
              <div class="arrived" in:fade={{ duration: motionMs(320), easing: expoOut }}><WorkCard {work} key="grid:{work.id}" /></div>
            {:else}
              <PosterSkeleton />
            {/if}
          </div>
        {/each}
      </div>
    {/if}
  </div>
  {#if railed}
    <JumpRail sections={blocks} {current} onjump={jump} label={railLabel} />
  {/if}
</div>
{#if listing && total > 24}<p class="end">That’s everything — {total} titles.</p>{/if}

<style>
  .sectioned { display: grid; grid-template-columns: minmax(0, 1fr); outline: none; }
  .sectioned.railed { grid-template-columns: minmax(0, 1fr) auto; column-gap: clamp(8px, 1.2vw, 18px); }
  .body { position: relative; min-width: 0; }
  .probe { position: absolute; inset: 0 0 auto; visibility: hidden; pointer-events: none; }
  .rows { position: absolute; left: 0; right: 0; }
  .slot, .arrived { display: grid; min-width: 0; }
  .refreshing { opacity: 0.55; transition: opacity var(--t); }
  .end { text-align: center; color: var(--text-3); font-size: 0.86rem; padding: 40px 0 0; }
</style>
