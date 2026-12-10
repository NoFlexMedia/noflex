<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Music's art: square for an album or track, a circle for an artist (DESIGN.md
     Music), through `Artwork` so it resolves in and morphs as posters do. -->
<script>
  import Artwork from "$components/Artwork.svelte";
  import { albumImagesOf } from "$lib/music/covers.svelte.js";

  let { work, width = 190, round = work?.kind === "ARTIST", eager = false } = $props();
  // Tracks carry no art of their own: a track's is its album's, read for the tracks on screen.
  let album = $derived(albumImagesOf(work));
  let fallback = $derived(album.length ? { images: album } : null);
</script>

<div class="cover" class:round><Artwork {work} kind="photo" {width} {eager} {fallback} /></div>

<style>
  .cover { position: relative; min-width: 0; }
  .cover :global(.art) { aspect-ratio: 1; }
  /* An album's art is the whole square; only a portrait's face sits high. */
  .cover:not(.round) :global(img) { object-position: center; }
  .round :global(.art) { border-radius: 50%; }
  .cover :global(.fallback) { justify-content: center; align-items: center; }
</style>
