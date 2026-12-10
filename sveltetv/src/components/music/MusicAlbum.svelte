<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { getContext } from "svelte";
  import { Column, Row } from "svelte-tv-native";
  import { useLocation, useNavigate } from "svelte-tv-native/primitives/router";
  import { runtime } from "$format";
  import { formatLabel, sourceFormat } from "$music/delivery";
  import { albumTypeLabel, discs, featured } from "$music/browse";
  import { MUSIC_ALBUM_PAGE, MUSIC_ALBUM_TRACKS, MUSIC_TRACK_FORMAT, TRACK_EDITIONS } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import { pickImage, sized } from "$lib/images.js";
  import { radioFrom, shuffle } from "$lib/music/actions.js";
  import { music, playMusic } from "$lib/music/engine.svelte.js";
  import type { Work } from "$lib/types.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import Button from "$components/Button.svelte";
  import Chip from "$components/Chip.svelte";
  import Icon from "$components/Icon.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import SkeletonPulse from "$components/SkeletonPulse.svelte";
  import { CATALOG_SCENE, type CatalogScene } from "$components/catalogScene.js";
  import { chip, color, PAGE_WIDTH, PAGE_X, radius, SCREEN, type, weight } from "$theme";
  import WorkRail from "$components/WorkRail.svelte";
  import AboutText, { aboutHeight } from "./AboutText.svelte";
  import TrackRow from "./TrackRow.svelte";

  /**
   * An album's page (DESIGN.md Music): its art and the art-tinted ambient,
   * then title, the album artist, year, type when it isn't an album, and the
   * format as a badge; Play and Shuffle first. Its tracks list beside it, by
   * disc under a "Disc 2" heading only when there's more than one, the
   * playing one with a live equalizer in place of its number.
   */
  let { work, focusTrack }: { work: Work; focusTrack?: string } = $props();
  const navigate = useNavigate();
  const location = useLocation();
  const scene = getContext<CatalogScene | undefined>(CATALOG_SCENE);
  const COVER = 440;
  const LEFT = 520;
  const LIST_X = LEFT + 56;
  const LIST_WIDTH = PAGE_WIDTH - LIST_X - 64;
  const TOP = 120;

  const page = createQuery(MUSIC_ALBUM_PAGE, () => ({ id: work.id }));
  const detail = $derived(page.data()?.work?.id === work.id ? page.data()?.work : undefined);
  const album = $derived(detail?.musicAlbum ?? work.musicAlbum);

  // Every track, a page at a time: an album is listed whole.
  let tracks = $state.raw<Work[]>([]);
  let loaded = $state(false);
  $effect(() => {
    const id = work.id;
    let stale = false;
    void (async () => {
      const all: Work[] = [];
      let after: string | null = null;
      do {
        const found: any = await request(MUSIC_ALBUM_TRACKS, { id, after });
        all.push(...found.works.nodes);
        after = found.works.pageInfo.hasNextPage ? found.works.pageInfo.endCursor : null;
      } while (after && !stale);
      if (!stale) { tracks = all; loaded = true; }
    })().catch(() => { if (!stale) loaded = true; });
    return () => { stale = true; };
  });

  const groups = $derived(discs(tracks));
  const total = $derived(tracks.reduce((sum, track) => sum + (track.runtimeMs ?? 0), 0));
  const typeLabel = $derived(albumTypeLabel(album?.albumType));
  const facts = $derived([work.year, typeLabel, tracks.length ? `${tracks.length} ${tracks.length === 1 ? "track" : "tracks"}` : null, runtime(total)].filter(Boolean).join("  ·  "));
  const genres = $derived((detail?.tags ?? []).map((tag) => tag.display).slice(0, 3).join(", "));
  const cover = $derived(pickImage(work.images, "poster"));
  const busy = $derived(music.preparing === work.id);
  const playingHere = $derived(music.current?.track?.parentId === work.id);

  // The ambient takes the cover's colour.
  $effect(() => {
    const route = location();
    if (route.pathname === `/works/${work.id}`) scene?.backdrop(route.key, cover);
  });

  // The format, as its first track's file has it: `FLAC 24/96`, `MP3 320`.
  let format = $state<string | null>(null);
  const firstTrack = $derived(tracks[0]?.id);
  $effect(() => {
    format = null;
    const id = firstTrack;
    if (!id) return;
    let stale = false;
    void (async () => {
      const edition = (await request(TRACK_EDITIONS, { work: id })).editions[0];
      if (!edition) return;
      const files = await request(MUSIC_TRACK_FORMAT, { edition: edition.id });
      const probe = files.mediaFiles[0]?.probe as any;
      const audio = probe?.audio?.[0];
      if (!audio || stale) return;
      format = formatLabel(sourceFormat({ codec: audio.codec, sampleRate: audio.sample_rate, bitDepth: audio.bit_depth, bitrateBps: audio.bit_rate ?? probe.format_bit_rate }));
    })().catch(() => {});
    return () => { stale = true; };
  });

  const playFrom = (track: Work) => void playMusic({ album: work.id }, { startWorkId: track.id, key: track.id });
  const credit = (track: Work) => {
    const guests = featured(track as never).map((artist) => artist.title);
    return guests.length ? `feat. ${guests.join(", ")}` : album?.compilation ? track.musicTrack?.artistCredit ?? "" : "";
  };
  const discHeading = 64;
  // Its description, where it was released and by whom, and what sounds like it, after the tracks.
  const about = $derived(detail?.overview?.trim() ?? "");
  const release = $derived([album?.originalYear && album.originalYear !== work.year ? `First released ${album.originalYear}` : null, detail?.musicAlbum?.label, detail?.musicAlbum?.catalogNumber].filter(Boolean).join("  ·  "));
  const similar = $derived((detail?.similar ?? []) as unknown as Work[]);
  const editions = $derived((detail?.musicAlbum?.otherEditions ?? []) as unknown as Work[]);
  const focusIndex = $derived(Math.max(0, tracks.findIndex((track) => track.id === focusTrack)));
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  <Row width={PAGE_WIDTH} height={SCREEN.height} scroll="none" selected={focusTrack ? 1 : 0}>
    <view width={LEFT} height={SCREEN.height} forwardFocus={0}>
      <view y={TOP} width={COVER} height={COVER} borderRadius={radius.l} color={color.surface2} skipFocus>
        {#if cover}
          <view width={COVER} height={COVER} borderRadius={radius.l} src={sized(cover, COVER, COVER)} />
        {:else}
          <Icon name="music-notes" size={120} x={(COVER - 120) / 2} y={(COVER - 120) / 2} color={color.text3} />
        {/if}
      </view>
      <ScriptText y={TOP + COVER + 32} width={LEFT - 40} text={work.title} alternatives={[work.originalTitle]} maxLines={2}
        lineHeight={56} fontSize={48} fontWeight={weight.bold} />
      <view y={TOP + COVER + 156} width={LEFT - 40} height={chip.regular.line + 2 * chip.regular.insetY} display="flex" gap={10} skipFocus>
        {#if typeLabel}<Chip label={typeLabel} size="regular" />{/if}
        {#if format}<Chip label={format} size="regular" look="outline" />{/if}
      </view>
      <text y={TOP + COVER + 210} width={LEFT - 40} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>{facts}</text>
      {#if genres}
        <text y={TOP + COVER + 250} width={LEFT - 40} contain="width" maxLines={1} fontSize={type.caption} color={color.text3}>{genres}</text>
      {/if}
      <Column x={-8} y={TOP + COVER + 300} width={LEFT} height={340} gap={12} scroll="none">
        <view width={LEFT} height={64} forwardFocus={0}>
          <Row width={LEFT} height={64} gap={12} scroll="none">
            <Button id="album-play" label={busy ? "Starting…" : "Play"} icon="play" primary autofocus={!focusTrack}
              onPress={() => void playMusic({ album: work.id }, { key: work.id })} />
            <Button id="album-shuffle" label="Shuffle" icon="shuffle" onPress={() => void shuffle(work)} />
          </Row>
        </view>
        <view width={LEFT} height={64} forwardFocus={0}>
          <Row width={LEFT} height={64} gap={12} scroll="none">
            <Button id="album-radio" label="Radio" icon="broadcast" quiet onPress={() => void radioFrom(work)} />
            {#if work.parentId}
              <Button id="album-artist" label={album?.artistCredit || "Artist"} icon="user" quiet width={Math.min(300, LEFT - 200)}
                onPress={() => navigate(`/works/${work.parentId}`)} />
            {/if}
            <Button id="album-more" label="More" icon="dots-three" iconOnly quiet onPress={() => openWorkMenu(work)} />
          </Row>
        </view>
      </Column>
    </view>
    <view width={LIST_WIDTH + 56} height={SCREEN.height} forwardFocus={0}>
      <view x={-28} y={TOP - 28} width={LIST_WIDTH + 84} height={SCREEN.height - TOP} clipping forwardFocus={0}>
        {#if !loaded}
          <SkeletonPulse>
            {#each Array(8) as _, index (index)}
              <view x={28} y={28 + index * 104} width={LIST_WIDTH} height={96} borderRadius={radius.m} color={color.surface2} />
            {/each}
          </SkeletonPulse>
        {:else if !tracks.length}
          <text x={28} y={40} fontSize={type.body} color={color.text2}>This album has no tracks on disk.</text>
        {:else}
          <Column id="album-tracks" x={28} y={28} width={LIST_WIDTH} height={SCREEN.height - TOP - 56} gap={8} scroll="auto" selected={focusIndex}>
            {#each groups as group (group.disc)}
              {#each group.tracks as track, index (track.id)}
                {@const heading = groups.length > 1 && index === 0}
                <view width={LIST_WIDTH} height={96 + (heading ? discHeading : 0)} forwardFocus={0}>
                  <view y={heading ? discHeading : 0} width={LIST_WIDTH} height={96} forwardFocus={0}>
                    <TrackRow id={`album-track-${track.id}`} {track} width={LIST_WIDTH} number={track.indexNumber ?? index + 1}
                      detail={credit(track)} current={playingHere && music.current?.track?.id === track.id} playing={music.playing}
                      autofocus={track.id === focusTrack} onPlay={() => playFrom(track)} onMenu={() => openWorkMenu(track)} />
                  </view>
                  <!-- After the row, so the wrapper's focus goes to the row. -->
                  {#if heading}
                    <text y={12} height={discHeading - 12} lineHeight={discHeading - 12} fontSize={type.caption} fontWeight={weight.semibold} color={color.text2} skipFocus>{`Disc ${group.disc}`}</text>
                  {/if}
                </view>
              {/each}
            {/each}
            {#if about || release}
              <view width={LIST_WIDTH} height={aboutHeight(about, release) + 32} forwardFocus={0}>
                <view y={32} width={LIST_WIDTH} height={aboutHeight(about, release)} forwardFocus={0}>
                  <AboutText id="album-about" text={about} detail={release} source={detail?.overviewSource} title={work.title} width={LIST_WIDTH} />
                </view>
              </view>
            {/if}
            {#if editions.length}
              <WorkRail id="album-editions" title="Other versions" works={editions} square width={LIST_WIDTH}
                onOpen={(target: Work) => navigate(`/works/${target.id}`)} onMenu={openWorkMenu} />
            {/if}
            {#if similar.length}
              <WorkRail id="album-similar" title="More like this" works={similar} square width={LIST_WIDTH}
                onOpen={(target: Work) => navigate(`/works/${target.id}`)} onMenu={openWorkMenu} />
            {/if}
          </Column>
        {/if}
      </view>
    </view>
  </Row>
</view>
