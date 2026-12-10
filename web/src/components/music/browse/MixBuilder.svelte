<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The mix builder (DESIGN.md Music): artists, albums and tracks picked as
     seeds, shown as chips with their art, played as a station that blends
     them with what sounds like them. Preview makes the station and lists its
     first tracks; Play plays that same queue, which stays in Pick up where you
     left off like any station; a station can be downloaded for hours, as from
     Now playing. Seeds come from the search here or "Add to mix" in the
     shared menu, and stay for the tab. "Keep it to" holds the blend to one
     mood, genre, style or decade the library's tracks carry. -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import Eye from "phosphor-svelte/lib/Eye";
  import IntersectThree from "phosphor-svelte/lib/IntersectThree";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import Play from "phosphor-svelte/lib/Play";
  import Plus from "phosphor-svelte/lib/Plus";
  import { MusicRadioChoicesStore, MusicSeedSearchStore } from "$houdini";
  import { fetchQuery, request } from "$lib/graphql.js";
  import { sized } from "$lib/images.js";
  import { coverOf } from "$lib/music/covers.svelte.js";
  import { addToMix, clearMix, dropPreview, MAX_SEEDS, mix, mixInput, playMix, previewMix, removeSeed, seedKey } from "$lib/music/mix.svelte.js";
  import { mixNarrowings, mixValue, radioChoicesFromFacets } from "$music/browse";
  import { canKeep } from "$lib/music/offline/actions.svelte.js";
  import { offline, STATION_HOURS } from "$lib/music/offline/offline.svelte.js";
  import { MediaQuery } from "svelte/reactivity";
  import Chip from "$components/ui/Chip.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";
  import Select from "$components/ui/Select.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";
  import Cover from "./Cover.svelte";
  import TrackList from "./TrackList.svelte";

  const phone = new MediaQuery("max-width: 759px");
  const KIND = { ARTIST: "Artist", ALBUM: "Album", TRACK: "Track" };

  let text = $state("");
  let results = $state([]);
  let searching = $state(false);
  let playing = $state(false);
  let timer;
  $effect(() => {
    const query = text.trim();
    clearTimeout(timer);
    if (query.length < 2) { results = []; return; }
    timer = setTimeout(async () => {
      searching = true;
      try {
        const data = await request(new MusicSeedSearchStore(), { text: query });
        if (text.trim() === query) results = data.search.edges.map((edge) => edge.node.work).filter(Boolean);
      } catch { results = []; } finally { searching = false; }
    }, 220);
  });

  // What a mix can keep to: the moods, genres, styles and decades the library's tracks carry.
  const choices = new MusicRadioChoicesStore();
  $effect(() => { if (mix.open) fetchQuery(choices); });
  let narrowings = $derived(mixNarrowings(radioChoicesFromFacets($choices.data?.workFacets ?? [])));
  let keepTo = $derived([
    { value: "", label: "Anything" },
    ...narrowings.flatMap((group) => group.items.map((item) => ({ value: mixValue(item), label: item.label, group: group.title }))),
  ]);
  function keep(value) {
    mix.narrow = narrowings.flatMap((group) => group.items).find((item) => mixValue(item) === value) ?? null;
  }

  let picked = $derived(new Set(mix.seeds.map((seed) => seed.id)));
  let full = $derived(mix.seeds.length >= MAX_SEEDS);
  let current = $derived(mix.preview && mix.preview.seeds === seedKey());
  // A preview of other seeds is stale: it goes as soon as they change.
  $effect(() => { if (mix.preview && !current) void dropPreview(); });

  const lineOf = (work) => [KIND[work.kind], work.musicTrack?.artistCredit ?? work.musicAlbum?.artistCredit].filter(Boolean).join(" · ");
  function toggle(work) {
    if (picked.has(work.id)) removeSeed(work.id);
    else addToMix(work);
  }

  async function play() {
    if (playing) return;
    playing = true;
    try { if (await playMix()) mix.open = false; } finally { playing = false; }
  }

  function close() {
    text = "";
    // A preview nobody played isn't kept.
    void dropPreview();
  }
</script>

