<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import Hourglass from "phosphor-svelte/lib/HourglassMedium";
  import Warning from "phosphor-svelte/lib/Warning";
  import { PhotoAnalysisStore } from "$houdini";
  import { request } from "$lib/graphql.js";

  /**
   * What the server's models can't do yet for what a page shows (`kinds`,
   * `photoAnalysis` kinds): not set up on this server, their model still
   * downloading, still going through the viewer's photos, or unable to read
   * some. Says nothing once they've
   * all been read, so an empty page means there's nothing to find.
   * `unavailable` says none of `kinds` can run here; with `quiet`, the page
   * says so itself and the note leaves it out.
   */
  let { kinds, unavailable = $bindable(false), quiet = false } = $props();

  const NAMES = { SEMANTIC: "Searching by what’s in a photo", FACES: "Finding faces", PETS: "Finding pets", TEXT: "Reading text", LABELS: "Labelling photos", PLACES: "Naming places", DUPLICATES: "Finding duplicates" };

  let rows = $state(null);
  $effect(() => {
    request(new PhotoAnalysisStore())
      .then((data) => (rows = data.photoAnalysis))
      .catch(() => (rows = null));
  });
  let shown = $derived((rows ?? []).filter((row) => kinds.includes(row.kind)));
  let missing = $derived(shown.filter((row) => !row.available && !row.downloading));
  let fetching = $derived(shown.filter((row) => !row.available && row.downloading));
  let running = $derived(shown.filter((row) => row.available));
  $effect(() => { unavailable = shown.length > 0 && !running.length && !fetching.length; });
  let saying = $derived(quiet && unavailable ? [] : missing);
  let pending = $derived(Math.max(0, ...running.map((row) => row.pending)));
  let total = $derived(Math.max(0, ...running.map((row) => row.analysed + row.failed + row.pending)));
  let failed = $derived(Math.max(0, ...running.map((row) => row.failed)));
  const list = (names) => {
    const [first, ...rest] = names.map((name, i) => (i ? name.toLowerCase() : name));
    return rest.length ? `${[first, ...rest.slice(0, -1)].join(", ")} and ${rest.at(-1)}` : first;
  };
  const count = (n) => n.toLocaleString();
</script>

{#if saying.length || fetching.length || pending || failed}
  <div class="note" role="status">
    {#if fetching.length}
      <p><DownloadSimple size={16} /><span>{list(fetching.map((row) => NAMES[row.kind]))} {fetching.length === 1 ? "is" : "are"} getting ready: the server is downloading {fetching.length === 1 ? "its model" : "their models"}. Your photos are gone through once {fetching.length === 1 ? "it’s" : "they’re"} here.</span></p>
    {/if}
    {#if saying.length}
      <p><Warning size={16} /><span>{list(saying.map((row) => NAMES[row.kind]))} {saying.length === 1 ? "isn’t" : "aren’t"} set up on this server: {saying.length === 1 ? "its model isn’t" : "their models aren’t"} installed. An administrator can see what’s missing under Administration → Photos.</span></p>
    {/if}
    {#if pending}
      <p><Hourglass size={16} /><span>Still going through your photos: {count(total - pending)} of {count(total)} read. More turns up as it goes.</span></p>
      <span class="meter" aria-hidden="true"><span style:width="{total ? ((total - pending) / total) * 100 : 0}%"></span></span>
    {/if}
    {#if failed}
      <p><Warning size={16} /><span>{count(failed)} {failed === 1 ? "photo couldn’t" : "photos couldn’t"} be read, so {failed === 1 ? "it’s" : "they’re"} left out.</span></p>
    {/if}
  </div>
{/if}

<style>
  .note { display: grid; gap: 8px; max-width: 640px; margin: 0 0 18px; padding: 12px 14px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); color: var(--text-2); font-size: 0.88rem; line-height: 1.45; }
  p { display: flex; gap: 8px; align-items: flex-start; }
  p :global(svg) { flex: none; margin-top: 2px; color: var(--text-3); }
  .meter { display: block; height: 4px; border-radius: 4px; background: var(--surface-2); overflow: hidden; }
  .meter span { display: block; height: 100%; background: var(--accent); transition: width var(--t) var(--ease-out); }
</style>
