<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Play from "phosphor-svelte/lib/Play";
  import Aperture from "phosphor-svelte/lib/Aperture";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import Circle from "phosphor-svelte/lib/Circle";
  import Gif from "phosphor-svelte/lib/Gif";
  import Heart from "phosphor-svelte/lib/Heart";
  import Panorama from "phosphor-svelte/lib/Panorama";
  import Stack from "phosphor-svelte/lib/Stack";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { mediaUrl } from "$lib/tokens.js";

  /**
   * `asset` is a `PhotoTile`. `onopen(asset, event)` is a click or tap.
   * When `selectable`, a check in the corner (or a long press) calls
   * `onpick(asset, range)`; `selecting` shows every tile's check.
   * `owner` names whoever shared it, when it isn't the viewer's.
   */
  let { asset, label, onopen, selectable = false, selecting = false, selected = false, onpick = null, owner = null } = $props();
  let loaded = $state(false);
  let src = $derived(asset.thumbUrl ? mediaUrl(asset.thumbUrl) : null);
  $effect(() => { src; loaded = false; });

  // A long press picks, on touch, and the click it ends in doesn't open.
  let pressTimer = 0;
  let pressed = false;
  function pointerdown(event) {
    if (!selectable || event.pointerType === "mouse") return;
    pressed = false;
    pressTimer = setTimeout(() => { pressed = true; navigator.vibrate?.(10); onpick?.(asset, false); }, 450);
  }
  const cancelPress = () => clearTimeout(pressTimer);
  function click(event) {
    if (pressed) { pressed = false; event.preventDefault(); return; }
    onopen(asset, event);
  }
  function check(event) {
    event.stopPropagation();
    onpick?.(asset, event.shiftKey);
  }
</script>

<div class="tile" class:selected class:selecting>
  <button class="open" type="button" aria-label={label} onclick={click} onpointerdown={pointerdown} onpointerup={cancelPress} onpointerleave={cancelPress} onpointercancel={cancelPress} oncontextmenu={(event) => { if (pressed) event.preventDefault(); }} data-photo={asset.workId}>
    {#if asset.thumbhash}<canvas class="hash" use:thumbhash={asset.thumbhash} aria-hidden="true"></canvas>{/if}
    {#if src}
      <img {src} alt="" loading="lazy" decoding="async" draggable="false" class:loaded onload={() => (loaded = true)} />
    {:else if !asset.thumbhash}
      <span class="pending" aria-hidden="true"></span>
    {/if}
    {#if asset.media === "VIDEO"}<span class="badge" aria-hidden="true"><Play size={14} weight="fill" /></span>
    {:else if asset.burstCount > 1}<span class="badge count" aria-hidden="true"><Stack size={13} weight="bold" />{asset.burstCount}</span>
    {:else if asset.hasMotion}<span class="badge" aria-hidden="true"><Aperture size={14} weight="bold" /></span>
    {:else if asset.isAnimated}<span class="badge" aria-hidden="true"><Gif size={16} weight="bold" /></span>
    {:else if asset.isPanorama}<span class="badge" aria-hidden="true"><Panorama size={14} weight="bold" /></span>{/if}
    {#if asset.favorite && !owner}<span class="fav" aria-hidden="true"><Heart size={14} weight="fill" /></span>{/if}
    {#if owner}<span class="owner" title={`Shared by ${owner}`}>{owner.slice(0, 1).toUpperCase()}</span>{/if}
  </button>
  {#if selectable}
    <button class="pick" type="button" aria-pressed={selected} aria-label={`${selected ? "Unselect" : "Select"} ${label}`} onclick={check}>
      {#if selected}<CheckCircle size={22} weight="fill" />{:else}<Circle size={22} />{/if}
    </button>
  {/if}
</div>

<style>
  .tile { position: relative; width: 100%; height: 100%; border-radius: 2px; overflow: hidden; background: var(--surface-2); }
  .open { position: absolute; inset: 0; display: block; width: 100%; height: 100%; padding: 0; border: 0; background: none; cursor: zoom-in; -webkit-touch-callout: none; user-select: none; transition: inset 200ms var(--ease-out); }
  .selecting .open { cursor: pointer; }
  .selected .open { inset: 10px; border-radius: 6px; overflow: hidden; }
  .open:focus-visible { outline: 2px solid var(--focus); outline-offset: -2px; z-index: 1; }
  .hash, img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  img { opacity: 0; transition: opacity 260ms var(--ease-out), transform var(--t) var(--ease-out); }
  img.loaded { opacity: 1; }
  .tile:not(.selecting):hover img { transform: scale(1.025); }
  .pending { position: absolute; inset: 0; background: linear-gradient(110deg, transparent 30%, rgb(255 255 255 / 0.05) 50%, transparent 70%) var(--surface-2); background-size: 200% 100%; animation: sheen 1.4s linear infinite; }
  @keyframes sheen { to { background-position: -200% 0; } }
  .badge, .fav, .owner { position: absolute; display: grid; place-items: center; width: 22px; height: 22px; border-radius: 50%; background: rgb(0 0 0 / 0.45); color: #fff; backdrop-filter: blur(6px); }
  .badge { top: 6px; right: 6px; }
  .badge.count { width: auto; gap: 3px; padding: 0 7px; border-radius: 11px; font-size: 0.72rem; font-weight: 600; }
  .fav { bottom: 6px; left: 6px; color: var(--danger); }
  .owner { bottom: 6px; right: 6px; font-size: 0.7rem; font-weight: 700; color: var(--accent-ink); background: linear-gradient(135deg, var(--accent), #8de2c5); }
  .pick { position: absolute; top: 4px; left: 4px; z-index: 2; display: grid; place-items: center; width: 30px; height: 30px; border-radius: 50%; color: #fff; filter: drop-shadow(0 1px 3px rgb(0 0 0 / 0.6)); opacity: 0; transition: opacity var(--t) var(--ease-out), transform var(--t-fast) var(--ease-spring); }
  .tile:hover .pick, .pick:focus-visible, .selecting .pick { opacity: 1; }
  .pick:active { transform: scale(0.88); }
  .selected .pick { opacity: 1; color: var(--accent); }
  @media (hover: none) { .tile:not(.selecting) .pick { display: none; } }
  @media (prefers-reduced-motion: reduce) { .pending { animation: none; } img, .open { transition: none; } }
</style>
