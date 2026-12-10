<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { tick, untrack } from "svelte";
  import { flip } from "svelte/animate";
  import { expoOut } from "svelte/easing";
  import { fade } from "svelte/transition";
  import DotsSixVertical from "phosphor-svelte/lib/DotsSixVertical";
  import X from "phosphor-svelte/lib/X";
  import { timecode } from "$format";
  import { motionMs } from "$lib/ui.svelte.js";
  import Cover from "./Cover.svelte";

  /**
   * A playlist's entries to put in order and weed out (DESIGN.md Music): a
   * row drags by its handle, or moves with Alt and an arrow key on it, and ✕
   * takes it out. Nothing is written until Save, which hands `onsave` the
   * works in their new order; Cancel leaves the playlist as it was.
   * @type {{ works: any[], saving?: boolean, onsave: (ids: string[]) => void, oncancel: () => void }}
   */
  let { works, saving = false, onsave, oncancel } = $props();

  // A draft of its own: the list it was opened on stays to compare against.
  let order = $state(untrack(() => [...works]));
  let changed = $derived(order.length !== works.length || order.some((work, index) => work.id !== works[index]?.id));
  let list = $state();
  let said = $state("");

  const kindLine = (work) => (work.kind === "TRACK" ? work.musicTrack?.artistCredit ?? "" : work.kind === "ALBUM" ? ["Album", work.musicAlbum?.artistCredit].filter(Boolean).join(" · ") : "Artist");

  function move(from, to) {
    if (from === to || to < 0 || to >= order.length) return;
    const next = [...order];
    const [work] = next.splice(from, 1);
    next.splice(to, 0, work);
    order = next;
    said = `${work.title}, ${to + 1} of ${next.length}`;
  }
  function remove(index) {
    const [work] = order.splice(index, 1);
    order = [...order];
    said = `${work.title} taken out`;
  }

  // ---- dragging by the handle ---------------------------------------------------------
  let dragging = $state(null);
  function grab(event, index) {
    if (event.button > 0) return;
    event.preventDefault();
    const row = event.currentTarget.closest("[data-index]");
    dragging = { index, over: index, startY: event.clientY, dy: 0, height: row.getBoundingClientRect().height };
    event.currentTarget.setPointerCapture(event.pointerId);
  }
  function drag(event) {
    if (!dragging) return;
    dragging.dy = event.clientY - dragging.startY;
    const hit = [...list.querySelectorAll("[data-index]")].find((row) => { const box = row.getBoundingClientRect(); return event.clientY >= box.top && event.clientY < box.bottom; });
    if (hit) dragging.over = Number(hit.dataset.index);
  }
  function drop() {
    if (!dragging) return;
    const { index, over } = dragging;
    dragging = null;
    move(index, over);
  }
  async function nudge(event, index) {
    if (!event.altKey || !["ArrowUp", "ArrowDown"].includes(event.key)) return;
    event.preventDefault();
    const to = event.key === "ArrowUp" ? index - 1 : index + 1;
    const id = order[index].id;
    move(index, to);
    await tick();
    list?.querySelector(`[data-work="${CSS.escape(id)}"] .grip`)?.focus();
  }
</script>

<div class="bar">
  <p class="hint">Drag a row by its handle, or press Alt with an arrow key on it. {order.length} {order.length === 1 ? "entry" : "entries"}.</p>
  <span class="buttons">
    <button class="btn ghost" onclick={oncancel} disabled={saving}>Cancel</button>
    <button class="btn primary" onclick={() => onsave(order.map((work) => work.id))} disabled={!changed || saving}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
  </span>
</div>
<p class="sr-only" aria-live="polite">{said}</p>

<ol class="rows" bind:this={list} aria-label="Playlist order">
  {#each order as work, index (work.id)}
    <li
      class="row"
      class:lifted={dragging?.index === index}
      class:target={dragging && dragging.over === index && dragging.index !== index}
      data-index={index}
      data-work={work.id}
      style:translate={dragging?.index === index ? `0 ${dragging.dy}px` : undefined}
      animate:flip={{ duration: dragging ? 0 : motionMs(260), easing: expoOut }}
      out:fade={{ duration: motionMs(160) }}
    >
      <button class="icon-btn sm grip" aria-label="Move {work.title}; Alt and an arrow key move it" onpointerdown={(event) => grab(event, index)} onpointermove={drag} onpointerup={drop} onpointercancel={() => (dragging = null)} onkeydown={(event) => nudge(event, index)}><DotsSixVertical size={18} /></button>
      <span class="num tabular">{index + 1}</span>
      <span class="thumb" class:round={work.kind === "ARTIST"}><Cover {work} width={40} round={work.kind === "ARTIST"} /></span>
      <span class="what"><strong>{work.title}</strong><small>{kindLine(work)}</small></span>
      <span class="time tabular">{work.kind === "TRACK" && work.runtimeMs ? timecode(work.runtimeMs) : ""}</span>
      <button class="icon-btn sm" aria-label="Take {work.title} out of the playlist" onclick={() => remove(index)}><X size={15} /></button>
    </li>
  {/each}
</ol>

<style>
  .bar { position: sticky; top: calc(var(--topbar-h) + 8px); z-index: 3; display: flex; align-items: center; justify-content: space-between; gap: 10px 16px; flex-wrap: wrap; padding: 10px 12px; margin-bottom: 8px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); }
  .hint { color: var(--text-3); font-size: 0.86rem; }
  .buttons { display: flex; gap: 8px; }
  .rows { display: grid; gap: 2px; }
  .row { position: relative; display: flex; align-items: center; gap: 10px; min-height: 52px; padding: 4px 6px; border-radius: var(--r-s); background: transparent; transition: background var(--t), box-shadow var(--t); }
  .row:hover, .row:focus-within { background: var(--surface-2); }
  .row.lifted { z-index: 2; background: var(--surface-3); box-shadow: var(--shadow-2); }
  .row.target { box-shadow: inset 0 2px 0 var(--accent); }
  .grip { cursor: grab; touch-action: none; color: var(--text-3); }
  .lifted .grip { cursor: grabbing; }
  .num { width: 28px; text-align: center; color: var(--text-3); font-size: 0.86rem; }
  .thumb { flex: none; width: 40px; }
  .thumb :global(.art) { border-radius: var(--r-xs); }
  .thumb.round :global(.art) { border-radius: 50%; }
  .what { display: grid; flex: 1; min-width: 0; }
  .what strong { font-weight: 550; font-size: 0.94rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .what small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .time { color: var(--text-3); font-size: 0.84rem; }
</style>
