<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { tick } from "svelte";
  import SpeakerHigh from "phosphor-svelte/lib/SpeakerHigh";
  import { timecode } from "$format";
  import { chapterIndex, chapterTitle } from "$lib/books.js";

  /**
   * A recording's chapters with where each starts and how long it runs.
   * `current` is the whole-book position playing now, which it marks and
   * keeps in view; `heard` the viewer's saved place when nothing plays.
   * `onpick` gets a chapter's start.
   */
  let { chapters, total, current = null, heard = null, onpick, compact = false } = $props();

  let at = $derived(chapterIndex(chapters, current ?? heard ?? -1));
  let list = $state();
  // Keep the chapter playing in view as the book moves on, without yanking a list the viewer scrolled.
  let followed = -1;
  $effect(() => {
    const index = at;
    if (current == null || index === followed || !list) return;
    followed = index;
    tick().then(() => list?.querySelector(`[data-index="${index}"]`)?.scrollIntoView({ block: "nearest", behavior: "smooth" }));
  });
</script>

<ol class="chapters" class:compact class:stagger={!compact} bind:this={list}>
  {#each chapters as chapter, index (index)}
    {@const end = chapters[index + 1]?.positionMs ?? total}
    {@const playing = current != null && index === at}
    {@const done = index < at}
    <li style:--i={Math.min(index, 14)} data-index={index}>
      <button class:playing class:done class:resume={!playing && heard != null && index === at} onclick={() => onpick(chapter.positionMs)} aria-current={playing ? "true" : undefined}>
        <span class="n">{#if playing}<SpeakerHigh size={15} weight="fill" />{:else}{index + 1}{/if}</span>
        <span class="t">{chapterTitle(chapter, index)}</span>
        <span class="at tabular">{timecode(chapter.positionMs)}</span>
        <span class="len tabular">{end > chapter.positionMs ? timecode(end - chapter.positionMs) : ""}</span>
        {#if playing && end > chapter.positionMs}<span class="bar" style:width="{Math.min(100, ((current - chapter.positionMs) / (end - chapter.positionMs)) * 100)}%"></span>{/if}
      </button>
    </li>
  {/each}
</ol>

<style>
  .chapters { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; max-width: 760px; }
  .compact { max-width: none; }
  button { position: relative; display: grid; grid-template-columns: 34px minmax(0, 1fr) auto 72px; align-items: center; gap: 12px; width: 100%; padding: 11px 12px; border-radius: var(--r); text-align: left; color: var(--text-2); overflow: hidden; transition: background var(--t), color var(--t), transform var(--t-release) var(--ease-spring); }
  button:hover { background: var(--surface-2); color: var(--text); }
  button:active { transform: scale(0.99); }
  .n { display: grid; place-items: center; color: var(--text-3); font-size: 0.82rem; font-variant-numeric: tabular-nums; }
  .t { font-weight: 560; font-size: 0.92rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .at { color: var(--text-3); font-size: 0.82rem; }
  .len { color: var(--text-3); font-size: 0.82rem; text-align: right; }
  .done { color: var(--text-3); }
  .playing { background: var(--accent-soft); color: var(--text); }
  .playing .n { color: var(--accent); }
  .resume .n { color: var(--accent); }
  .bar { position: absolute; left: 0; bottom: 0; height: 2px; background: var(--accent); transition: width 900ms linear; }
  .compact button { grid-template-columns: 30px minmax(0, 1fr) auto; padding: 10px; }
  .compact .len { display: none; }
  @media (max-width: 520px) { button { grid-template-columns: 28px minmax(0, 1fr) auto; } .len { display: none; } }
</style>
