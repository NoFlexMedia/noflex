<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Lyrics (DESIGN.md Music): timed lyrics follow the song, the current line in
     full white and the rest dimmed, the page easing to keep it a third of the
     way down; a tap on a line seeks there. Untimed lyrics are a plain page. -->
<script>
  import { CachePolicy, TrackLyricsStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { music, seek } from "$lib/music/player.svelte.js";
  import { prefersReducedMotion } from "$lib/ui.svelte.js";

  let { onclose } = $props();

  let lyrics = $state(null);
  let failed = $state(false);
  let trackId = $derived(music.current?.track?.id);
  $effect(() => {
    const id = trackId;
    lyrics = null;
    failed = false;
    if (!id) return;
    let stale = false;
    request(new TrackLyricsStore(), { id }, { policy: CachePolicy.CacheOrNetwork }).then(
      (data) => { if (!stale) { lyrics = data.trackLyrics ?? { synced: false, lines: [] }; } },
      () => { if (!stale) failed = true; },
    );
    return () => { stale = true; };
  });

  let lines = $derived(lyrics?.lines ?? []);
  let synced = $derived(!!lyrics?.synced);
  let current = $derived.by(() => {
    if (!synced) return -1;
    let at = -1;
    for (let index = 0; index < lines.length; index++) {
      if ((lines[index].startMs ?? Infinity) <= music.positionMs + 150) at = index; else break;
    }
    return at;
  });

  let page = $state();
  // Held off while the listener scrolls the page themselves, for a few seconds.
  let browsing = 0;
  $effect(() => {
    const index = current;
    if (index < 0 || !page || Date.now() - browsing < 4000) return;
    const line = page.querySelector(`[data-line="${index}"]`);
    if (!line) return;
    const top = line.offsetTop - page.clientHeight / 3 + line.offsetHeight / 2;
    page.scrollTo({ top, behavior: prefersReducedMotion() ? "auto" : "smooth" });
  });
</script>

<div class="head">
  <h3>Lyrics</h3>
  <button class="btn ghost sm" onclick={onclose}>Done</button>
</div>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="page" class:synced bind:this={page} onwheel={() => (browsing = Date.now())} ontouchmove={() => (browsing = Date.now())}>
  {#if failed}
    <p class="note">The lyrics couldn’t be loaded.</p>
  {:else if !lyrics}
    <p class="note"><span class="spinner sm"></span></p>
  {:else if !lines.length}
    <p class="note">No lyrics for this track.</p>
  {:else if synced}
    <ol>
      {#each lines as line, index (index)}
        <li><button data-line={index} class:now={index === current} class:past={index < current} onclick={() => { browsing = 0; seek(line.startMs ?? 0); }}>{line.text || "♪"}</button></li>
      {/each}
    </ol>
  {:else}
    <div class="plain">{#each lines as line, index (index)}<p>{line.text || " "}</p>{/each}</div>
  {/if}
</div>

<style>
  .head { display: flex; align-items: center; justify-content: space-between; padding: 12px 12px 8px 16px; border-bottom: 1px solid var(--line); }
  h3 { font-size: 1rem; }
  .page { position: relative; overflow-y: auto; padding: 18px 20px 40vh; scrollbar-width: thin; }
  ol { display: grid; gap: 6px; }
  button { display: block; width: 100%; padding: 4px 6px; border-radius: var(--r-s); text-align: left; font-size: clamp(1.15rem, 2vw, 1.5rem); font-weight: 700; line-height: 1.3; letter-spacing: -0.015em; color: var(--text-3); transition: color var(--t-slow) var(--ease-out), background var(--t); }
  button:hover { background: var(--surface-2); color: var(--text-2); }
  button.past { opacity: 0.7; }
  button.now { color: var(--text); }
  .plain { display: grid; gap: 4px; color: var(--text-2); font-size: 1.02rem; line-height: 1.55; }
  .note { display: flex; justify-content: center; padding: 24px; color: var(--text-3); }
</style>
