<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import CaretDown from "phosphor-svelte/lib/CaretDown";
  import CaretUp from "phosphor-svelte/lib/CaretUp";
  import DotsSixVertical from "phosphor-svelte/lib/DotsSixVertical";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import { flip } from "svelte/animate";
  import { expoOut } from "svelte/easing";
  import { destinations, moveDestination, navigationArranged, PHONE_SLOTS, placeDestination, resetNavigation, setDestinationHidden } from "$lib/navigation.svelte.js";
  import { motionMs } from "$lib/ui.svelte.js";

  /**
   * The viewer's destinations as rows to reorder and hide, in Account → Sidebar
   * and the sidebar's own menu. Every change shows at once and is saved.
   */

  let rows = $derived(destinations());
  let list = $state(null);
  let announce = $state("");

  // ---- dragging by the handle -------------------------------------------------------
  // Rows are measured as the drag starts; the dragged one follows the pointer
  // and the rows it passes step aside, so nothing reflows until it's let go.
  let drag = $state(null);
  function grab(event, index) {
    if (event.button !== 0 || index === 0) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    const rects = [...list.querySelectorAll("[data-row]")].map((node) => node.getBoundingClientRect());
    drag = { id: rows[index].id, from: index, to: index, start: event.clientY, dy: 0, rects };
  }
  function follow(event) {
    if (!drag) return;
    const { rects, from } = drag;
    // Held between Home and the last row.
    const dy = Math.max(rects[1].top - rects[from].top, Math.min(rects.at(-1).bottom - rects[from].bottom, event.clientY - drag.start));
    const middle = rects[from].top + rects[from].height / 2 + dy;
    let to = from;
    // Held at either end, the row's middle sits exactly on the end row's, so
    // reaching it takes as far as, not past.
    while (to > 1 && middle <= rects[to - 1].top + rects[to - 1].height / 2) to--;
    while (to < rects.length - 1 && middle >= rects[to + 1].top + rects[to + 1].height / 2) to++;
    drag = { ...drag, dy, to };
  }
  function drop() {
    if (!drag) return;
    const { id, from, to } = drag;
    if (to !== from) {
      placeDestination(id, rows[to].id, to < from ? -1 : 1);
      announce = `${rows[from].label} moved to position ${to + 1} of ${rows.length}`;
    }
    drag = null;
  }
  function offset(index) {
    if (!drag) return 0;
    if (index === drag.from) return drag.dy;
    const height = drag.rects[drag.from].height + 4;
    if (drag.to < drag.from && index >= drag.to && index < drag.from) return height;
    if (drag.to > drag.from && index <= drag.to && index > drag.from) return -height;
    return 0;
  }

  function move(row, index, by) {
    moveDestination(row.id, by);
    announce = `${row.label} moved to position ${index + 1 + by} of ${rows.length}`;
  }
  let firstShown = $derived(rows.filter((row) => !row.hidden).slice(1, 1 + PHONE_SLOTS).map((row) => row.label));
</script>

<div class="editor">
  <div class="head">
    <p class="intro">Drag to reorder, or use the arrows. Switch one off to hide it from the sidebar and the phone bar; it stays under Browse.</p>
    <button class="btn ghost sm" disabled={!navigationArranged()} onclick={() => { resetNavigation(); announce = "Sidebar reset to default"; }}><ArrowCounterClockwise size={16} />Reset to default</button>
  </div>
  <ol class="rows" bind:this={list} class:dragging={!!drag} onpointermove={follow} onpointerup={drop} onpointercancel={drop}>
    {#each rows as row, index (row.id)}
      <li class="row" class:hidden={row.hidden} class:lifted={drag?.id === row.id} data-row={row.id} style:translate={drag ? `0 ${offset(index)}px` : null} animate:flip={{ duration: drag ? 0 : motionMs(280), easing: expoOut }}>
        {#if index === 0}
          <span class="grip locked" aria-hidden="true"><LockSimple size={16} /></span>
        {:else}
          <span class="grip" aria-hidden="true" onpointerdown={(event) => grab(event, index)}><DotsSixVertical size={18} weight="bold" /></span>
        {/if}
        <span class="glyph"><row.icon size={19} /></span>
        <span class="label">{row.label}{#if row.hidden}<small>Hidden</small>{/if}</span>
        {#if index === 0}
          <span class="fixed">Always first</span>
        {:else}
          <span class="moves">
            <button class="icon-btn sm" aria-label="Move {row.label} up" disabled={index === 1} onclick={() => move(row, index, -1)}><CaretUp size={16} /></button>
            <button class="icon-btn sm" aria-label="Move {row.label} down" disabled={index === rows.length - 1} onclick={() => move(row, index, 1)}><CaretDown size={16} /></button>
          </span>
          <input class="switch" type="checkbox" role="switch" aria-label="Show {row.label}" checked={!row.hidden} onchange={(event) => setDestinationHidden(row.id, !event.currentTarget.checked)} />
        {/if}
      </li>
    {/each}
  </ol>
  <p class="note">On a phone, the bar holds Home{#if firstShown.length}, {firstShown.join(" and ")}{/if}; everything else is under Browse.</p>
  <p class="sr-only" role="status" aria-live="polite">{announce}</p>
</div>

<style>
  .editor { display: grid; gap: 14px; max-width: 620px; }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 16px; flex-wrap: wrap; }
  .intro, .note { color: var(--text-3); font-size: 0.86rem; margin: 0; }
  .rows { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; touch-action: none; }
  .row { display: grid; grid-template-columns: auto auto minmax(0, 1fr) auto auto; align-items: center; gap: 12px; min-height: 48px; padding: 4px 10px 4px 6px; border-radius: 12px; background: var(--surface); transition: background var(--t) var(--ease-out), opacity var(--t) var(--ease-out), box-shadow var(--t) var(--ease-out), scale var(--t) var(--ease-spring); }
  .dragging .row:not(.lifted) { transition: translate var(--t) var(--ease-out), background var(--t); }
  .row.lifted { position: relative; z-index: 1; scale: 1.02; background: var(--surface-3); box-shadow: var(--shadow-2); }
  .row.hidden .glyph, .row.hidden .label { opacity: 0.45; }
  .grip { display: grid; place-items: center; width: 28px; height: 36px; border-radius: 8px; color: var(--text-3); cursor: grab; transition: color var(--t), background var(--t); }
  .grip:hover { color: var(--text); background: var(--surface-2); }
  .lifted .grip { cursor: grabbing; color: var(--accent); }
  .grip.locked { cursor: default; opacity: 0.6; }
  .grip.locked:hover { background: none; color: var(--text-3); }
  .glyph { display: grid; color: var(--text-2); }
  .label { display: flex; align-items: baseline; gap: 10px; min-width: 0; font-weight: 560; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .label small { color: var(--text-3); font-size: 0.78rem; font-weight: 500; }
  .moves { display: flex; gap: 2px; }
  .moves button:disabled { opacity: 0.3; pointer-events: none; }
  .fixed { grid-column: span 2; color: var(--text-3); font-size: 0.8rem; padding-right: 4px; }
  @media (hover: hover) { .moves { opacity: 0; transition: opacity var(--t-fast); } .row:hover .moves, .row:focus-within .moves { opacity: 1; } }
</style>
