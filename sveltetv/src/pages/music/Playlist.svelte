<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Row } from "svelte-tv-native";
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { MUSIC_PLAYLIST } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import { music, playMusic } from "$lib/music/engine.svelte.js";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import { PAGE_WIDTH, PAGE_X, SCREEN, type, weight, color } from "$theme";
  import TrackShelf from "./TrackShelf.svelte";

  /** A playlist's tracks, played as the server keeps them: an album or artist in it stands for its tracks. */
  let { params }: RouteProps = $props();
  const id = $derived(params.id ?? "");
  const head = createQuery(MUSIC_PLAYLIST, () => (id ? { id, after: null } : null));
  const playlist = $derived(head.data()?.playlist);
  const busy = $derived(music.preparing === id);
  const loadPage = async (after: string | null) => {
    const data = await request(MUSIC_PLAYLIST, { id, after });
    const items = data.playlist?.items;
    return { works: { nodes: (items?.nodes ?? []).flatMap((item) => (item.work ? [item.work] : [])), pageInfo: items?.pageInfo ?? { hasNextPage: false, endCursor: null } } };
  };
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  {#if head.error()}
    <CatalogState error title="This playlist is out of reach" detail={head.error()} action={head.refetch} />
  {:else if playlist}
    <text y={44} fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>{playlist.smart ? "SMART PLAYLIST" : "PLAYLIST"}</text>
    <text y={80} width={PAGE_WIDTH - 64} contain="width" maxLines={1} fontSize={type.heading} fontWeight={weight.bold}>{playlist.title}</text>
    <Row y={170} width={PAGE_WIDTH} height={64} gap={14} scroll="none">
      <Button id="playlist-play" label={busy ? "Starting…" : "Play"} icon="play" primary autofocus onPress={() => void playMusic({ playlist: id }, { key: id })} />
      <Button id="playlist-shuffle" label="Shuffle" icon="shuffle" onPress={() => void playMusic({ playlist: id }, { shuffle: true, key: id })} />
    </Row>
    <view y={270} width={PAGE_WIDTH} height={SCREEN.height - 290} forwardFocus={0}>
      <TrackShelf {loadPage} height={SCREEN.height - 300} emptyTitle="This playlist is empty"
        onPlay={(track) => void playMusic({ playlist: id }, { startWorkId: track.id, key: track.id })} />
    </view>
  {/if}
</view>