<Dialog bind:open={mix.open} title="Mix builder" description="Pick artists, albums and tracks. The mix blends them with what sounds like them, and keeps going." width={640} variant={phone.current ? "bottom" : "center"} onclose={close}>
  <div class="builder">
    <div class="seeds" aria-label="In this mix">
      {#each mix.seeds as seed (seed.id)}
        {@const art = coverOf(seed)}
        <Chip size="regular" label={seed.title} fullLabel={`${seed.title}${seed.line ? `, ${seed.line}` : ""}`} onremove={() => removeSeed(seed.id)}>
          {#snippet leading()}<span class="seed-art" class:round={seed.kind === "ARTIST"}>{#if art}<img src={sized(art, 48)} alt="" />{:else}<IntersectThree size={12} />{/if}</span>{/snippet}
        </Chip>
      {:else}
        <p class="empty">Nothing yet: search below, or choose Add to mix from any album, artist or track’s menu.</p>
      {/each}
    </div>

    {#if narrowings.length}
      <div class="keep">
        <span aria-hidden="true">Keep it to</span>
        <div class="keep-pick"><Select pill value={mixValue(mix.narrow) ?? ""} items={keepTo} label="Keep the mix to a mood, genre, style or decade" onchange={keep} /></div>
      </div>
    {/if}

    <label class="search">
      <MagnifyingGlass size={17} />
      <span class="sr-only">Find an artist, album or track</span>
      <input type="search" bind:value={text} placeholder={full ? `A mix takes up to ${MAX_SEEDS}` : "Find an artist, album or track…"} autocomplete="off" disabled={full} />
      {#if searching}<span class="spinner sm"></span>{/if}
      <VoiceButton bind:value={text} label="Find an artist, album or track" />
    </label>
    {#if results.length || text.trim().length >= 2}
      <div class="results" aria-label="Found">
        {#each results as work (work.id)}
          {@const on = picked.has(work.id)}
          <button class="result" class:on aria-pressed={on} disabled={!on && full} onclick={() => toggle(work)}>
            <span class="thumb" class:round={work.kind === "ARTIST"}><Cover {work} width={40} /></span>
            <span class="what"><strong>{work.title}</strong><small>{lineOf(work)}</small></span>
            <span class="add" aria-hidden="true">{#if on}<Check size={16} weight="bold" />{:else}<Plus size={16} weight="bold" />{/if}</span>
          </button>
        {:else}
          {#if !searching}<p class="none">No artists, albums or tracks by that name.</p>{/if}
        {/each}
      </div>
    {/if}

    {#if current}
      <section class="preview" aria-label="Preview">
        <h3><span class="eyebrow">Preview</span>{mix.preview.title}</h3>
        {#if mix.preview.tracks.length}
          <TrackList tracks={mix.preview.tracks} art artists label="The mix’s first tracks" onplay={play} />
        {:else}
          <p class="none">Nothing sounds like this yet. Sonic analysis may still be running.</p>
        {/if}
      </section>
    {/if}
  </div>

  {#snippet footer()}
    {#if mix.seeds.length}<button class="btn ghost" onclick={clearMix}>Clear</button>{/if}
    <span class="spacer"></span>
    {#if canKeep() && mix.seeds.length}
      <Menu width={220}>
        {#snippet trigger(props)}<button {...props} class="btn outline" aria-label="Download this mix"><DownloadSimple size={17} /><span class="wide">Download</span></button>{/snippet}
        {#each STATION_HOURS as hours (hours)}
          <MenuItem onSelect={() => offline.keepStation(mixInput(), mix.preview?.title ?? "Mix", hours)}>{hours === 1 ? "An hour" : `${hours} hours`} of this mix</MenuItem>
        {/each}
      </Menu>
    {/if}
    <button class="btn outline" disabled={!mix.seeds.length || mix.previewing || !!current} onclick={previewMix}>{#if mix.previewing}<span class="spinner sm"></span>{:else}<Eye size={17} />{/if}Preview</button>
    <button class="btn primary" disabled={!mix.seeds.length || playing} onclick={play}>{#if playing}<span class="spinner sm"></span>{:else}<Play size={17} weight="fill" />{/if}Play mix</button>
  {/snippet}
</Dialog>

<style>
  .builder { display: grid; gap: 14px; min-width: 0; }
  .seeds { display: flex; flex-wrap: wrap; gap: 8px; min-height: 30px; align-items: center; }
  /* A seed's art in the chip's icon place, at the chip's line height so the chip keeps its size. */
  .seed-art { display: grid; place-items: center; flex: none; width: 18px; height: 18px; margin-left: -4px; border-radius: 4px; overflow: hidden; background: var(--surface-3); color: var(--text-3); }
  .seed-art.round { border-radius: 50%; }
  .seed-art img { width: 100%; height: 100%; object-fit: cover; }
  .empty { color: var(--text-3); font-size: 0.88rem; }
  .keep { display: flex; align-items: center; gap: 12px; color: var(--text-2); font-size: 0.88rem; font-weight: 600; }
  .keep-pick { min-width: 0; width: min(240px, 100%); }
  .search { display: flex; align-items: center; gap: 10px; height: 44px; padding: 0 6px 0 14px; border-radius: var(--r); background: var(--surface-2); border: 1px solid var(--line); color: var(--text-3); transition: border-color var(--t); }
  .search:focus-within { border-color: var(--line-strong); }
  .search input { flex: 1; min-width: 0; height: 100%; background: none; border: 0; color: var(--text); font-size: 0.94rem; outline: none; }
  .results { display: grid; max-height: 280px; overflow-y: auto; margin-top: -6px; }
  .result { display: grid; grid-template-columns: 40px minmax(0, 1fr) 32px; align-items: center; gap: 12px; padding: 6px 8px; border-radius: var(--r-s); text-align: left; transition: background var(--t), transform var(--t-release) var(--ease-spring); }
  .result:hover:not(:disabled), .result:focus-visible { background: var(--surface-2); outline: none; }
  .result:active:not(:disabled) { transform: scale(var(--press)); transition-duration: var(--t), var(--t-press); }
  .result:disabled { opacity: 0.45; }
  .thumb { display: block; width: 40px; }
  .thumb :global(.art) { border-radius: var(--r-xs); }
  .thumb.round :global(.art) { border-radius: 50%; }
  .what { display: grid; min-width: 0; }
  .what strong { font-size: 0.92rem; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .what small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .add { display: grid; place-items: center; width: 32px; height: 32px; border-radius: 50%; color: var(--text-2); background: var(--surface-2); transition: background var(--t), color var(--t), transform var(--t-release) var(--ease-spring); }
  .on .add { background: var(--accent); color: var(--accent-ink); transform: scale(1.06); }
  .none { padding: 10px 8px; color: var(--text-3); font-size: 0.88rem; }
  .preview { display: grid; gap: 6px; border-top: 1px solid var(--line); padding-top: 12px; }
  .preview h3 { display: grid; gap: 2px; font-size: 1rem; font-weight: 650; padding: 0 12px; }
  .spacer { flex: 1; }
  @media (max-width: 479px) { .wide { display: none; } }
</style>
