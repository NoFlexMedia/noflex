<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { untrack } from "svelte";
  import { VirtualColumn } from "svelte-tv-native";
  import { coverOf, music, playWork, readAlbumCovers } from "$lib/music/engine.svelte.js";
  import type { Work } from "$lib/types.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import CatalogState from "$components/CatalogState.svelte";
  import TrackRow, { ROW_HEIGHT } from "$components/music/TrackRow.svelte";
  import SkeletonPulse from "$components/SkeletonPulse.svelte";
  import { color, PAGE_WIDTH, radius, SCREEN } from "$theme";

  /** Tracks a page at a time, as rows: a track plays within its album, from that track. */
  let { loadPage, width = Math.min(1600, PAGE_WIDTH - 64), height = SCREEN.height - 240, emptyTitle = "No tracks yet", onPlay }: {
    loadPage: (after: string | null) => Promise<{ works: { nodes: readonly unknown[]; pageInfo: { hasNextPage: boolean; endCursor: string | null } } }>;
    width?: number; height?: number; emptyTitle?: string; onPlay?: (track: Work, index: number, all: Work[]) => void;
  } = $props();
  const GAP = 8;
  let tracks = $state.raw<Work[]>([]);
  let cursor: string | null = null;
  let more = true;
  let busy = false;
  let loaded = $state(false);
  let error = $state("");

  async function load() {
    if (busy || !more) return;
    busy = true;
    try {
      const page = (await loadPage(cursor)).works;
      const known = new Set(tracks.map((track) => track.id));
      tracks = [...tracks, ...(page.nodes as Work[]).filter((track) => !known.has(track.id))];
      readAlbumCovers(tracks);
      cursor = page.pageInfo.hasNextPage ? page.pageInfo.endCursor : null;
      more = !!cursor;
      error = "";
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      busy = false;
      loaded = true;
    }
  }
  untrack(() => void load());
</script>

{#if tracks.length}
  <VirtualColumn id="music-track-shelf" {width} {height} gap={GAP} displaySize={Math.ceil(height / (ROW_HEIGHT + GAP))} bufferSize={4}
    scroll="always" each={tracks} getKey={(track) => track.id} onEndReached={() => void load()} onEndReachedThreshold={8}>
    {#snippet children(track, index)}
      <TrackRow id={`shelf-track-${track.id}`} {track} {width} art={coverOf(track as never)} current={music.current?.track?.id === track.id} playing={music.playing}
        onPlay={() => (onPlay ? onPlay(track, index, tracks) : void playWork(track))} onMenu={() => openWorkMenu(track)} />
    {/snippet}
  </VirtualColumn>
{:else if error}
  <CatalogState error title="Tracks are out of reach" detail={error} action={() => void load()} />
{:else if loaded}
  <CatalogState icon="music-notes" title={emptyTitle} detail="Tracks show once a music library has been scanned." />
{:else}
  <SkeletonPulse>
    {#each Array(7) as _, index (index)}
      <view y={index * (ROW_HEIGHT + GAP)} {width} height={ROW_HEIGHT} borderRadius={radius.m} color={color.surface2} />
    {/each}
  </SkeletonPulse>
{/if}
