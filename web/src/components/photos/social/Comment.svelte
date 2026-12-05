<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Trash from "phosphor-svelte/lib/Trash";
  import { ago } from "$components/account/relative.js";

  /**
   * One comment (`AlbumCommentFields`). `ondelete(comment)` is offered when
   * the reader may delete it; `children` sits above its text, for what it's
   * about.
   */
  let { comment, ondelete = null, children = null } = $props();
  let name = $derived(comment.author?.name ?? "Someone");
  const full = (value) => new Date(value).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
</script>

<article class="comment" class:mine={comment.mine}>
  <span class="avatar" aria-hidden="true">{name.slice(0, 1).toUpperCase()}</span>
  <div class="text">
    <header>
      <strong>{comment.mine ? "You" : name}</strong>
      {#if comment.formerMember}<span class="former" title="No longer in this album">Former member</span>{/if}
      <time datetime={comment.at} title={full(comment.at)}>{ago(comment.at)}</time>
    </header>
    {@render children?.()}
    <p>{comment.body}</p>
  </div>
  {#if comment.canDelete && ondelete}
    <button class="icon-btn sm delete" type="button" aria-label="Delete comment" title="Delete comment" onclick={() => ondelete(comment)}><Trash size={16} /></button>
  {/if}
</article>

<style>
  .comment { position: relative; display: flex; gap: 10px; align-items: flex-start; }
  .avatar { width: 30px; height: 30px; font-size: 0.72rem; }
  .comment.mine .avatar { background: var(--surface-3); color: var(--text); }
  .text { min-width: 0; flex: 1; display: grid; gap: 3px; }
  header { display: flex; align-items: baseline; gap: 8px; flex-wrap: wrap; font-size: 0.84rem; }
  strong { font-weight: 650; }
  time { color: var(--text-3); font-size: 0.76rem; }
  .former { font-size: 0.7rem; font-weight: 600; color: var(--text-3); padding: 1px 7px; border-radius: 999px; background: var(--surface-2); }
  p { white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text); line-height: 1.45; }
  .delete { position: absolute; top: -6px; right: 0; opacity: 0; color: var(--text-3); transition: opacity var(--t-fast); }
  .comment:hover .delete, .delete:focus-visible { opacity: 1; }
  .delete:hover { color: var(--danger); }
  @media (hover: none) { .delete { opacity: 0.7; } }
</style>
