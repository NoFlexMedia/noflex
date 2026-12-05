<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import FileZip from "phosphor-svelte/lib/FileZip";
  import { untrack } from "svelte";
  import { estimateHeight, justify } from "$lib/photos/layout.js";
  import Scrubber from "./Scrubber.svelte";
  import Tile from "./Tile.svelte";

  /**
   * Every month of `timeline` (a `Timeline`) laid out at its full height,
   * with only what's near the screen drawn: a month's photos are read when
   * it comes within a screen or two, and only rows on or near the screen
   * are in the page. `onopen(asset)` opens one; `ondownload(month)`, when
   * given, saves a month as a zip.
   */
  let { timeline, onopen, ondownload = null } = $props();

  const HEADER = 52;
  const SPACING = 28;
  const GAP = 4;

  let root = $state();
  let width = $state(0);
  /** How far the page has scrolled into the timeline, and the window's height. */
  let offset = $state(0);
  let viewport = $state(800);

  let target = $derived(width >= 1100 ? 220 : width >= 640 ? 170 : 112);
  let layouts = $derived(width ? timeline.months.map((month) => (month.assets ? justify(month.assets, (asset) => asset.aspectRatio, width, target, GAP) : null)) : []);
  let blocks = $derived.by(() => {
    let top = 0;
    return timeline.months.map((month, index) => {
      const body = layouts[index]?.height ?? estimateHeight(month.count, width || 1, target, GAP);
      const block = { month, layout: layouts[index], top, body };
      top += HEADER + body + SPACING;
      return block;
    });
  });
  let total = $derived(blocks.length ? blocks[blocks.length - 1].top + HEADER + blocks[blocks.length - 1].body : 0);

  // Drawn: a screen above and two below. Read: a little further still.
  let drawFrom = $derived(offset - viewport);
  let drawTo = $derived(offset + viewport * 2);
  let drawn = $derived(blocks.filter((block) => block.top + HEADER + block.body >= drawFrom && block.top <= drawTo));
  $effect(() => {
    const from = offset - viewport * 1.5;
    const to = offset + viewport * 3;
    const wanted = blocks.filter((block) => !block.month.assets && block.top + HEADER + block.body >= from && block.top <= to);
    untrack(() => { for (const block of wanted) void timeline.load(block.month.month); });
  });

  // Months above the screen growing or shrinking as they're read mustn't
  // move what's on it: the month at the top of the screen stays put.
  let anchor = null;
  function measure() {
    if (!root) return;
    offset = -root.getBoundingClientRect().top;
    viewport = window.innerHeight;
    const at = blocks.findLast((block) => block.top <= Math.max(0, offset));
    anchor = at ? { month: at.month.month, top: at.top } : null;
  }
  $effect(() => {
    const current = blocks;
    untrack(() => {
      if (!anchor || offset <= 0) return;
      const moved = current.find((block) => block.month.month === anchor.month);
      if (moved && moved.top !== anchor.top) {
        window.scrollBy(0, moved.top - anchor.top);
        anchor.top = moved.top;
      }
    });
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

  function jump(top) {
    window.scrollTo({ top: root.getBoundingClientRect().top + window.scrollY + top });
  }

  const now = new Date();
  function monthTitle(key) {
    const date = new Date(`${key}-15T12:00:00Z`);
    const sameYear = date.getUTCFullYear() === now.getFullYear();
    return date.toLocaleDateString(undefined, sameYear ? { month: "long", timeZone: "UTC" } : { month: "long", year: "numeric", timeZone: "UTC" });
  }
  const dayLabel = (asset) => new Date(asset.takenAt).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
</script>

<svelte:window {onscroll} onresize={measure} />

<div class="timeline" bind:this={root} bind:clientWidth={width} style:height="{total}px">
  {#each drawn as block (block.month.month)}
    <section class="month" style:top="{block.top}px" aria-label={monthTitle(block.month.month)}>
      <header style:height="{HEADER}px">
        <h2>{monthTitle(block.month.month)}</h2>
        <span>{block.month.count} {block.month.count === 1 ? "item" : "items"}</span>
        {#if ondownload}
          <button class="icon-btn download" type="button" aria-label={`Download ${monthTitle(block.month.month)} as a zip`} onclick={() => ondownload(block.month.month)}><FileZip size={18} /></button>
        {/if}
      </header>
      <div class="body" style:height="{block.body}px">
        {#if block.layout}
          {#each block.layout.rows as row, index (index)}
            {@const y = block.top + HEADER + row.y}
            {#if y + row.height >= drawFrom && y <= drawTo}
              {#each row.tiles as tile (tile.item.workId)}
                <div class="cell" style:top="{row.y}px" style:left="{tile.x}px" style:width="{tile.width}px" style:height="{row.height}px">
                  <Tile asset={tile.item} label={`${tile.item.media === "VIDEO" ? "Video" : "Photo"}, ${dayLabel(tile.item)}`} {onopen} />
                </div>
              {/each}
            {/if}
          {/each}
        {:else if block.month.error}
          <p class="error">Couldn’t load this month. <button class="link" type="button" onclick={() => timeline.load(block.month.month, true)}>Try again</button></p>
        {:else}
          <div class="placeholder" aria-busy="true"></div>
        {/if}
      </div>
    </section>
  {/each}
</div>

{#if blocks.length > 1}
  <Scrubber marks={blocks.map((block) => ({ month: block.month.month, top: block.top }))} height={total} current={offset > 0 ? offset : 0} onjump={jump} />
{/if}

<style>
  .timeline { position: relative; margin-right: 44px; }
  .month { position: absolute; left: 0; right: 0; }
  header { display: flex; align-items: baseline; gap: 12px; padding-top: 10px; }
  h2 { font-size: 1.15rem; font-weight: 650; }
  header span { color: var(--text-3); font-size: 0.82rem; }
  header .download { width: 32px; height: 32px; margin-left: auto; color: var(--text-3); opacity: 0; transition: opacity var(--t); }
  .month:hover .download, .download:focus-visible { opacity: 1; }
  @media (hover: none) { header .download { opacity: 1; } }
  .body { position: relative; }
  .cell { position: absolute; }
  .placeholder { position: absolute; inset: 0; border-radius: 4px; background: repeating-linear-gradient(90deg, var(--surface) 0 23%, transparent 23% 24%), var(--surface); opacity: 0.8; }
  .error { color: var(--text-3); font-size: 0.9rem; padding: 12px 0; }
  .link { color: var(--accent); font-weight: 600; text-decoration: underline; text-underline-offset: 2px; }
  @media (max-width: 759px) { .timeline { margin-right: 28px; } h2 { font-size: 1.02rem; } }
</style>
