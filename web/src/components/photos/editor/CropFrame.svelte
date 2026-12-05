<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  /**
   * The crop box over the whole straightened frame, which fills this
   * element. `crop` is in shares of the frame; `shape` locks width over
   * height in those shares (null is free); `valid(crop)` says whether a
   * crop shows only the picture. Dragging calls `onchange(crop)` as it
   * goes and `oncommit()` when it's let go.
   */
  let { crop, shape = null, valid, onchange, oncommit } = $props();

  const MIN = 0.04;
  const HANDLES = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];
  let root = $state();
  let drag = null;
  let dragging = $state(false);

  /** `start` with handle `handle` moved by `dx`, `dy` shares of the frame. */
  function reshape(start, handle, dx, dy) {
    if (handle === "move") return { ...start, x: start.x + dx, y: start.y + dy };
    let left = start.x, top = start.y, right = start.x + start.width, bottom = start.y + start.height;
    if (handle.includes("w")) left = Math.min(left + dx, right - MIN);
    if (handle.includes("e")) right = Math.max(right + dx, left + MIN);
    if (handle.includes("n")) top = Math.min(top + dy, bottom - MIN);
    if (handle.includes("s")) bottom = Math.max(bottom + dy, top + MIN);
    if (shape) {
      const cx = (start.x * 2 + start.width) / 2, cy = (start.y * 2 + start.height) / 2;
      if (handle === "n" || handle === "s") {
        const width = (bottom - top) * shape;
        left = cx - width / 2; right = cx + width / 2;
      } else {
        const height = (right - left) / shape;
        if (handle === "e" || handle === "w") { top = cy - height / 2; bottom = cy + height / 2; }
        else if (handle.includes("n")) top = bottom - height;
        else bottom = top + height;
      }
    }
    return { x: left, y: top, width: right - left, height: bottom - top };
  }

  const fits = (c) => c.x >= -1e-6 && c.y >= -1e-6 && c.x + c.width <= 1 + 1e-6 && c.y + c.height <= 1 + 1e-6 && valid(c);

  function down(event, handle) {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    root.setPointerCapture(event.pointerId);
    drag = { handle, id: event.pointerId, x: event.clientX, y: event.clientY, start: crop, box: root.getBoundingClientRect() };
    dragging = true;
  }

  function move(event) {
    if (!drag || event.pointerId !== drag.id) return;
    const dx = (event.clientX - drag.x) / drag.box.width;
    const dy = (event.clientY - drag.y) / drag.box.height;
    const at = (k) => reshape(drag.start, drag.handle, dx * k, dy * k);
    let next = at(1);
    if (!fits(next)) {
      // As far toward the pointer as stays on the picture.
      let lo = 0, hi = 1;
      for (let i = 0; i < 18; i++) {
        const mid = (lo + hi) / 2;
        if (fits(at(mid))) lo = mid; else hi = mid;
      }
      next = at(lo);
    }
    onchange(next);
  }

  function up(event) {
    if (!drag || event.pointerId !== drag.id) return;
    drag = null;
    dragging = false;
    oncommit();
  }

  const pct = (value) => `${value * 100}%`;
</script>

<div class="frame" bind:this={root} role="presentation" onpointermove={move} onpointerup={up} onpointercancel={up}>
  <div class="mask" aria-hidden="true">
    <span class="shade" style:left={pct(crop.x)} style:top={pct(crop.y)} style:width={pct(crop.width)} style:height={pct(crop.height)}></span>
  </div>
  <div class="box" class:dragging style:left={pct(crop.x)} style:top={pct(crop.y)} style:width={pct(crop.width)} style:height={pct(crop.height)} role="presentation" onpointerdown={(event) => down(event, "move")}>
    <span class="grid" aria-hidden="true"></span>
    {#each HANDLES as handle (handle)}
      <span class="handle {handle}" role="presentation" onpointerdown={(event) => down(event, handle)}></span>
    {/each}
  </div>
</div>

<style>
  .frame { position: absolute; inset: 0; touch-action: none; user-select: none; }
  .mask { position: absolute; inset: 0; overflow: hidden; pointer-events: none; }
  .shade { position: absolute; box-shadow: 0 0 0 9999px rgb(0 0 0 / 0.55); }
  .box { position: absolute; cursor: move; outline: 1px solid rgb(255 255 255 / 0.9); }
  .grid { position: absolute; inset: 0; pointer-events: none; opacity: 0; transition: opacity var(--t) var(--ease-out);
    background:
      linear-gradient(90deg, transparent calc(33.333% - 0.5px), rgb(255 255 255 / 0.45) calc(33.333% - 0.5px), rgb(255 255 255 / 0.45) calc(33.333% + 0.5px), transparent calc(33.333% + 0.5px), transparent calc(66.666% - 0.5px), rgb(255 255 255 / 0.45) calc(66.666% - 0.5px), rgb(255 255 255 / 0.45) calc(66.666% + 0.5px), transparent calc(66.666% + 0.5px)),
      linear-gradient(0deg, transparent calc(33.333% - 0.5px), rgb(255 255 255 / 0.45) calc(33.333% - 0.5px), rgb(255 255 255 / 0.45) calc(33.333% + 0.5px), transparent calc(33.333% + 0.5px), transparent calc(66.666% - 0.5px), rgb(255 255 255 / 0.45) calc(66.666% - 0.5px), rgb(255 255 255 / 0.45) calc(66.666% + 0.5px), transparent calc(66.666% + 0.5px)); }
  .box.dragging .grid, .box:hover .grid { opacity: 1; }
  .handle { position: absolute; width: 28px; height: 28px; translate: -50% -50%; }
  .handle::after { content: ""; position: absolute; inset: 9px; border-radius: 50%; background: #fff; box-shadow: 0 1px 4px rgb(0 0 0 / 0.5); transition: transform var(--t-fast) var(--ease-out); }
  .handle:hover::after, .dragging .handle::after { transform: scale(1.2); }
  .nw { left: 0; top: 0; cursor: nwse-resize; }
  .n { left: 50%; top: 0; cursor: ns-resize; }
  .ne { left: 100%; top: 0; cursor: nesw-resize; }
  .e { left: 100%; top: 50%; cursor: ew-resize; }
  .se { left: 100%; top: 100%; cursor: nwse-resize; }
  .s { left: 50%; top: 100%; cursor: ns-resize; }
  .sw { left: 0; top: 100%; cursor: nesw-resize; }
  .w { left: 0; top: 50%; cursor: ew-resize; }
  .n::after, .s::after { inset: 11px 6px; border-radius: 3px; }
  .e::after, .w::after { inset: 6px 11px; border-radius: 3px; }
</style>
