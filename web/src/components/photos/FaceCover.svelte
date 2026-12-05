<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import User from "phosphor-svelte/lib/User";
  import PawPrint from "phosphor-svelte/lib/PawPrint";
  import { mediaUrl } from "$lib/tokens.js";

  /**
   * A person's or pet's face, cut from their cover photo's thumbnail: the
   * box, with room around it, scaled to fill a circle. `cover` is a
   * `PhotoDetection` with its `box` and `asset`.
   */
  let { cover, kind = "FACE", size = 96 } = $props();
  let loaded = $state(false);
  let asset = $derived(cover?.asset ?? null);
  let src = $derived(asset?.thumbUrl ? mediaUrl(asset.thumbUrl) : null);

  // The square around the box, in the photo's own proportions.
  let frame = $derived.by(() => {
    if (!cover || !asset?.aspectRatio) return null;
    const aspect = asset.aspectRatio;
    const { x, y, width, height } = cover.box;
    // Sides in units of the photo's height.
    const side = Math.max(width * aspect, height) * (kind === "FACE" ? 1.6 : 1.1);
    const cx = (x + width / 2) * aspect;
    const cy = y + height / 2;
    const scale = size / side;
    return {
      width: aspect * scale,
      height: scale,
      left: (side / 2 - cx) * scale,
      top: (side / 2 - cy) * scale,
    };
  });
</script>

<span class="cover" style:width="{size}px" style:height="{size}px">
  {#if frame && src}
    <img {src} alt="" draggable="false" class:loaded onload={() => (loaded = true)}
      style:width="{frame.width}px" style:height="{frame.height}px" style:left="{frame.left}px" style:top="{frame.top}px" />
  {:else}
    <span class="glyph" aria-hidden="true">{#if kind === "PET"}<PawPrint size={size / 2.4} />{:else}<User size={size / 2.4} />{/if}</span>
  {/if}
</span>

<style>
  .cover { position: relative; display: block; overflow: hidden; border-radius: 50%; background: var(--surface-2); flex: none; }
  img { position: absolute; max-width: none; opacity: 0; transition: opacity 260ms var(--ease-out); }
  img.loaded { opacity: 1; }
  .glyph { display: grid; place-items: center; width: 100%; height: 100%; color: var(--text-3); }
  @media (prefers-reduced-motion: reduce) { img { transition: none; } }
</style>
