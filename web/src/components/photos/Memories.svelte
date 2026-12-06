<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DotsThreeVertical from "phosphor-svelte/lib/DotsThreeVertical";
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import { DismissPhotoMemoryStore, PhotoMemoriesStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";
  import MemoryStory from "./MemoryStory.svelte";

  /** A row of memories over the timeline, each opening as a story. Nothing shows without any. */
  let memories = $state([]);
  let open = $state(null);

  const pad = (n) => String(n).padStart(2, "0");
  const now = new Date();
  // The viewer's own date: memories are of today where they are.
  const today = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;

  $effect(() => {
    request(new PhotoMemoriesStore(), { today })
      .then((data) => { memories = data.photoMemories; })
      .catch(() => { memories = []; });
  });

  async function hide(memory) {
    const done = await attempt(() => new DismissPhotoMemoryStore().mutate({ id: memory.id }));
    if (!done) return;
    memories = memories.filter((m) => m.id !== memory.id);
    if (open != null && open >= memories.length) open = null;
  }

  function subtitle(memory) {
    const day = (text) => new Date(`${text}T12:00:00Z`);
    if (memory.kind === "ON_THIS_DAY") {
      const [from, to] = [memory.from.slice(0, 4), memory.to.slice(0, 4)];
      return from === to ? from : `${from} – ${to}`;
    }
    const format = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
    return memory.from === memory.to ? format.format(day(memory.from)) : format.formatRange(day(memory.from), day(memory.to));
  }
</script>

{#if memories.length}
  <section class="memories" aria-label="Memories">
    <div class="row">
      {#each memories as memory, index (memory.id)}
        <div class="card fade-up" style:--i={index}>
          <button class="open" type="button" aria-label={`${memory.title}, ${subtitle(memory)}`} onclick={() => (open = index)}>
            {#if memory.cover.thumbhash}<canvas use:thumbhash={memory.cover.thumbhash} aria-hidden="true"></canvas>{/if}
            {#if memory.cover.thumbUrl}<img src={mediaUrl(memory.cover.thumbUrl)} alt="" loading="lazy" draggable="false" />{/if}
            <span class="shade" aria-hidden="true"></span>
            <span class="text"><strong>{memory.title}</strong><span>{subtitle(memory)}</span></span>
          </button>
          <Menu width={210}>
            {#snippet trigger(props)}<button {...props} class="more icon-btn sm" aria-label={`More for ${memory.title}`}><DotsThreeVertical weight="bold" /></button>{/snippet}
            <MenuItem icon={EyeSlash} onSelect={() => hide(memory)}>Hide this memory</MenuItem>
          </Menu>
        </div>
      {/each}
    </div>
  </section>
{/if}

{#if open != null && memories[open]}
  <MemoryStory {memories} start={open} {subtitle} onclose={() => (open = null)} onhide={hide} />
{/if}

<style>
  .memories { margin: 4px 0 18px; }
  /* Clear of the scrubber's years, as the timeline under it is. */
  @media (max-width: 759px) { .memories { margin-right: 28px; } }
  .row { display: flex; flex-wrap: nowrap; gap: 12px; overflow-x: auto; scroll-snap-type: x proximity; padding: 2px 2px 8px; scrollbar-width: none; }
  .row::-webkit-scrollbar { display: none; }
  .card { position: relative; flex: none; width: clamp(128px, 22vw, 176px); aspect-ratio: 3 / 4; scroll-snap-align: start; animation-delay: calc(var(--i) * 60ms); }
  .open { position: absolute; inset: 0; overflow: hidden; border-radius: var(--r-l); background: var(--surface-2); transition: transform var(--t) var(--ease-out), box-shadow var(--t) var(--ease-out); }
  .open:hover { transform: translateY(-3px); box-shadow: var(--shadow-2); }
  .open:active { transform: scale(0.97); }
  .open:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .open canvas, .open img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .open img { transition: transform 600ms var(--ease-out); }
  .open:hover img { transform: scale(1.05); }
  .shade { position: absolute; inset: 0; background: linear-gradient(180deg, transparent 45%, rgb(0 0 0 / 0.72)); }
  .text { position: absolute; left: 12px; right: 12px; bottom: 12px; display: grid; gap: 2px; text-align: left; color: #fff; }
  .text strong { font-size: 0.95rem; line-height: 1.2; }
  .text span { font-size: 0.78rem; opacity: 0.82; }
  .more { position: absolute; top: 6px; right: 6px; color: #fff; background: rgb(0 0 0 / 0.35); opacity: 0; transition: opacity var(--t); }
  .card:hover .more, .more:focus-visible, .more[data-state="open"] { opacity: 1; }
  @media (hover: none) { .more { opacity: 1; } }
</style>
