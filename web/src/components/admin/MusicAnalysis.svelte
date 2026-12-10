<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import { untrack } from "svelte";
  import { AdminMusicAnalysisStore } from "$houdini";
  import { working } from "$lib/backgroundTasks.js";
  import { request } from "$lib/graphql.js";
  import Chip from "$components/ui/Chip.svelte";
  import { ratio } from "./status/fmt.js";
  import Meter from "./status/Meter.svelte";

  /**
   * How far music's sweeps have got, as "N of M": loudness and waveforms per
   * file, sound per track. The counts aren't pushed, so they're read again as
   * `tasks` (the background tasks, which are) move, at most every few seconds.
   */
  let { tasks = [] } = $props();

  const store = new AdminMusicAnalysisStore();
  let counts = $state.raw(null);
  const GAP_MS = 3000;
  let last = 0;
  let timer;
  async function read() {
    last = Date.now();
    try { counts = (await request(store)).musicAnalysisProgress; } catch { /* the next move tries again */ }
  }
  let beat = $derived(tasks.filter((task) => task.kind.startsWith("MUSIC_")).map((task) => `${task.kind}:${task.run?.done ?? ""}:${task.lastRun?.finishedAt ?? ""}`).join("|"));
  $effect(() => {
    void beat;
    untrack(() => {
      clearTimeout(timer);
      const wait = Math.max(0, last + GAP_MS - Date.now());
      timer = setTimeout(read, wait);
    });
  });
  $effect(() => () => clearTimeout(timer));

  let rows = $derived(counts ? [
    { key: "sound", label: "Sound", about: "Heard by the sound model, for radios, Sonic Adventure and moods", done: counts.sonicAnalysed, of: counts.tracks, noun: "tracks" },
    { key: "loudness", label: "Loudness", about: "Measured for leveling and sweet fades", done: counts.loudnessMeasured, of: counts.trackFiles, noun: "files" },
    { key: "waveforms", label: "Waveforms", about: "Read for the seek bar’s waveform", done: counts.waveformsRead, of: counts.trackFiles, noun: "files" },
  ] : []);
  let complete = $derived(rows.every((row) => row.done >= row.of));
  // Short of done but idle is a sweep waiting (a model to download, or turned off), not one running.
  let running = $derived(tasks.some((task) => task.kind.startsWith("MUSIC_") && working(task)));
</script>

{#if counts?.tracks}
  <section class="panel dense" aria-labelledby="music-analysis">
    <header class="panel-head">
      <span class="panel-icon"><MusicNotes size={18} /></span>
      <div><h2 id="music-analysis">Music analysis</h2><p>What the server has worked out about every track across the music libraries.</p></div>
      <span class="spacer"></span>
      {#if complete}<Chip label="All caught up" tone="success" />{:else if running}<Chip label="In progress" tone="progress" />{/if}
    </header>
    <ul class="rows">
      {#each rows as row (row.key)}
        <li>
          <div class="row-head"><strong>{row.label}</strong><span class="tabular">{row.done.toLocaleString()} of {row.of.toLocaleString()} {row.noun}</span></div>
          <Meter pct={ratio(row.done, row.of)} warn={101} bad={101} thin label="{row.label}: {row.done} of {row.of} {row.noun}" />
          <small>{row.about}</small>
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .rows { display: grid; gap: 14px; grid-template-columns: repeat(auto-fill, minmax(min(100%, 240px), 1fr)); }
  li { display: grid; gap: 6px; min-width: 0; }
  .row-head { display: flex; justify-content: space-between; align-items: baseline; gap: 10px; }
  .row-head strong { font-weight: 600; }
  .row-head span { color: var(--text-2); font-size: 0.86rem; }
  small { color: var(--text-3); font-size: 0.8rem; }
</style>
