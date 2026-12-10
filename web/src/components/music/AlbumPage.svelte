<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DotsThree from "phosphor-svelte/lib/DotsThree";
  import Play from "phosphor-svelte/lib/Play";
  import Shuffle from "phosphor-svelte/lib/Shuffle";
  import { MusicAlbumPageStore, MusicAlbumTracksStore, MusicTrackFormatStore, TrackEditionsStore } from "$houdini";
  import { runtime } from "$format";
  import { failure, fetchQuery, nextPage, refetch, request } from "$lib/graphql.js";
  import { ambientColor, pickImage } from "$lib/images.js";
  import { formatLabel, sourceFormat } from "$music/delivery";
  import { music, playMusic } from "$lib/music/player.svelte.js";
  import { albumTypeLabel, labelHref } from "$music/browse";
  import { ambient } from "$lib/ui.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import State from "$components/State.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import Cover from "./browse/Cover.svelte";
  import MusicRail from "./browse/MusicRail.svelte";
  import TrackList from "./browse/TrackList.svelte";
  import About from "./About.svelte";
  import DownloadButton from "./offline/DownloadButton.svelte";
  import TrackSkeleton from "$components/music/browse/TrackSkeleton.svelte";

  /** An album's page (DESIGN.md Music). `work` is the title page's `WorkFull`. */
  let { work } = $props();

  const store = new MusicAlbumPageStore();
  $effect(() => { fetchQuery(store, { id: work.id }); });
  let data = $derived($store.data?.work?.id === work.id ? $store.data : null);
  let album = $derived(data?.work?.musicAlbum);

  // Every track, read a page at a time: an album is listed whole.
  const trackStore = new MusicAlbumTracksStore();
  $effect(() => { fetchQuery(trackStore, { id: work.id }); });
  let tracksHere = $derived($trackStore.variables?.id === work.id);
  let tracks = $derived(tracksHere ? $trackStore.data?.works.edges.map((edge) => edge.node) ?? [] : []);
  $effect(() => { if (tracksHere && $trackStore.pageInfo.hasNextPage && !$trackStore.fetching) nextPage(trackStore).catch(() => {}); });
  let tracksLoaded = $derived(tracksHere && !!$trackStore.data);
  let similar = $derived(data?.work?.similar ?? []);
  let editions = $derived(album?.otherEditions ?? []);
  let genres = $derived((data?.work?.tags ?? []).map((tag) => tag.display));
  let total = $derived(tracks.reduce((sum, track) => sum + (track.runtimeMs ?? 0), 0));
  let type = $derived(albumTypeLabel(album?.albumType));
  let facts = $derived([work.year, type, tracks.length ? `${tracks.length} ${tracks.length === 1 ? "track" : "tracks"}` : null, runtime(total)].filter(Boolean));
  let busy = $derived(music.preparing === work.id);
  let firstReleased = $derived(album?.originalYear && album.originalYear !== work.year ? `First released ${album.originalYear}` : null);

  // The format, as its first track's file has it: `FLAC 24/96`, `MP3 320`.
  let format = $state(null);
  let firstTrack = $derived(tracks[0]?.id);
  $effect(() => {
    format = null;
    if (!firstTrack) return;
    let stale = false;
    (async () => {
      const editions = await request(new TrackEditionsStore(), { work: firstTrack });
      const edition = editions.editions[0];
      if (!edition) return;
      const files = await request(new MusicTrackFormatStore(), { edition: edition.id });
      const probe = files.mediaFiles[0]?.probe;
      const audio = probe?.audio?.[0];
      if (!audio || stale) return;
      format = formatLabel(sourceFormat({ codec: audio.codec, sampleRate: audio.sample_rate, bitDepth: audio.bit_depth, bitrateBps: audio.bit_rate ?? probe.format_bit_rate }));
    })().catch(() => {});
    return () => { stale = true; };
  });

  let cover = $derived(pickImage(work.images, "photo"));
  $effect(() => {
    if (!cover) { ambient.color = null; return; }
    let stale = false;
    ambientColor(cover).then((color) => { if (!stale) ambient.color = color; });
    return () => { stale = true; ambient.color = null; };
  });

  let menuButton = $state();
  const menu = () => openWorkMenu({ work, heading: work.title, line: album?.artistCredit ?? "", key: null, card: null, anchor: menuButton, returnTo: menuButton, sheet: false });
</script>

