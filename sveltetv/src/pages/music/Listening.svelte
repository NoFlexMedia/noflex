<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  // The period last looked at, so Back from an artist returns to it.
  let kept: string | null = null;
</script>

<script lang="ts">
  import { Column, Row } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { LISTENING_PERIODS, listenedTime, listeningSeries, listensLabel, type ListeningPeriod } from "$music/stats";
  import { MY_LISTENING } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import { coverOf, music, playMusic, readAlbumCovers, startRadio } from "$lib/music/engine.svelte.js";
  import type { Work } from "$lib/types.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import WorkRail from "$components/WorkRail.svelte";
  import TrackRow, { ROW_HEIGHT } from "$components/music/TrackRow.svelte";
  import { color, GUTTER, PAGE_WIDTH, PAGE_X, radius, SCREEN, type, weight } from "$theme";

  /**
   * Your listening (DESIGN.md Music), ten feet away: the period on a row of
   * buttons, time listened and listens, a bar a day (a week for a year, a
   * month past one), then the top artists and albums as rails, the top tracks
   * as rows that play the list from there, and the top genres, each OK
   * starting its radio.
   */
  let {}: RouteProps = $props();
  const navigate = useNavigate();
  let period = $state<ListeningPeriod>((kept as ListeningPeriod | null) ?? "LAST_30_DAYS");
  $effect(() => { kept = period; });
  const offset = -new Date().getTimezoneOffset();
  const query = createQuery(MY_LISTENING, () => ({ period, offset }));
  const stats = $derived(query.data()?.myListeningStats);
  const label = $derived(LISTENING_PERIODS.find((each) => each.value === period) ?? LISTENING_PERIODS[1]!);
  const series = $derived(listeningSeries(stats?.days ?? []));
  const artists = $derived((stats?.topArtists ?? []).map((entry) => entry.work as unknown as Work));
  const albums = $derived((stats?.topAlbums ?? []).map((entry) => entry.work as unknown as Work));
  const tracks = $derived(stats?.topTracks ?? []);
  const genres = $derived((stats?.topGenres ?? []).flatMap((entry) => (entry.tag ? [{ ...entry, tag: entry.tag }] : [])));
  $effect(() => { readAlbumCovers(tracks.map((entry) => entry.work)); });

  const CHART_W = PAGE_WIDTH - GUTTER;
  const CHART_H = 260;
  const HEAD = 860;
  const peak = $derived(Math.max(0, ...series.points.map((point) => point.listenedMs)));
  const barGap = $derived(series.points.length > 60 ? 2 : 6);
  const barWidth = $derived(series.points.length ? (CHART_W - barGap * (series.points.length - 1)) / series.points.length : 0);
  /** A bar's start as the axis reads it: "Dec 3", or "Mar 2025" for a month. */
  function axisLabel(start: string): string {
    const at = new Date(start);
    return series.bucket === "MONTH" ? at.toLocaleDateString(undefined, { month: "short", year: "numeric" }) : at.toLocaleDateString(undefined, { month: "short", day: "numeric" });
  }
  /** Three labels under the chart: the first bar, the middle and the last. */
  const ticks = $derived(series.points.length < 2 ? [] : [0, Math.floor((series.points.length - 1) / 2), series.points.length - 1]);

  const tiles = $derived(stats ? [
    { label: "Time listened", value: listenedTime(stats.listenedMs), detail: `over ${label.long}` },
    { label: "Listens", value: stats.listens.toLocaleString(), detail: "tracks heard to the end" },
    ...(artists[0] ? [{ label: "Top artist", value: artists[0].title, detail: listensLabel(stats.topArtists[0]!.listens) }] : []),
    ...(genres[0] ? [{ label: "Top genre", value: genres[0].tag.display, detail: listensLabel(genres[0].listens) }] : []),
  ] : []);
  const TILE_W = (CHART_W - 3 * 24) / 4;
  const open = (work: Work) => navigate(`/works/${work.id}`);
  const playTop = (from?: string) => void playMusic({ works: tracks.map((entry) => entry.work.id) }, { startWorkId: from, key: "listening:top" });
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  <Column id="listening" width={PAGE_WIDTH} height={SCREEN.height} scroll="always" gap={24}>
    <view width={PAGE_WIDTH} height={stats?.listens ? HEAD : 300} forwardFocus={0}>
      <Row id="listening-periods" y={170} width={PAGE_WIDTH} height={64} gap={14} scroll="none" selected={LISTENING_PERIODS.findIndex((each) => each.value === period)}>
        {#each LISTENING_PERIODS as each (each.value)}
          <Button id={`listening-${each.value}`} label={each.label} primary={each.value === period} autofocus={each.value === period}
            announce={`${each.label}, ${each.long}`} onPress={() => { period = each.value; }} />
        {/each}
      </Row>
      <!-- After the row, so the wrapper's focus goes to the row. -->
      <text y={44} fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3} skipFocus>MUSIC</text>
      <text y={80} fontSize={type.heading} fontWeight={weight.bold} skipFocus>Your listening</text>
      {#if stats?.listens}
        {#each tiles as tile, index (tile.label)}
          <view x={index * (TILE_W + 24)} y={274} width={TILE_W} height={150} borderRadius={radius.m} color={color.surface} skipFocus>
            <text x={24} y={20} fontSize={22} fontWeight={weight.semibold} color={color.text3}>{tile.label}</text>
            <ScriptText x={24} y={54} width={TILE_W - 48} text={tile.value} fontSize={type.title} fontWeight={weight.bold} />
            <text x={24} y={108} width={TILE_W - 48} contain="width" maxLines={1} fontSize={22} color={color.text3}>{tile.detail}</text>
          </view>
        {/each}
        <text y={460} fontSize={type.body} fontWeight={weight.semibold} color={color.text2} skipFocus>
          {`Time listened per ${series.bucket.toLowerCase()}${peak ? ` · most ${listenedTime(peak)}` : ""}`}
        </text>
        <view y={520} width={CHART_W} height={CHART_H} skipFocus>
          <view y={CHART_H - 2} width={CHART_W} height={2} color={color.lineStrong} />
          {#each series.points as point, index (point.start)}
            {@const height = peak ? Math.max(4, (point.listenedMs / peak) * (CHART_H - 8)) : 4}
            <view x={index * (barWidth + barGap)} y={CHART_H - height} width={barWidth} height={height}
              borderRadius={Math.min(6, barWidth / 2)} color={point.listenedMs ? color.accent : color.lineStrong} />
          {/each}
        </view>
        {#each ticks as index, at (index)}
          {@const x = index * (barWidth + barGap)}
          <text x={at === 0 ? 0 : at === 2 ? x + barWidth - 220 : x - 110} y={CHART_H + 536} width={220} contain="width" maxLines={1}
            textAlign={at === 0 ? "left" : at === 2 ? "right" : "center"} fontSize={22} color={color.text3} skipFocus>{axisLabel(series.points[index]!.start)}</text>
        {/each}
      {/if}
    </view>
    {#if query.error() && !stats}
      <view width={PAGE_WIDTH} height={440} forwardFocus={0}>
        <CatalogState error title="Your listening is out of reach" detail={query.error()} action={query.refetch} y={0} />
      </view>
    {:else if stats && !stats.listens}
      <!-- Not a CatalogState: that hands focus to the navigation, and the periods must keep it. -->
      <view width={PAGE_WIDTH} height={160} skipFocus>
        <text fontSize={type.title} fontWeight={weight.semibold}>{period === "ALL_TIME" ? "Nothing heard yet" : `Nothing heard in ${label.long}`}</text>
        <text y={64} width={1200} contain="width" maxLines={2} lineHeight={42} fontSize={type.body} color={color.text2}>
          Tracks you listen to the end of show here: how long you listened, and what you played most.
        </text>
      </view>
    {/if}
    {#if stats?.listens}
      {#if artists.length}
        <WorkRail id="listening-artists" title="Top artists" works={artists} round onOpen={open} onMenu={openWorkMenu} />
      {/if}
      {#if albums.length}
        <WorkRail id="listening-albums" title="Top albums" works={albums} square onOpen={open} onMenu={openWorkMenu} />
      {/if}
      {#if tracks.length}
        <view width={PAGE_WIDTH} height={72 + tracks.length * (ROW_HEIGHT + 8)} forwardFocus={0}>
          <Column id="listening-tracks" y={72} width={Math.min(1400, CHART_W)} height={tracks.length * (ROW_HEIGHT + 8)} gap={8} scroll="none">
            {#each tracks as entry, index (entry.work.id)}
              <TrackRow id={`listening-track-${entry.work.id}`} track={entry.work as never} width={Math.min(1400, CHART_W)} number={index + 1}
                art={coverOf(entry.work as never)} detail={listensLabel(entry.listens)}
                current={music.current?.track?.id === entry.work.id} playing={music.playing}
                onPlay={() => playTop(entry.work.id)} onMenu={() => openWorkMenu(entry.work as unknown as Work)} />
            {/each}
          </Column>
          <!-- After the list, so the wrapper's focus goes to the rows. -->
          <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold} skipFocus>Top tracks</text>
        </view>
      {/if}
      {#if genres.length}
        <view width={PAGE_WIDTH} height={72 + 64} forwardFocus={0}>
          <Row id="listening-genres" y={72} width={CHART_W} height={64} gap={14} scroll="auto">
            {#each genres as entry (entry.tag.id)}
              <Button id={`listening-genre-${entry.tag.id}`} label={`${entry.tag.display}  ·  ${listensLabel(entry.listens)}`} icon="radio"
                announce={`${entry.tag.display} radio, ${listensLabel(entry.listens)}`} onPress={() => void startRadio({ kind: "GENRE", value: entry.tag.slug })} />
            {/each}
          </Row>
          <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold} skipFocus>Top genres</text>
        </view>
      {/if}
    {/if}
    <view width={PAGE_WIDTH} height={200} skipFocus />
  </Column>
</view>
