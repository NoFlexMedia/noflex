<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ChatCircle from "phosphor-svelte/lib/ChatCircle";
  import Heart from "phosphor-svelte/lib/Heart";
  import { tick } from "svelte";
  import { likedBy } from "$lib/photos/social.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import Comment from "./Comment.svelte";
  import Composer from "./Composer.svelte";

  /** The comments on one photo in an album, beside it in the viewer: `thread` is its `Thread`. */
  let { thread } = $props();
  let list = $state();
  let count = $derived(thread.comments?.length ?? 0);

  // Newest at the bottom, by the box: keep it in view as they come.
  $effect(() => {
    if (!count) return;
    void tick().then(() => list?.scrollTo({ top: list.scrollHeight, behavior: "smooth" }));
  });
</script>

<aside class="thread" aria-label="Comments on this photo">
  <h2>Comments</h2>
  {#if thread.likes?.count}
    <p class="liked"><Heart weight="fill" size={15} />Liked by {likedBy(thread.likes, app.viewer?.id)}</p>
  {/if}
  <div class="scroll" bind:this={list}>
    {#if thread.error && !thread.comments}
      <div class="empty" role="alert">
        <p>{thread.error}</p>
        <button class="btn sm" type="button" onclick={() => thread.load()}>Try again</button>
      </div>
    {:else if !thread.comments}
      <div class="stack" aria-busy="true">{#each Array(3) as _}<div class="skeleton line"></div>{/each}</div>
    {:else if !thread.comments.length}
      <div class="empty">
        <ChatCircle size={28} />
        <p>No comments yet</p>
        <small>Everyone in the album sees what you say about this photo.</small>
      </div>
    {:else}
      {#each thread.comments as comment (comment.id)}
        <Comment {comment} ondelete={(c) => thread.remove(c)} />
      {/each}
    {/if}
  </div>
  <Composer onsend={(body) => thread.send(body)} busy={thread.sending} placeholder="Comment on this photo" />
</aside>

<style>
  .thread { display: grid; grid-template-rows: auto auto 1fr auto; gap: 12px; min-height: 0; padding: 64px 18px 18px; background: var(--bg-raised); border-left: 1px solid var(--line); }
  h2 { font-size: 1rem; font-weight: 650; }
  .liked { display: flex; align-items: center; gap: 6px; color: var(--text-2); font-size: 0.84rem; }
  .liked :global(svg) { color: var(--danger); flex: none; }
  .scroll { display: flex; flex-direction: column; gap: 16px; overflow-y: auto; overflow-x: hidden; overscroll-behavior: contain; min-height: 0; padding: 4px 2px; }
  .empty { margin: auto; display: grid; justify-items: center; gap: 6px; text-align: center; color: var(--text-3); padding: 24px 8px; }
  .empty p { color: var(--text-2); font-weight: 600; }
  .empty small { font-size: 0.82rem; max-width: 26ch; }
  .skeleton.line { height: 44px; border-radius: 10px; }
  @media (max-width: 759px) {
    .thread { max-height: 55dvh; border-left: 0; border-top: 1px solid var(--line); padding-top: 16px; }
  }
</style>
