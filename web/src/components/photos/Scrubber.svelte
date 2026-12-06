<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  /**
   * The timeline's whole length as a strip: years marked where they start,
   * the month under the pointer named, and a press or drag jumps there. From
   * the keyboard, arrows step a month, Page Up and Down a year, Home and End
   * to either end.
   * `marks`: [{ month, top }] in timeline pixels; `height`: the whole
   * timeline's; `onjump(top)` scrolls to a place in it.
   */
  let { marks, height, current = null, onjump } = $props();
  let strip = $state();
  let stripHeight = $state(1);
  let hover = $state(null);
  let dragging = $state(false);

  const fraction = (top) => (height > 0 ? Math.min(1, Math.max(0, top / height)) : 0);
  const monthName = (month) => new Date(`${month}-15T12:00:00Z`).toLocaleDateString(undefined, { month: "long", year: "numeric", timeZone: "UTC" });

  let years = $derived.by(() => {
    const out = [];
    let lastY = -Infinity;
    for (const mark of marks) {
      const year = mark.month.slice(0, 4);
      if (out.length && out[out.length - 1].year === year) continue;
      // Kept clear of the strip's ends, where half a label would be cut off.
      const y = Math.min(Math.max(fraction(mark.top) * stripHeight, 8), stripHeight - 8);
      // Years crowd on a long timeline: keep the ones there's room to read.
      if (y - lastY < 18) { out.push({ year, y, hidden: true }); continue; }
      out.push({ year, y, hidden: false });
      lastY = y;
    }
    return out;
  });

  function under(event) {
    const rect = strip.getBoundingClientRect();
    const f = Math.min(1, Math.max(0, (event.clientY - rect.top) / rect.height));
    const top = f * height;
    let month = marks[0]?.month ?? null;
    for (const mark of marks) { if (mark.top <= top) month = mark.month; else break; }
    return { y: f * rect.height, top, month };
  }

  function move(event) {
    hover = under(event);
    if (dragging) onjump(hover.top);
  }
  function down(event) {
    keyed = null;
    dragging = true;
    strip.setPointerCapture(event.pointerId);
    hover = under(event);
    onjump(hover.top);
  }
  function up(event) {
    dragging = false;
    if (strip.hasPointerCapture(event.pointerId)) strip.releasePointerCapture(event.pointerId);
    if (event.pointerType !== "mouse") hover = null;
  }
  let cursor = $derived(current == null ? null : fraction(current) * stripHeight);

  // The month at the top of the screen; a jump lands a pixel inside it.
  let shownIndex = $derived.by(() => {
    let index = 0;
    marks.forEach((mark, i) => { if (mark.top <= (current ?? 0) + 1) index = i; });
    return index;
  });
  let focused = $state(false);
  // The month a key last went to: the last few can't reach the top of the
  // screen, and a key pressed again goes on from there all the same.
  let keyed = $state(null);
  let at = $derived(keyed ?? shownIndex);
  function goTo(index) {
    keyed = Math.min(marks.length - 1, Math.max(0, index));
    const mark = marks[keyed];
    if (!mark) return;
    onjump(mark.top);
    hover = { y: fraction(mark.top) * stripHeight, top: mark.top, month: mark.month };
  }
  // Where each year starts in the timeline (newest first), as indices into `marks`.
  let yearStarts = $derived(marks.flatMap((mark, i) => (i === 0 || marks[i - 1].month.slice(0, 4) !== mark.month.slice(0, 4) ? [i] : [])));
  /** The start of the next older year, or the start of this one or the newer one before it. */
  function yearFrom(older) {
    if (older) return yearStarts.find((start) => start > at) ?? marks.length - 1;
    return yearStarts.findLast((start) => start < at) ?? 0;
  }
  function keydown(event) {
    if (!marks.length) return;
    const to = {
      ArrowDown: at + 1, ArrowRight: at + 1,
      ArrowUp: at - 1, ArrowLeft: at - 1,
      PageDown: yearFrom(true), PageUp: yearFrom(false),
      Home: 0, End: marks.length - 1,
    }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    event.stopPropagation();
    goTo(to);
  }
</script>

<div class="scrubber" class:active={hover || dragging} bind:this={strip} bind:clientHeight={stripHeight}
  role="slider" aria-label="Jump through the timeline" aria-orientation="vertical" aria-valuemin="0" aria-valuemax={Math.max(0, marks.length - 1)} aria-valuenow={at} aria-valuetext={marks[at] ? monthName(marks[at].month) : ""} tabindex="0"
  onpointermove={move} onpointerdown={down} onpointerup={up} onpointercancel={up} onpointerleave={() => { if (!dragging && !focused) hover = null; }}
  onkeydown={keydown} onfocus={() => { focused = true; if (!dragging && marks[at]) hover = { y: cursor ?? 0, top: marks[at].top, month: marks[at].month }; }} onblur={() => { focused = false; keyed = null; hover = null; }}>
  {#each years as year (year.year)}
    {#if !year.hidden}<span class="year" style:top="{year.y}px">{year.year}</span>{:else}<span class="dot" style:top="{year.y}px"></span>{/if}
  {/each}
  {#if cursor != null}<span class="cursor" style:top="{cursor}px"></span>{/if}
  {#if hover}<span class="hover" style:top="{hover.y}px"><span class="label">{hover.month ? monthName(hover.month) : ""}</span></span>{/if}
</div>

<style>
  .scrubber:focus { outline: none; }
  .scrubber:focus-visible .cursor { height: 4px; box-shadow: 0 0 0 2px var(--focus); }
  .scrubber { position: fixed; z-index: 30; right: 0; top: calc(var(--topbar-h) + 72px); bottom: 16px; width: 56px; touch-action: none; cursor: ns-resize; user-select: none; }
  .year { position: absolute; right: 10px; translate: 0 -50%; font-size: 0.7rem; font-weight: 650; color: var(--text-3); font-variant-numeric: tabular-nums; transition: color var(--t-fast); }
  .active .year { color: var(--text-2); }
  .dot { position: absolute; right: 22px; width: 4px; height: 4px; border-radius: 50%; background: var(--text-3); translate: 0 -50%; opacity: 0.6; }
  .cursor { position: absolute; right: 0; width: 6px; height: 2px; border-radius: 2px; background: var(--accent); translate: 0 -50%; transition: top 80ms linear; }
  .hover { position: absolute; right: 0; left: -2px; height: 2px; background: var(--accent); translate: 0 -50%; pointer-events: none; }
  .label { position: absolute; right: calc(100% + 8px); top: 50%; translate: 0 -50%; padding: 6px 10px; border-radius: 99px; background: var(--bg-raised); border: 1px solid var(--line-strong); box-shadow: var(--shadow-2); font-size: 0.8rem; font-weight: 600; white-space: nowrap; color: var(--text); }
  /* Below 1100px PhotosNav is two rows (search, then the strip), so the years start below both. */
  @media (max-width: 1100px) { .scrubber { top: calc(var(--topbar-h) + 124px); } }
  @media (max-width: 759px) { .scrubber { width: 36px; bottom: 80px; } .year { font-size: 0.62rem; right: 4px; } .dot { right: 14px; } }
</style>
