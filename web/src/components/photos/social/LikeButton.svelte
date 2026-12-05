<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Heart from "phosphor-svelte/lib/Heart";
  import { likedBy } from "$lib/photos/social.svelte.js";
  import { app } from "$lib/session.svelte.js";

  /** A heart with its count for a `Thread`; `solid` on a page, plain over a photo. */
  let { thread, solid = false } = $props();
  let likes = $derived(thread.likes);
  let label = $derived(likes?.count ? `Liked by ${likedBy(likes, app.viewer?.id)}` : "Like");
</script>

<button class="like" class:solid class:on={likes?.liked} type="button" disabled={!likes} aria-pressed={likes?.liked ?? false} aria-label={likes?.liked ? `Unlike. ${label}` : `Like. ${label}`} title={label} onclick={() => thread.toggleLike()}>
  {#key likes?.liked}<span class="heart"><Heart weight={likes?.liked ? "fill" : "regular"} /></span>{/key}
  {#if likes?.count}<span class="tally">{likes.count}</span>{/if}
</button>

<style>
  .like { flex: none; display: inline-flex; align-items: center; gap: 6px; height: 40px; min-width: 40px; padding: 0 10px; justify-content: center; border-radius: 999px; color: inherit; font-weight: 600; font-variant-numeric: tabular-nums; transition: background var(--t-fast), transform var(--t-fast) var(--ease-out); }
  .like:hover { background: var(--surface-2); }
  .like:active { transform: scale(0.92); }
  .like.solid { background: var(--surface-2); color: var(--text); }
  .like.solid:hover { background: var(--surface-3); }
  .like.on { color: var(--danger); }
  .like:disabled { opacity: 0.5; cursor: default; }
  .heart { display: grid; }
  .like.on .heart { animation: pop 420ms var(--ease-spring); }
  .tally { font-size: 0.88rem; }
  @keyframes pop { from { transform: scale(0.6); } }
  @media (prefers-reduced-motion: reduce) { .like.on .heart { animation: none; } }
</style>
