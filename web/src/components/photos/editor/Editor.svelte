<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowClockwise from "phosphor-svelte/lib/ArrowClockwise";
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import ArrowUUpLeft from "phosphor-svelte/lib/ArrowUUpLeft";
  import ArrowUUpRight from "phosphor-svelte/lib/ArrowUUpRight";
  import CropIcon from "phosphor-svelte/lib/Crop";
  import Eye from "phosphor-svelte/lib/Eye";
  import FlipHorizontal from "phosphor-svelte/lib/FlipHorizontal";
  import FlipVertical from "phosphor-svelte/lib/FlipVertical";
  import MagicWand from "phosphor-svelte/lib/MagicWand";
  import Scissors from "phosphor-svelte/lib/Scissors";
  import SlidersHorizontal from "phosphor-svelte/lib/SlidersHorizontal";
  import X from "phosphor-svelte/lib/X";
  import { untrack } from "svelte";
  import { RevertPhotoEditStore, SavePhotoEditStore } from "$houdini";
  import * as R from "$lib/photos/edit/recipe.js";
  import { EditCanvas, loadBitmap } from "$lib/photos/edit/render.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import AdjustSlider from "./AdjustSlider.svelte";
  import CropFrame from "./CropFrame.svelte";
  import TrimBar from "./TrimBar.svelte";

  /**
   * Full-screen editor for one photo or video. `asset` is the viewer's
   * detail (`PhotoAssetDetail`); `onsaved(asset)` gets what the save or
   * revert returned, and `onclose()` leaves.
   */
  let { asset, onclose, onsaved } = $props();

  // The asset it opened on: a save closes the editor.
  const video = untrack(() => asset.media === "VIDEO");
  const saved = untrack(() => R.fromServer(asset.edit?.recipe));
  let recipe = $state.raw(saved);
  let past = $state.raw([]);
  let future = $state.raw([]);
  let tab = $state(video ? "trim" : "crop");
  let ratio = $state(null);
  let comparing = $state(false);
  let saving = $state(false);
  let leaving = $state(false);
  let failure = $state("");
  let source = $state.raw(null);
  let canvas = $state();
  let drawn = $state({ width: 0, height: 0 });
  let stageWidth = $state(0);
  let stageHeight = $state(0);
  let painter = null;
  let dirty = $derived(!R.same(recipe, saved));

  // ---- History: every landed change can be undone ----
  let before = null;
  function change(next) {
    past = [...past, recipe];
    future = [];
    recipe = next;
  }
  function live(next) {
    before ??= recipe;
    recipe = next;
  }
  function land() {
    if (before && !R.same(before, recipe)) {
      past = [...past, before];
      future = [];
    }
    before = null;
  }
  function undo() {
    if (!past.length) return;
    future = [recipe, ...future];
    recipe = past[past.length - 1];
    past = past.slice(0, -1);
  }
  function redo() {
    if (!future.length) return;
    past = [...past, recipe];
    recipe = future[0];
    future = future.slice(1);
  }

  // ---- Drawing ----
  $effect(() => {
    if (video || !canvas) return;
    const controller = new AbortController();
    try {
      painter = new EditCanvas(canvas);
    } catch (cause) {
      failure = cause instanceof Error ? cause.message : String(cause);
      return;
    }
    loadBitmap(mediaUrl(asset.originalPreviewUrl), controller.signal)
      .then((bitmap) => {
        painter?.setSource(bitmap);
        source = { bitmap, width: bitmap.width, height: bitmap.height };
      })
      .catch((cause) => { if (!controller.signal.aborted) failure = cause.message; });
    return () => {
      controller.abort();
      painter?.dispose();
      painter = null;
    };
  });

  $effect(() => {
    if (!source || !painter) return;
    painter.draw(recipe, { wholeFrame: tab === "crop" && !comparing, plain: comparing });
    drawn = { width: canvas.width, height: canvas.height };
  });

  // The drawing fits the stage whole, its shape kept.
  let fit = $derived.by(() => {
    if (!drawn.width || !stageWidth || !stageHeight) return { width: 0, height: 0 };
    const scale = Math.min(stageWidth / drawn.width, stageHeight / drawn.height);
    return { width: Math.floor(drawn.width * scale), height: Math.floor(drawn.height * scale) };
  });

  // ---- Crop and geometry ----
  const RATIOS = [
    { label: "Free", value: null },
    { label: "Original", value: "original" },
    { label: "Square", value: 1 },
    { label: "4:5", value: 4 / 5 },
    { label: "5:4", value: 5 / 4 },
    { label: "3:2", value: 3 / 2 },
    { label: "2:3", value: 2 / 3 },
    { label: "16:9", value: 16 / 9 },
    { label: "9:16", value: 9 / 16 },
  ];
  const pixelRatio = (value) => {
    if (value !== "original") return value;
    const [w, h] = source ? [source.width, source.height] : [1, 1];
    return w / h;
  };
  // Width over height in shares of the frame, for locking the crop box.
  let shape = $derived.by(() => {
    if (ratio == null || !source) return null;
    const [tw, th] = R.turned(recipe, source.width, source.height);
    return (pixelRatio(ratio) * th) / tw;
  });
  const inside = (crop) => !source || R.inside(recipe, source.width, source.height, crop);

  function pickRatio(value) {
    ratio = value;
    if (!source) return;
    change({ ...recipe, crop: R.withRatio(recipe, source.width, source.height, recipe.crop ?? R.FULL, value == null ? null : pixelRatio(value)) });
  }
  function straighten(degrees) {
    const next = { ...recipe, straighten: degrees };
    live(source ? { ...next, crop: R.fit(next, source.width, source.height, recipe.crop ?? R.FULL) } : next);
  }
  function resetGeometry() {
    ratio = null;
    change({ ...recipe, rotate: 0, flipHorizontal: false, flipVertical: false, straighten: 0, crop: null });
  }
  let geometryChanged = $derived(recipe.rotate !== 0 || recipe.flipHorizontal || recipe.flipVertical || recipe.straighten !== 0 || (recipe.crop != null && !R.same({ ...recipe, crop: null }, recipe)));

  // ---- Adjustments and filters ----
  function adjust(key, value) {
    live({ ...recipe, adjustments: { ...recipe.adjustments, [key]: value } });
  }
  function pickFilter(filter) {
    change({ ...recipe, filter: filter?.id ?? null, adjustments: { ...R.NEUTRAL, ...(filter?.adjustments ?? {}) } });
  }

  // Each filter's swatch is the photo drawn with it, small.
  let swatches = $state({});
  $effect(() => {
    if (tab !== "filters" || !source) return;
    const geometry = { ...recipe, adjustments: R.NEUTRAL };
    const small = document.createElement("canvas");
    const scale = Math.min(1, 160 / Math.max(source.width, source.height));
    small.width = Math.max(1, Math.round(source.width * scale));
    small.height = Math.max(1, Math.round(source.height * scale));
    small.getContext("2d")?.drawImage(source.bitmap, 0, 0, small.width, small.height);
    const offscreen = document.createElement("canvas");
    let thumbs;
    try {
      thumbs = new EditCanvas(offscreen);
    } catch {
      return;
    }
    thumbs.setSource(small);
    for (const filter of [null, ...R.FILTERS]) {
      const target = swatches[filter?.id ?? "none"];
      if (!target) continue;
      thumbs.draw({ ...geometry, adjustments: { ...R.NEUTRAL, ...(filter?.adjustments ?? {}) } });
      target.width = offscreen.width;
      target.height = offscreen.height;
      target.getContext("2d")?.drawImage(offscreen, 0, 0);
    }
    thumbs.dispose();
  });

  // ---- Saving ----
  let unchanged = $derived(video ? !recipe.trim : !R.changesPixels(recipe));

  async function save() {
    if (!dirty) return onclose();
    if (unchanged && !asset.edit) return onclose();
    saving = true;
    const result = await attempt(() => new SavePhotoEditStore().mutate({ id: asset.workId, recipe: R.toInput(recipe) }));
    saving = false;
    const next = result?.data?.savePhotoEdit;
    if (!next) return;
    onsaved(next);
    onclose();
  }

  async function revert() {
    const was = asset.edit?.recipe;
    saving = true;
    const result = await attempt(() => new RevertPhotoEditStore().mutate({ id: asset.workId }));
    saving = false;
    const next = result?.data?.revertPhotoEdit;
    if (!next) return;
    onsaved(next);
    onclose();
    if (was) {
      toast(video ? "The whole video is back." : "Back to the original.", "info", {
        label: "Undo",
        run: async () => {
          const again = await attempt(() => new SavePhotoEditStore().mutate({ id: asset.workId, recipe: R.toInput(R.fromServer(was)) }));
          if (again?.data?.savePhotoEdit) onsaved(again.data.savePhotoEdit);
        },
      });
    }
  }

  function cancel() {
    if (dirty && !leaving) { leaving = true; return; }
    onclose();
  }

  function keydown(event) {
    const mod = event.metaKey || event.ctrlKey;
    if (mod && event.key.toLowerCase() === "z") { event.preventDefault(); if (event.shiftKey) redo(); else undo(); }
    else if (mod && event.key.toLowerCase() === "y") { event.preventDefault(); redo(); }
    else if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); if (leaving) leaving = false; else cancel(); }
  }

  const TABS = video
    ? [{ id: "trim", label: "Trim", icon: Scissors }]
    : [
        { id: "crop", label: "Crop", icon: CropIcon },
        { id: "adjust", label: "Adjust", icon: SlidersHorizontal },
        { id: "filters", label: "Filters", icon: MagicWand },
      ];
