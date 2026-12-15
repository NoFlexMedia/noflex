<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { foldLabels } from "$lib/jumpRail.js";

  /**
   * A long list's sections as a slim column down its right edge (DESIGN.md,
   * Browsing a long list), sticky while the list scrolls. The section at the
   * top of the list is lit; a click jumps to one, and pressing and dragging
   * scrubs, a bubble beside the pointer naming the section under it. Labels
   * that don't fit fold into dots. From the keyboard, arrows step a section,
   * Page Up and Down five, Home and End to either end.
   * `sections`: [{ key, label }] in the list's order; `current`: the index
   * lit; `onjump(index)` brings a section's first title to the top; `label`
   * names the rail.
   */
  let { sections, current = 0, onjump, label } = $props();

  // A label's share of the rail when there's room, and the least it reads in.
  const SLOT = 22;
  const ROOM = 16;
  const PAGE = 5;

  let room = $state(0);
  let strip = $state();
  let slot = $derived(sections.length ? Math.min(SLOT, room / sections.length) : SLOT);
  let marks = $derived(foldLabels(sections.length, slot, ROOM));
  let longest = $derived(sections.reduce((widest, section) => (section.label.length > widest.length ? section.label : widest), ""));

  /** The section the bubble names, while pointing, scrubbing or stepping from the keyboard. */
  let shown = $state(null);
  let scrubbing = $state(false);
  let touch = $state(false);
  let focused = $state(false);

  const clamp = (index) => Math.min(sections.length - 1, Math.max(0, index));
  const indexAt = (event) => clamp(Math.floor((event.clientY - strip.getBoundingClientRect().top) / slot));

  function go(index) {
    if (index === shown && scrubbing) return;
    // A tick under the thumb for each section crossed.
    if (touch && scrubbing && shown !== null) navigator.vibrate?.(4);
    shown = index;
    onjump(index);
  }
  function down(event) {
    if (event.button !== 0) return;
    event.preventDefault();
    touch = event.pointerType !== "mouse";
    strip.setPointerCapture(event.pointerId);
    scrubbing = true;
    shown = null;
    go(indexAt(event));
  }
  function move(event) {
    if (scrubbing) go(indexAt(event));
    else if (event.pointerType === "mouse") shown = indexAt(event);
  }
  function up(event) {
    scrubbing = false;
    if (strip.hasPointerCapture(event.pointerId)) strip.releasePointerCapture(event.pointerId);
    if (event.pointerType !== "mouse") shown = null;
  }
  function keydown(event) {
    const at = shown ?? current;
    const to = { ArrowDown: at + 1, ArrowUp: at - 1, PageDown: at + PAGE, PageUp: at - PAGE, Home: 0, End: sections.length - 1 }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    go(clamp(to));
  }

  let bubble = $derived(shown === null ? null : sections[shown]);
</script>

<div class="jump-rail" bind:clientHeight={room}>
  <span class="sizer" aria-hidden="true">{longest}</span>
  <div class="strip" class:active={scrubbing || shown !== null} class:scrubbing bind:this={strip} style:height="{slot * sections.length}px"
    role="slider" aria-label={label} aria-orientation="vertical" aria-valuemin="0" aria-valuemax={sections.length - 1} aria-valuenow={current} aria-valuetext={sections[current]?.label ?? ""} tabindex="0"
    onpointerdown={down} onpointermove={move} onpointerup={up} onpointercancel={up} onpointerleave={() => { if (!scrubbing && !focused) shown = null; }}
    onkeydown={keydown} onfocus={() => (focused = true)} onblur={() => { focused = false; if (!scrubbing) shown = null; }}>
    {#each marks as mark (mark.index)}
      {#if mark.dot}
        <span class="dot" style:top="{(mark.index + 0.5) * slot}px" aria-hidden="true"></span>
      {:else}
        <span class="mark" class:pointed={mark.index === shown} class:under={mark.index === current} style:top="{(mark.index + 0.5) * slot}px" aria-hidden="true">{sections[mark.index].label}</span>
      {/if}
    {/each}
    {#if sections[current]}
      <span class="lit" style:top="{(current + 0.5) * slot}px" aria-hidden="true">{sections[current].label}</span>
    {/if}
    {#if bubble}
      <span class="bubble" class:touch style:top="{(shown + 0.5) * slot}px" aria-hidden="true">{bubble.label}</span>
    {/if}
  </div>
</div>

<style>
  /* Sticky beside the grid, as tall as the window under the top bar; the labels sit at its top. */
  .jump-rail { position: sticky; top: calc(var(--topbar-h) + 12px); align-self: start; height: calc(100dvh - var(--topbar-h) - 24px); min-width: 24px; z-index: 2; }
  .strip { position: relative; width: 100%; border-radius: 999px; touch-action: none; user-select: none; cursor: pointer; transition: background var(--t-fast) var(--ease-out); }
  .strip.active { background: var(--surface); }
  .strip.scrubbing { cursor: ns-resize; }
  .strip:focus { outline: none; }
  .strip:focus-visible { box-shadow: 0 0 0 2px var(--focus); }
  .mark, .lit { position: absolute; left: 50%; translate: -50% -50%; padding: 1px 5px; font-size: 0.68rem; font-weight: 650; line-height: 1.35; white-space: nowrap; font-variant-numeric: tabular-nums; }
  .mark { color: var(--text-3); transition: color var(--t-fast); }
  .active .mark { color: var(--text-2); }
  .mark.pointed { color: var(--text); }
  .mark.under { visibility: hidden; }
  /* Gives the rail its widest label's width; the labels themselves are placed. */
  .sizer { display: block; height: 0; overflow: hidden; visibility: hidden; padding: 0 5px; font-size: 0.68rem; font-weight: 650; white-space: nowrap; font-variant-numeric: tabular-nums; }
  .dot { position: absolute; left: 50%; width: 4px; height: 4px; border-radius: 50%; background: var(--text-3); translate: -50% -50%; opacity: 0.7; }
  .lit { border-radius: 999px; background: var(--accent-soft); color: var(--accent); pointer-events: none; transition: top var(--t) var(--ease-out); }
  .bubble { position: absolute; right: calc(100% + 10px); translate: 0 -50%; padding: 6px 12px; border-radius: 999px; background: var(--bg-raised); border: 1px solid var(--line-strong); box-shadow: var(--shadow-2); font-size: 0.86rem; font-weight: 650; white-space: nowrap; color: var(--text); pointer-events: none; animation: fade-up var(--t-fast) var(--ease-out); }
  /* Under a thumb the bubble sits clear of it, large enough to read past it. */
  .bubble.touch { right: calc(100% + 40px); min-width: 56px; height: 56px; display: grid; place-items: center; padding: 0 14px; font-size: 1.5rem; }
  @media (max-width: 759px) {
    .jump-rail { height: calc(100dvh - var(--topbar-h) - 96px); }
  }
  /* A thumb's width to land on: the rail reaches into the page's edge, where nothing is drawn. */
  @media (pointer: coarse) {
    .strip::after { content: ""; position: absolute; inset: 0 calc(-1 * var(--gutter)) 0 -8px; }
  }
</style>
