<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import Circle from "phosphor-svelte/lib/Circle";
  import FileZip from "phosphor-svelte/lib/FileZip";
  import { estimateHeight, justify } from "$lib/photos/layout.js";
  import Scrubber from "./Scrubber.svelte";
  import Tile from "./Tile.svelte";

  /**
   * Every month of `timeline` (a `Timeline`) laid out at its full height,
   * with only what's near the screen drawn: a month's photos are read when
   * it comes within a screen or two, and only rows on or near the screen
   * are in the page. Within a month photos are grouped by day.
   *
   * `onopen(asset)` opens one. With `selection` (a `Selection`), photos can
   * be picked: a tile's check, shift-click for a range, a day's check for
   * the day, a long press on touch; once any are picked a tap picks too, as
   * it does throughout with `picking`.
   * `ownerName(id)` names whoever shared a photo that isn't the viewer's.
   * `ondownload(what)`, when given, saves a month (`{ month, workIds }`, its
   * photos as loaded) or a day (`{ workIds }`) as a zip.
   */
  let { timeline, onopen, selection = null, picking = false, ownerName = null, ondownload = null } = $props();

  const HEADER = 52;
  const SPACING = 28;
  const DAY_HEADER = 34;
  const DAY_GAP = 14;
  const GAP = 4;

  let root = $state();
  let width = $state(0);
  /**
   * How far the page has scrolled into the timeline, measured from under the
   * fixed top bar, which covers what's above it; and the window's height.
   */
  let offset = $state(0);
  let viewport = $state(800);

  let target = $derived(width >= 1100 ? 220 : width >= 640 ? 170 : 112);

  /** The day a photo was taken where it was taken, or here when that isn't known. */
  function dayOf(asset) {
    const at = new Date(asset.takenAt).getTime();
    const offsetMinutes = asset.takenOffsetMinutes ?? -new Date(at).getTimezoneOffset();
    return new Date(at + offsetMinutes * 60_000).toISOString().slice(0, 10);
  }

  /** A month's photos as days, each with its rows, stacked. */
  function layOut(assets) {
    const byDay = new Map();
    for (const asset of assets) {
      const key = dayOf(asset);
      let group = byDay.get(key);
      if (!group) {
        group = { key, assets: [] };
        byDay.set(key, group);
      }
      group.assets.push(asset);
    }
    const days = [...byDay.values()].sort((a, b) => (a.key < b.key ? 1 : a.key > b.key ? -1 : 0));
    let y = 0;
    for (const day of days) {
      day.y = y;
      day.layout = justify(day.assets, (asset) => asset.aspectRatio, width, target, GAP);
      day.ids = day.assets.map((asset) => asset.workId);
      y += DAY_HEADER + day.layout.height + DAY_GAP;
    }
    return { days, height: Math.max(0, y - DAY_GAP) };
  }

  let layouts = $derived(width ? timeline.months.map((month) => (month.assets ? layOut(month.assets) : null)) : []);
  let blocks = $derived.by(() => {
    let top = 0;
    return timeline.months.map((month, index) => {
      // About one day heading for every six photos, until the days are known.
      const body = layouts[index]?.height ?? estimateHeight(month.count, width || 1, target, GAP) + Math.max(1, Math.round(month.count / 6)) * (DAY_HEADER + DAY_GAP);
      const block = { month, layout: layouts[index], top, body };
      top += HEADER + body + SPACING;
      return block;
    });
  });
  let total = $derived(blocks.length ? blocks[blocks.length - 1].top + HEADER + blocks[blocks.length - 1].body : 0);
  // A scrubber helps only with more than a couple of screens to cross.
  let scrubbed = $derived(blocks.length > 1 && total > viewport * 2);
  /** Every loaded photo's id in timeline order, for shift-click ranges. */
  let order = $derived(timeline.months.flatMap((month) => (month.assets ?? []).map((asset) => asset.workId)));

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
  const covered = () => parseFloat(getComputedStyle(root).getPropertyValue("--topbar-h")) || 0;
  function measure() {
    if (!root) return;
    offset = covered() - root.getBoundingClientRect().top;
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
    window.scrollTo({ top: root.getBoundingClientRect().top + window.scrollY + top - covered() });
  }

  function pick(asset, range) {
    selection?.toggle(asset.workId, order, range);
  }
  function activate(asset, event) {
    if (selection?.active || (selection && event?.shiftKey)) pick(asset, event?.shiftKey);
    else onopen(asset);
  }

  const now = new Date();
  function monthTitle(key) {
    const date = new Date(`${key}-15T12:00:00Z`);
    const sameYear = date.getUTCFullYear() === now.getFullYear();
    return date.toLocaleDateString(undefined, sameYear ? { month: "long", timeZone: "UTC" } : { month: "long", year: "numeric", timeZone: "UTC" });
  }
  function dayTitle(key) {
    const date = new Date(`${key}T12:00:00Z`);
    return date.toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric", timeZone: "UTC" });
  }
  const dayLabel = (asset) => new Date(asset.takenAt).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
</script>

<svelte:window {onscroll} onresize={measure} />