</script>

<svelte:window onkeydowncapture={keydown} />

<div class="editor" role="dialog" aria-modal="true" aria-label={video ? "Trim video" : "Edit photo"}>
  <header class="bar">
    <button class="icon-btn" type="button" aria-label="Cancel" onclick={cancel}><X /></button>
    <span class="title">{video ? "Trim" : "Edit"}</span>
    <div class="history">
      <button class="icon-btn" type="button" aria-label="Undo" title="Undo" disabled={!past.length} onclick={undo}><ArrowUUpLeft /></button>
      <button class="icon-btn" type="button" aria-label="Redo" title="Redo" disabled={!future.length} onclick={redo}><ArrowUUpRight /></button>
      {#if !video}
        <button
          class="icon-btn compare"
          type="button"
          aria-label="Hold to see the original"
          title="Hold to see the original"
          class:on={comparing}
          onpointerdown={() => (comparing = true)}
          onpointerup={() => (comparing = false)}
          onpointerleave={() => (comparing = false)}
          onpointercancel={() => (comparing = false)}
          onkeydown={(event) => { if (event.key === " " || event.key === "Enter") { event.preventDefault(); comparing = true; } }}
          onkeyup={() => (comparing = false)}
        ><Eye /></button>
      {/if}
    </div>
    <span class="spacer"></span>
    {#if asset.edit}
      <button class="btn sm" type="button" disabled={saving} onclick={revert}>{video ? "Keep it all" : "Revert to original"}</button>
    {/if}
    <button class="btn sm primary" type="button" disabled={saving} onclick={save}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
  </header>

  {#if leaving}
    <div class="leave" role="alert">
      <span>Leave without saving your changes?</span>
      <button class="btn sm" type="button" onclick={() => (leaving = false)}>Keep editing</button>
      <button class="btn sm danger" type="button" onclick={onclose}>Discard</button>
    </div>
  {/if}

  <div class="stage">
    <div class="room" bind:clientWidth={stageWidth} bind:clientHeight={stageHeight}></div>
    {#if failure}
      <p class="error" role="alert">{failure}</p>
    {:else if video}
      <TrimBar src={mediaUrl(asset.previewUrl)} poster={asset.posterUrl ?? asset.thumbUrl ? mediaUrl(asset.posterUrl ?? asset.thumbUrl) : null} trim={recipe.trim} onchange={(trim) => live({ ...recipe, trim })} oncommit={land} />
    {:else}
      <div class="canvas" style:width="{fit.width}px" style:height="{fit.height}px">
        <canvas bind:this={canvas} class:ready={source} aria-label="The photo as edited"></canvas>
        {#if source && tab === "crop" && !comparing}
          <CropFrame crop={recipe.crop ?? R.FULL} {shape} valid={inside} onchange={(crop) => live({ ...recipe, crop })} oncommit={land} />
        {/if}
        {#if comparing}<span class="badge">Original</span>{/if}
      </div>
      {#if !source}<div class="loading" aria-busy="true"><span class="spinner"></span></div>{/if}
    {/if}
  </div>

  <div class="dock">
    {#if TABS.length > 1}
      <div class="tool-tabs" role="tablist" aria-label="Tools">
        {#each TABS as item (item.id)}
          <button type="button" role="tab" aria-selected={tab === item.id} class:on={tab === item.id} onclick={() => (tab = item.id)}><item.icon size={18} />{item.label}</button>
        {/each}
      </div>
    {/if}

    {#if tab === "crop"}
      <div class="tools">
        <div class="row">
          <button class="btn sm" type="button" onclick={() => change(R.turnClockwise(recipe))}><ArrowClockwise size={16} />Rotate</button>
          <button class="btn sm" type="button" onclick={() => change(R.mirror(recipe))}><FlipHorizontal size={16} />Flip</button>
          <button class="btn sm" type="button" onclick={() => change(R.mirror(recipe, true))}><FlipVertical size={16} />Flip vertically</button>
          <button class="btn sm" type="button" disabled={!geometryChanged} onclick={resetGeometry}><ArrowCounterClockwise size={16} />Reset</button>
        </div>
        <div class="ratios" role="radiogroup" aria-label="Aspect ratio">
          {#each RATIOS as item (item.label)}
            <button class="chip" type="button" role="radio" aria-checked={ratio === item.value} class:on={ratio === item.value} onclick={() => pickRatio(item.value)}>{item.label}</button>
          {/each}
        </div>
        <AdjustSlider label="Straighten" value={recipe.straighten} min={-R.MAX_STRAIGHTEN} max={R.MAX_STRAIGHTEN} step={0.1} scale={1} unit="°" oninput={straighten} onchange={land} />
      </div>
    {:else if tab === "adjust"}
      <div class="tools sliders">
        {#each R.ADJUSTMENTS as item (item.key)}
          <AdjustSlider label={item.label} value={recipe.adjustments[item.key]} oninput={(value) => adjust(item.key, value)} onchange={land} />
        {/each}
      </div>
    {:else if tab === "filters"}
      <div class="filters" role="radiogroup" aria-label="Filters">
        {#each [null, ...R.FILTERS] as filter (filter?.id ?? "none")}
          <button type="button" role="radio" aria-checked={recipe.filter === (filter?.id ?? null)} class:on={recipe.filter === (filter?.id ?? null)} onclick={() => pickFilter(filter)}>
            <canvas bind:this={swatches[filter?.id ?? "none"]} aria-hidden="true"></canvas>
            <span>{filter?.label ?? "None"}</span>
          </button>
        {/each}
      </div>
    {/if}
  </div>
</div>

<style>
  .editor { position: fixed; inset: 0; z-index: 95; display: grid; grid-template-rows: auto minmax(0, 1fr) auto; background: #050506; color: var(--text); animation: editor-in 200ms var(--ease-out); }
  @keyframes editor-in { from { opacity: 0; } }
  .bar { display: flex; align-items: center; gap: 8px; padding: 10px 12px; }
  .title { font-weight: 650; margin-right: 6px; }
  .history { display: flex; gap: 2px; }
  .icon-btn:disabled { opacity: 0.35; }
  .compare.on { background: var(--surface-3); color: var(--text); }
  .spacer { flex: 1; }
  .btn.danger { --btn-bg: var(--danger-soft); --btn-fg: var(--danger); }
  .leave { position: absolute; z-index: 3; top: 62px; left: 50%; translate: -50% 0; display: flex; align-items: center; gap: 10px; flex-wrap: wrap; justify-content: center; padding: 10px 14px; border-radius: var(--r); background: var(--bg-overlay); border: 1px solid var(--line-strong); box-shadow: var(--shadow-3); backdrop-filter: blur(18px); animation: pop-in 160ms var(--ease-out); }
  .leave span { font-size: 0.9rem; }
  .stage { position: relative; display: grid; place-items: center; min-height: 0; overflow: hidden; }
  /* The room the drawing has, inside the stage's margins. */
  .room { position: absolute; inset: 8px 24px 16px; pointer-events: none; }
  .canvas { position: relative; }
  canvas { display: block; width: 100%; height: 100%; opacity: 0; transition: opacity 200ms var(--ease-out); }
  canvas.ready { opacity: 1; }
  .badge { position: absolute; top: 10px; left: 10px; padding: 4px 10px; border-radius: 999px; background: rgb(0 0 0 / 0.6); font-size: 0.78rem; font-weight: 600; }
  .loading { position: absolute; inset: 0; display: grid; place-items: center; }
  .error { color: var(--text-2); max-width: 420px; text-align: center; }
  .dock { display: grid; gap: 12px; padding: 12px clamp(12px, 3vw, 28px) max(16px, env(safe-area-inset-bottom)); border-top: 1px solid var(--line); background: var(--bg-raised); max-height: 42vh; overflow-y: auto; }
  .tool-tabs { display: flex; gap: 6px; justify-content: center; }
  .tool-tabs button { display: inline-flex; align-items: center; gap: 8px; height: 36px; padding: 0 14px; border-radius: 999px; color: var(--text-2); font-weight: 600; font-size: 0.88rem; transition: background var(--t-fast), color var(--t-fast); }
  .tool-tabs button:hover { color: var(--text); background: var(--surface-2); }
  .tool-tabs button.on { color: var(--accent-ink); background: var(--accent); }
  .tools { display: grid; gap: 12px; width: min(760px, 100%); margin: 0 auto; }
  .tools.sliders { grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); column-gap: 28px; row-gap: 6px; }
  .row { display: flex; flex-wrap: wrap; gap: 8px; justify-content: center; }
  .ratios { display: flex; gap: 6px; overflow-x: auto; padding-bottom: 2px; justify-content: safe center; scrollbar-width: none; }
  .chip.on { background: var(--accent); color: var(--accent-ink); border-color: transparent; }
  .filters { display: flex; gap: 12px; overflow-x: auto; padding: 2px 2px 6px; justify-content: safe center; scrollbar-width: none; }
  .filters button { display: grid; justify-items: center; gap: 6px; flex: none; color: var(--text-2); font-size: 0.8rem; font-weight: 600; }
  .filters canvas { width: 76px; height: 76px; object-fit: cover; border-radius: 12px; opacity: 1; outline: 2px solid transparent; outline-offset: 2px; transition: outline-color var(--t-fast), transform var(--t-fast) var(--ease-out); background: var(--surface-2); }
  .filters button:hover canvas { transform: scale(1.04); }
  .filters button.on { color: var(--text); }
  .filters button.on canvas { outline-color: var(--accent); }
  @media (max-width: 759px) {
    .bar .title { display: none; }
    .room { inset: 4px 10px 10px; }
  }
  @media (prefers-reduced-motion: reduce) { .editor { animation: none; } }
</style>
