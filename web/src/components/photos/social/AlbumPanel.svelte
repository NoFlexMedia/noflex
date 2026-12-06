<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ChatsCircle from "phosphor-svelte/lib/ChatsCircle";
  import Heart from "phosphor-svelte/lib/Heart";
  import { tick } from "svelte";
  import { ago } from "$components/account/relative.js";
  import { deleteComment, likedBy } from "$lib/photos/social.svelte.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { app } from "$lib/session.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import Comment from "./Comment.svelte";
  import Composer from "./Composer.svelte";

  /**
   * An album's activity and comments, oldest at the top, with a box for
   * commenting on the album. `feed` is `photoAlbumActivity` (newest first),
   * null while it loads; `error` says why it didn't. `likes` is the album's
   * own `Thread`, which also sends comments. Entries by others after `since`
   * are marked new. `onopen(workId)` shows a photo an entry is about.
   */
  let { feed, error = "", likes, since = null, onopen, onretry, heading = true } = $props();
  let entries = $derived(feed ? [...feed].reverse() : null);
  let firstNew = $derived(since && entries ? entries.find((entry) => entry.actor?.id !== app.viewer?.id && Date.parse(entry.at) > Date.parse(since))?.id : null);
  let list = $state();

  $effect(() => {
    if (!entries?.length) return;
    void tick().then(() => list?.scrollTo({ top: list.scrollHeight }));
  });

  const who = (entry) => (entry.actor?.id === app.viewer?.id ? "You" : entry.actor?.name ?? "Someone");
  const photos = (n) => `${n} ${n === 1 ? "photo" : "photos"}`;
  function said(entry) {
    if (entry.kind === "ADDED") return `${who(entry)} added ${photos(entry.itemCount)}`;
    if (entry.kind === "JOINED") return `${who(entry)} joined`;
    if (entry.kind === "LEFT") return `${who(entry)} left`;
    if (entry.kind === "LIKED") return `${who(entry)} liked ${entry.itemCount ? "a photo" : "the album"}`;
    return "";
  }
</script>

<section class="feed" aria-label="Activity and comments">
  {#if heading}<h2>Activity</h2>{/if}
  {#if likes.likes?.count}
    <p class="liked"><Heart weight="fill" size={15} />Liked by {likedBy(likes.likes, app.viewer?.id)}</p>
  {/if}
  <div class="scroll" bind:this={list}>
    {#if error && !entries}
      <div class="empty" role="alert">
        <p>The activity couldn’t load</p>
        <small>{error}</small>
        <button class="btn sm" type="button" onclick={onretry}>Try again</button>
      </div>
    {:else if !entries}
      <div class="stack" aria-busy="true">{#each Array(5) as _}<div class="skeleton line"></div>{/each}</div>
    {:else if !entries.length}
      <div class="empty">
        <ChatsCircle size={30} />
        <p>Nothing yet</p>
        <small>Photos added, likes and comments show here for everyone in the album.</small>
      </div>
    {:else}
      <ol>
        {#each entries as entry (entry.id)}
          {#if entry.id === firstNew}<li class="new" aria-label="New since you last looked"><span>New</span></li>{/if}
          <li>
            {#if entry.comment}
              <Comment comment={entry.comment} ondelete={deleteComment}>
                {#if entry.items.length}
                  {@const item = entry.items[0]}
                  <button class="about" type="button" onclick={() => onopen?.(item.workId)} aria-label="Show the photo it’s about">
                    <span class="thumb">{#if item.thumbhash}<canvas use:thumbhash={item.thumbhash} aria-hidden="true"></canvas>{/if}{#if item.thumbUrl}<img src={mediaUrl(item.thumbUrl)} alt="" loading="lazy" />{/if}</span>
                    on a photo
                  </button>
                {/if}
              </Comment>
            {:else}
              <div class="event">
                <span class="mark" class:like={entry.kind === "LIKED"} aria-hidden="true">{#if entry.kind === "LIKED"}<Heart weight="fill" size={12} />{/if}</span>
                <div>
                  <p>{said(entry)} <time datetime={entry.at}>{ago(entry.at)}</time></p>
                  {#if entry.items.length}
                    <span class="thumbs">
                      {#each entry.items as item (item.workId)}
                        <button class="thumb" type="button" onclick={() => onopen?.(item.workId)} aria-label="Show this photo">{#if item.thumbhash}<canvas use:thumbhash={item.thumbhash} aria-hidden="true"></canvas>{/if}{#if item.thumbUrl}<img src={mediaUrl(item.thumbUrl)} alt="" loading="lazy" />{/if}</button>
                      {/each}
                    </span>
                  {/if}
                </div>
              </div>
            {/if}
          </li>
        {/each}
      </ol>
    {/if}
  </div>
  <Composer onsend={(body) => likes.send(body)} busy={likes.sending} placeholder="Comment on the album" />
</section>

<style>
  /* The list takes what's left, however many of the heading and the likes line there are. */
  .feed { display: flex; flex-direction: column; gap: 12px; min-height: 0; height: 100%; }
  h2 { font-size: 1.05rem; font-weight: 650; }
  .liked { display: flex; align-items: center; gap: 6px; color: var(--text-2); font-size: 0.84rem; }
  .liked :global(svg) { color: var(--danger); flex: none; }
  .scroll { flex: 1 1 0; overflow-y: auto; overflow-x: hidden; overscroll-behavior: contain; min-height: 0; padding: 4px 2px; }
  ol { list-style: none; margin: 0; padding: 0; display: grid; gap: 16px; }
  .new { display: flex; align-items: center; gap: 10px; color: var(--accent); font-size: 0.72rem; font-weight: 700; letter-spacing: 0.12em; text-transform: uppercase; }
  .new::before, .new::after { content: ""; flex: 1; height: 1px; background: var(--accent-soft); }
  .event { display: flex; gap: 10px; align-items: flex-start; }
  .mark { display: grid; place-items: center; width: 30px; height: 30px; flex: none; }
  .mark::before { content: ""; width: 6px; height: 6px; border-radius: 50%; background: var(--text-3); }
  .mark.like::before { display: none; }
  .mark.like { color: var(--danger); }
  .event p { color: var(--text-2); font-size: 0.88rem; padding-top: 6px; }
  time { color: var(--text-3); font-size: 0.76rem; margin-left: 4px; white-space: nowrap; }
  .thumbs { display: flex; gap: 4px; margin-top: 8px; flex-wrap: wrap; }
  .thumb { position: relative; display: block; width: 52px; height: 52px; border-radius: var(--r-xs); overflow: hidden; background: var(--surface-2); flex: none; transition: transform var(--t-fast) var(--ease-out); }
  .thumb:hover { transform: translateY(-1px); }
  .thumb:active { transform: scale(0.95); }
  .thumb canvas, .thumb img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .about { display: inline-flex; align-items: center; gap: 8px; margin: 2px 0 4px; color: var(--text-3); font-size: 0.8rem; justify-self: start; }
  .about .thumb { width: 40px; height: 40px; }
  .empty { margin: 24px auto; display: grid; justify-items: center; gap: 6px; text-align: center; color: var(--text-3); padding: 0 8px; }
  .empty p { color: var(--text-2); font-weight: 600; }
  .empty small { font-size: 0.82rem; max-width: 30ch; }
  .skeleton.line { height: 44px; border-radius: 10px; }
</style>
