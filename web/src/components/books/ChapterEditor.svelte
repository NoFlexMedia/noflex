<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import ListNumbers from "phosphor-svelte/lib/ListNumbers";
  import Plus from "phosphor-svelte/lib/Plus";
  import X from "phosphor-svelte/lib/X";
  import { SetEditionChaptersStore } from "$houdini";
  import { timecode } from "$format";
  import { audiobook } from "$lib/audiobook.svelte.js";
  import { parseTimecode } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { ask, attempt, toast } from "$lib/ui.svelte.js";

  /** An audiobook edition's chapters, as an administrator sets them by hand. */
  let { edition, work } = $props();

  const SOURCE = { FILE: "Read from the files", PROVIDER: "From a metadata provider", MANUAL: "Set by hand" };
  const asRow = (chapter, index) => ({ key: `${index}:${chapter.positionMs}`, title: chapter.title ?? "", start: timecode(chapter.positionMs) });
  let rows = $state([]);
  let editionId = $derived(edition.id);
  let seeded = "";
  $effect(() => {
    const signature = `${editionId}:${edition.chaptersSource}:${edition.chapters.map((chapter) => `${chapter.positionMs}/${chapter.title}`).join("|")}`;
    if (signature === seeded) return;
    seeded = signature;
    rows = edition.chapters.map(asRow);
  });
  let busy = $state("");
  let runtime = $derived(edition.runtimeMs ?? 0);
  let playingHere = $derived(audiobook.current?.edition.id === edition.id);
  let counter = 0;

  function add() {
    const last = rows.at(-1);
    const after = last ? (parseTimecode(last.start) ?? 0) + 60_000 : 0;
    // A new chapter starts where the book is playing, when it's this recording.
    const at = playingHere ? Math.floor(audiobook.positionMs / 1000) * 1000 : Math.min(after, Math.max(0, runtime - 1000));
    rows.push({ key: `new:${counter++}`, title: "", start: timecode(at) });
    rows.sort((a, b) => (parseTimecode(a.start) ?? 0) - (parseTimecode(b.start) ?? 0));
  }

  async function save(event) {
    event.preventDefault();
    const chapters = [];
    for (const [index, row] of rows.entries()) {
      const positionMs = parseTimecode(row.start);
      if (positionMs == null) return toast(`Check chapter ${index + 1}’s start: a time like 1:05:30`);
      if (runtime && positionMs >= runtime) return toast(`Chapter ${index + 1} starts after the recording ends (${timecode(runtime)})`);
      chapters.push({ positionMs, title: row.title.trim() || null });
    }
    chapters.sort((a, b) => a.positionMs - b.positionMs);
    if (chapters.some((chapter, index) => index && chapter.positionMs === chapters[index - 1].positionMs)) return toast("Two chapters start at the same time");
    busy = "save";
    await attempt(() => request(new SetEditionChaptersStore(), { edition: edition.id, chapters }), "Chapters saved");
    busy = "";
  }

  async function handBack() {
    const answer = await ask({ title: "Hand the chapters back?", message: "Your chapters go, and the files’ or a metadata provider’s take their place when the book is next scanned or matched.", confirmLabel: "Hand back", danger: true });
    if (!answer.confirmed) return;
    busy = "back";
    await attempt(() => request(new SetEditionChaptersStore(), { edition: edition.id, chapters: [] }), "Chapters handed back");
    busy = "";
  }
</script>

<section>
  <h3><ListNumbers size={16} />Chapters</h3>
  <p class="hint">
    Where each chapter of the “{edition.name}” recording starts{#if runtime}, within its {timecode(runtime)}{/if}. {SOURCE[edition.chaptersSource]}{edition.chaptersSource === "MANUAL" ? ": no scan or provider replaces them." : "; saving here keeps yours over theirs."}
  </p>
  <form class="chapters" onsubmit={save}>
    {#each rows as row, index (row.key)}
      <div class="chapter">
        <span class="n tabular">{index + 1}</span>
        <input class="input" bind:value={row.title} placeholder="Chapter {index + 1}" aria-label="Chapter {index + 1} title" />
        <input class="input time" bind:value={row.start} aria-label="Chapter {index + 1} starts at" inputmode="decimal" />
        <button type="button" class="btn ghost sm icon" aria-label="Remove chapter {index + 1}" onclick={() => rows.splice(index, 1)}><X size={15} /></button>
      </div>
    {:else}
      <p class="hint">No chapters. Players offer one per file until there are some.</p>
    {/each}
    <div class="row">
      <button type="button" class="btn ghost sm" onclick={add}><Plus size={15} />{playingHere ? "Add at the playhead" : "Add"}</button>
      <button class="btn primary sm" disabled={!!busy}>{#if busy === "save"}<span class="spinner sm"></span>{/if}Save</button>
      {#if edition.chaptersSource === "MANUAL"}
        <button type="button" class="btn sm ghost" onclick={handBack} disabled={!!busy}>{#if busy === "back"}<span class="spinner sm"></span>{:else}<ArrowsClockwise size={15} />{/if}Use the files’ and providers’</button>
      {/if}
    </div>
  </form>
</section>

<style>
  section { display: grid; gap: 14px; padding: 22px 0; border-top: 1px solid var(--line); }
  h3 { display: flex; align-items: center; gap: 9px; font-size: 0.95rem; }
  h3 :global(svg) { color: var(--text-3); }
  .hint { color: var(--text-3); font-size: 0.86rem; margin-top: -6px; }
  .chapters { display: grid; gap: 8px; }
  .chapter { display: grid; grid-template-columns: 26px minmax(0, 1fr) 108px auto; gap: 8px; align-items: center; }
  .n { color: var(--text-3); font-size: 0.8rem; text-align: right; }
  .time { font-variant-numeric: tabular-nums; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  @media (max-width: 520px) { .chapter { grid-template-columns: 20px minmax(0, 1fr) 86px auto; } }
</style>