<div class="timeline" class:scrubbed class:selecting={selection?.active || picking} bind:this={root} bind:clientWidth={width} style:height="{total}px">
  {#each drawn as block (block.month.month)}
    <section class="month" style:top="{block.top}px" aria-label={monthTitle(block.month.month)}>
      <header style:height="{HEADER}px">
        <h2>{monthTitle(block.month.month)}</h2>
        <span>{block.month.count} {block.month.count === 1 ? "item" : "items"}</span>
        {#if ondownload}
          <button class="icon-btn download" type="button" aria-label={`Download ${monthTitle(block.month.month)} as a zip`} onclick={() => ondownload({ month: block.month.month, workIds: (block.month.assets ?? []).map((asset) => asset.workId) })}><FileZip size={18} /></button>
        {/if}
      </header>
      <div class="body" style:height="{block.body}px">
        {#if block.layout}
          {#each block.layout.days as day (day.key)}
            {@const dayTop = block.top + HEADER + day.y}
            {#if dayTop + DAY_HEADER + day.layout.height >= drawFrom && dayTop <= drawTo}
              {@const all = selection ? day.ids.every((id) => selection.has(id)) : false}
              <div class="day" style:top="{day.y}px" style:height="{DAY_HEADER}px">
                {#if selection}
                  <button class="day-check" class:on={all} type="button" aria-pressed={all} aria-label={`${all ? "Unselect" : "Select"} ${dayTitle(day.key)}`} onclick={() => selection.toggleAll(day.ids)}>
                    {#if all}<CheckCircle size={20} weight="fill" />{:else}<Circle size={20} />{/if}
                  </button>
                {/if}
                <h3>{dayTitle(day.key)}</h3>
                {#if ondownload}
                  <button class="icon-btn download day-zip" type="button" aria-label={`Download ${dayTitle(day.key)} as a zip`} onclick={() => ondownload({ workIds: day.ids })}><FileZip size={16} /></button>
                {/if}
              </div>
              {#each day.layout.rows as row, index (index)}
                {@const y = dayTop + DAY_HEADER + row.y}
                {#if y + row.height >= drawFrom && y <= drawTo}
                  {#each row.tiles as tile (tile.item.workId)}
                    <div class="cell" style:top="{day.y + DAY_HEADER + row.y}px" style:left="{tile.x}px" style:width="{tile.width}px" style:height="{row.height}px">
                      <Tile
                        asset={tile.item}
                        label={`${tile.item.media === "VIDEO" ? "Video" : "Photo"}, ${dayLabel(tile.item)}`}
                        onopen={activate}
                        selectable={!!selection}
                        selecting={picking || (selection?.active ?? false)}
                        selected={selection?.has(tile.item.workId) ?? false}
                        onpick={pick}
                        owner={ownerName?.(tile.item.ownerId) ?? null}
                      />
                    </div>
                  {/each}
                {/if}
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

{#if scrubbed}
  <Scrubber marks={blocks.map((block) => ({ month: block.month.month, top: block.top }))} height={total} current={offset > 0 ? offset : 0} onjump={jump} />
{/if}

<style>
  .timeline { position: relative; }
  .timeline.scrubbed { margin-right: 44px; }
  .month { position: absolute; left: 0; right: 0; }
  header { display: flex; align-items: baseline; gap: 12px; padding-top: 10px; }
  h2 { font-size: 1.15rem; font-weight: 650; }
  header span { color: var(--text-3); font-size: 0.82rem; }
  .download { width: 32px; height: 32px; margin-left: auto; color: var(--text-3); opacity: 0; transition: opacity var(--t); }
  .day-zip { width: 28px; height: 28px; margin-left: 0; }
  header:hover .download, .day:hover .download, .download:focus-visible { opacity: 1; }
  .body { position: relative; }
  .day { position: absolute; left: 0; right: 0; display: flex; align-items: center; gap: 6px; }
  h3 { font-size: 0.86rem; font-weight: 600; color: var(--text-2); }
  .day-check { display: grid; place-items: center; width: 26px; height: 26px; margin-left: -4px; border-radius: 50%; color: var(--text-3); opacity: 0; transition: opacity var(--t) var(--ease-out), color var(--t-fast); }
  .day:hover .day-check, .day-check:focus-visible, .selecting .day-check, .day-check.on { opacity: 1; }
  .day-check:hover { color: var(--text); }
  .day-check.on { color: var(--accent); }
  .cell { position: absolute; }
  .placeholder { position: absolute; inset: 0; border-radius: 4px; background: repeating-linear-gradient(90deg, var(--surface) 0 23%, transparent 23% 24%), var(--surface); opacity: 0.8; }
  .error { color: var(--text-3); font-size: 0.9rem; padding: 12px 0; }
  .link { color: var(--accent); font-weight: 600; text-decoration: underline; text-underline-offset: 2px; }
  @media (hover: none) { header .download { opacity: 1; } }
  @media (max-width: 759px) { .timeline.scrubbed { margin-right: 28px; } h2 { font-size: 1.02rem; } }
</style>