<div class="page album">
  <header class="head">
    <div class="cover" data-morph="title"><Cover {work} width={320} eager round={false} /></div>
    <div class="info">
      <p class="eyebrow">{type ?? "Album"}</p>
      <h1>{work.title}</h1>
      <p class="byline">
        {#if album?.artistCredit && work.parentId}<a href="/works/{work.parentId}">{album.artistCredit}</a>{:else if album?.artistCredit}{album.artistCredit}{/if}
      </p>
      <p class="facts">{facts.join(" · ")}{#if format}<Chip label={format} shape="square" look="outline" class="format" />{/if}</p>
      {#if genres.length}<p class="genres">{genres.join(" · ")}</p>{/if}
      <div class="actions">
        <button class="btn primary lg" disabled={!tracks.length || busy} onclick={() => playMusic({ album: work.id })}>{#if busy}<span class="spinner sm"></span>{:else}<Play size={19} weight="fill" />{/if}Play</button>
        <button class="btn lg" disabled={!tracks.length || busy} onclick={() => playMusic({ album: work.id }, { shuffle: true })}><Shuffle size={19} />Shuffle</button>
        <DownloadButton {work} />
        <button class="icon-btn glass" bind:this={menuButton} aria-label="More for {work.title}" aria-haspopup="menu" onclick={menu}><DotsThree size={22} weight="bold" /></button>
      </div>
    </div>
  </header>

  {#if work.overview}<div class="about"><About text={work.overview} label="About {work.title}" source={data?.work?.overviewSource} /></div>{/if}

  {#if failure($trackStore) && !tracks.length}
    <State kind="error" title="The tracks didn’t load" message={failure($trackStore)} action={() => refetch(trackStore)} compact />
  {:else if !tracksLoaded}
    <div aria-busy="true"><TrackSkeleton count={8} /></div>
  {:else if !tracks.length}
    <State title="No tracks here" message="This album’s files may have moved. A scan finds them again." compact />
  {:else}
    <TrackList {tracks} numbered onplay={(track) => playMusic({ album: work.id }, { startWorkId: track.id })} label="Tracks on {work.title}" />
    {#if album && (firstReleased || album.label || album.catalogNumber)}
      <p class="release">
        {#each [firstReleased, album.label, album.catalogNumber].filter(Boolean) as part, index (index)}{#if index}{" · "}{/if}{#if part === album.label}<a href={labelHref(part)}>{part}</a>{:else}{part}{/if}{/each}
      </p>
    {/if}
  {/if}

  {#if editions.length}<div class="more"><MusicRail title="Other versions" items={editions} /></div>{/if}
  {#if similar.length}<div class="more"><MusicRail title="Sounds like this" items={similar} /></div>{/if}
</div>

<style>
  .head { display: flex; align-items: flex-end; gap: clamp(20px, 3.4vw, 44px); flex-wrap: wrap; margin-bottom: 32px; }
  .cover { width: clamp(180px, 24vw, 300px); flex: none; border-radius: var(--r-l); box-shadow: 0 40px 80px -30px rgb(0 0 0 / 0.95), 0 0 0 1px rgb(255 255 255 / 0.06); }
  .cover :global(.art) { border-radius: var(--r-l); }
  .info { display: grid; gap: 6px; min-width: 0; flex: 1 1 300px; }
  h1 { font-size: clamp(1.9rem, 4vw, 3.2rem); font-weight: 760; letter-spacing: -0.035em; line-height: 1.05; overflow-wrap: anywhere; text-wrap: balance; }
  .byline { font-size: 1.08rem; font-weight: 600; }
  .byline a:hover { text-decoration: underline; text-underline-offset: 4px; text-decoration-color: var(--text-3); }
  .facts { display: flex; align-items: center; flex-wrap: wrap; gap: 4px 10px; color: var(--text-2); font-size: 0.92rem; }
  .genres { color: var(--text-3); font-size: 0.88rem; }
  .actions { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin-top: 12px; }
  .release { margin-top: 18px; padding: 0 12px; color: var(--text-3); font-size: 0.84rem; }
  .release a:hover { color: var(--text); text-decoration: underline; text-underline-offset: 3px; }
  .more { margin-top: 44px; }
  .about { margin: -8px 0 28px; }
  @media (max-width: 599px) {
    .head { justify-content: center; text-align: center; }
    .info { justify-items: center; }
    .facts, .actions { justify-content: center; }
  }
</style>
