<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowDown from "phosphor-svelte/lib/ArrowDown";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import Path from "phosphor-svelte/lib/Path";
  import X from "phosphor-svelte/lib/X";
  import { MusicTrackSearchStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { playMusic } from "$lib/music/player.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import Cover from "./Cover.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  /**
   * Sonic Adventure: pick two tracks, and the queue walks from one to the
   * other through the music that sounds between them. `from` starts it
   * with a track already picked.
   */
  let { open = $bindable(false), from = null } = $props();

  let ends = $state({ from: null, to: null });
  let steps = $state(12);
  let busy = $state(false);
  $effect(() => { if (open) ends = { from, to: null }; });

  // One search box for whichever end is being picked.
  let picking = $state("from");
  let text = $state("");
  let results = $state([]);
  let searching = $state(false);
  let timer;
  $effect(() => {
    const query = text.trim();
    clearTimeout(timer);
    if (query.length < 2) { results = []; return; }
    timer = setTimeout(async () => {
      searching = true;
      try {
        const data = await request(new MusicTrackSearchStore(), { text: query });
        if (text.trim() === query) results = data.search.edges.map((edge) => edge.node.work).filter(Boolean);
      } catch { results = []; } finally { searching = false; }
    }, 220);
  });
  $effect(() => { picking = !ends.from ? "from" : !ends.to ? "to" : picking; });

  function pick(track) {
    ends = { ...ends, [picking]: track };
    text = "";
    results = [];
  }
  const clear = (end) => { ends = { ...ends, [end]: null }; picking = end; };

  async function go() {
    if (!ends.from || !ends.to || busy) return;
    busy = true;
    try {
      if (await playMusic({ adventure: { from: ends.from.id, to: ends.to.id, steps } })) open = false;
    } finally { busy = false; }
  }
</script>

{#snippet end(name, label)}
  {@const track = ends[name]}
  <div class="end" class:active={picking === name && !track}>
    <span class="end-label">{label}</span>
    {#if track}
      <div class="picked">
        <span class="thumb"><Cover work={track} width={44} /></span>
        <span class="what"><strong>{track.title}</strong><small>{track.musicTrack?.artistCredit ?? ""}</small></span>
        <button class="icon-btn sm" aria-label="Pick another {label.toLowerCase()} track" onclick={() => clear(name)}><X size={15} /></button>
      </div>
    {:else}
      <button class="placeholder" onclick={() => (picking = name)}>{picking === name ? "Search below" : "Pick a track"}</button>
    {/if}
  </div>
{/snippet}

<Dialog bind:open title="Sonic Adventure" description="Two tracks, and the music that sounds between them." width={520}>
  <div class="ends">
    {@render end("from", "From")}
    <span class="arrow" aria-hidden="true"><ArrowDown size={16} /></span>
    {@render end("to", "To")}
  </div>

  {#if !ends.from || !ends.to}
    <label class="search">
      <MagnifyingGlass size={17} />
      <span class="sr-only">Find the {picking === "from" ? "first" : "last"} track</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input type="search" bind:value={text} placeholder="Find a track…" autocomplete="off" autofocus />
      {#if searching}<span class="spinner sm"></span>{/if}
      <VoiceButton bind:value={text} label="Find a track" />
    </label>
    <div class="results" role="listbox" aria-label="Tracks">
      {#each results as track (track.id)}
        <button class="result" role="option" aria-selected="false" onclick={() => pick(track)}>
          <span class="thumb"><Cover work={track} width={36} /></span>
          <span class="what"><strong>{track.title}</strong><small>{track.musicTrack?.artistCredit ?? ""}</small></span>
        </button>
      {:else}
        {#if text.trim().length >= 2 && !searching}<p class="none">No tracks by that name.</p>{/if}
      {/each}
    </div>
  {/if}

  <label class="steps">
    <span>Length</span>
    <input type="range" min="3" max="50" step="1" bind:value={steps} aria-valuetext="{steps} tracks" />
    <span class="count tabular">{steps} tracks</span>
  </label>

  {#snippet footer()}
    <button class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" disabled={!ends.from || !ends.to || busy} onclick={go}>{#if busy}<span class="spinner sm"></span>{:else}<Path size={17} />{/if}Start the journey</button>
  {/snippet}
</Dialog>

<style>
  .ends { display: grid; gap: 6px; }
  .end { display: grid; grid-template-columns: 52px minmax(0, 1fr); align-items: center; gap: 10px; padding: 8px 10px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); transition: border-color var(--t); }
  .end.active { border-color: var(--line-strong); }
  .end-label { color: var(--text-3); font-size: 0.8rem; font-weight: 600; text-transform: uppercase; letter-spacing: 0.08em; }
  .arrow { justify-self: center; color: var(--text-3); }
  .picked { display: grid; grid-template-columns: 44px minmax(0, 1fr) auto; align-items: center; gap: 10px; min-width: 0; }
  .placeholder { justify-self: start; height: 44px; color: var(--text-2); font-size: 0.92rem; }
  .thumb { display: block; width: 44px; }
  .result .thumb { width: 36px; }
  .thumb :global(.art) { border-radius: var(--r-xs); }
  .what { display: grid; min-width: 0; }
  .what strong { font-size: 0.92rem; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .what small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .search { display: flex; align-items: center; gap: 10px; margin-top: 14px; height: 42px; padding: 0 14px; border-radius: var(--r); background: var(--surface-2); border: 1px solid var(--line); color: var(--text-3); }
  .search:focus-within { border-color: var(--line-strong); }
  .search input { flex: 1; min-width: 0; height: 100%; background: none; border: 0; color: var(--text); font-size: 0.94rem; outline: none; }
  .results { display: grid; max-height: 240px; overflow-y: auto; margin-top: 6px; }
  .result { display: grid; grid-template-columns: 36px minmax(0, 1fr); align-items: center; gap: 10px; padding: 6px 8px; border-radius: var(--r-s); text-align: left; transition: background var(--t); }
  .result:hover, .result:focus-visible { background: var(--surface-2); outline: none; }
  .none { padding: 10px 8px; color: var(--text-3); font-size: 0.88rem; }
  .steps { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 12px; margin-top: 16px; color: var(--text-2); font-size: 0.88rem; }
  .steps input { accent-color: var(--accent); }
  .count { color: var(--text); font-weight: 600; min-width: 70px; text-align: right; }
</style>
