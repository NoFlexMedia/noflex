<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- A queued track's square cover: its album's art, else a tile of its own hue
     with a note, so a row or the player never shows an empty box. -->
<script>
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import { sized } from "$lib/images.js";
  import { coverOf } from "$lib/music/covers.svelte.js";

  let { work, size = 48, eager = false } = $props();

  let url = $derived(coverOf(work));
  let hue = $derived.by(() => {
    let hash = 0;
    for (const letter of String(work?.parentId ?? work?.id ?? "")) hash = (hash * 31 + letter.charCodeAt(0)) | 0;
    return Math.abs(hash) % 360;
  });
  let loaded = $state(false);
  $effect(() => { url; loaded = false; });
</script>

<span class="art" style:--hue={hue}>
  {#if url}<img src={sized(url, Math.round(size * 2))} alt="" loading={eager ? "eager" : "lazy"} decoding="async" class:loaded onload={() => (loaded = true)} />{/if}
  {#if !url || !loaded}<span class="none" aria-hidden="true"><MusicNotes size={Math.max(14, Math.round(size * 0.32))} /></span>{/if}
</span>

<style>
  .art { position: relative; display: block; width: 100%; aspect-ratio: 1; overflow: hidden; border-radius: inherit; background: var(--surface-2); }
  img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; opacity: 0; transition: opacity var(--t) var(--ease-out); }
  img.loaded { opacity: 1; }
  .none { position: absolute; inset: 0; display: grid; place-items: center; color: rgb(255 255 255 / 0.5); background: linear-gradient(135deg, hsl(var(--hue) 32% 22%), hsl(calc(var(--hue) + 40) 30% 12%)); }
</style>
