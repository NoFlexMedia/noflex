<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { HOME, SERVER_ACTIVITY_UPDATES } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import { player } from "$lib/playback.svelte.js";
  import { audiobook } from "$lib/audiobook.svelte.js";
  import { canSubscribe, subscribe } from "$lib/live.js";
  import { app, refreshLibraries } from "$lib/session.svelte.js";
  import { serverOrigin } from "$lib/tokens.js";
  import type { Work } from "$lib/types.js";
  import { poll } from "$lib/ui.svelte.js";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import { HERO_TEXT } from "$components/FocusHero.svelte";
  import HandOff from "$components/HandOff.svelte";
  import HeroRails, { RAIL_INSET, RAILS_TOP } from "$components/HeroRails.svelte";
  import CatalogSkeleton from "./CatalogSkeleton.svelte";
  import SkeletonPulse from "$components/SkeletonPulse.svelte";
  import { color, PAGE_WIDTH, PAGE_X, RAIL_HEADING, SCREEN, WIDE } from "$theme";

  let { isAlive, location }: RouteProps = $props();
  const EMPTY_POLL_MS = 10_000;
  const FILL_MS = 4000;
  const home = createQuery(HOME);
  const data = $derived(home.data());
  const empty = $derived(!!data && !data.recentlyAdded.nodes.length && !data.continueWatching.nodes.length);
  // Ebooks have no reader on the TV, and books in progress are listened to, not watched.
  const shown = (works: readonly Work[] | undefined) => works?.filter((work) => work.kind !== "BOOK");
  const rails = $derived([
    { id: "continue-watching", title: "Continue watching", works: shown(data?.continueWatching.nodes)?.filter((work) => work.kind !== "AUDIO_BOOK"), wide: true },
    { id: "continue-listening", title: "Continue listening", works: data?.continueWatching.nodes.filter((work) => work.kind === "AUDIO_BOOK"), square: true },
    { id: "recently-added", title: "Recently added", works: shown(data?.recentlyAdded.nodes) },
    { id: "recommended", title: "Recommended", works: shown(data?.recommendations.nodes) },
    { id: "watch-again", title: "Watch again", works: shown(data?.recentlyPlayed.nodes) },
  ]);
  const checkAgain = () => { void refreshLibraries(); void home.refetch(); };

  // Also catches playback opened from a title while Home is kept alive out of sight.
  let wasPlaying = false;
  let stale = false;
  $effect(() => {
    const playing = !!player.current || !!audiobook.current;
    if (wasPlaying && !playing) stale = true;
    wasPlaying = playing;
    if (stale && !playing && isAlive()) {
      stale = false;
      void home.refetch();
    }
  });
  $effect(() => { if (data?.contentCategories) app.categories = data.contentCategories; });

  // Empty Home follows scans as they add titles, polling only while no events are arriving.
  const waiting = $derived(empty && !!app.viewer?.isAdmin && isAlive());
  let scansLive = $state(false);
  $effect(() => {
    if (!waiting || !canSubscribe()) return;
    let found = "";
    let filled = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = subscribe(SERVER_ACTIVITY_UPDATES, {}, (event) => {
      const now = event.serverActivity.scans.map((scan) => `${scan.libraryId}:${scan.run?.added ?? 0}`).join();
      if (now === found) return;
      found = now;
      clearTimeout(timer);
      timer = setTimeout(() => { filled = Date.now(); checkAgain(); }, Math.max(0, filled + FILL_MS - Date.now()));
    }, (live) => { scansLive = live; });
    return () => { stop(); clearTimeout(timer); scansLive = false; };
  });
  $effect(() => {
    if (waiting && !scansLive) return poll(checkAgain, EMPTY_POLL_MS);
  });
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  {#if !data}
    {#if home.error()}
      <CatalogState y={380} error title="Home is out of reach" detail={home.error()} action={home.refetch} />
    {:else}
      <SkeletonPulse>
        <view y={HERO_TEXT.top + 80} width={620} height={100} color={color.surface2} />
        <view y={HERO_TEXT.top + 200} width={540} height={28} color={color.surface2} />
        <view y={HERO_TEXT.top + 256} width={1040} height={28} color={color.surface2} />
        <view y={HERO_TEXT.top + 298} width={860} height={28} color={color.surface2} />
        <CatalogSkeleton columns={4} rows={1} width={WIDE.width} height={WIDE.height} gap={32} y={RAILS_TOP + RAIL_INSET + RAIL_HEADING} captions={false} pulse={false} />
      </SkeletonPulse>
    {/if}
  {:else if empty}
    {#if app.viewer?.isAdmin && !app.libraries.length}
      <view x={(PAGE_WIDTH - 1440) / 2} y={254} width={1440} height={700} forwardFocus={0}>
        <view y={526} width={420} height={76} forwardFocus={0}>
          <Button id="check-home" label="Check again" icon="arrow-clockwise" primary height={76} onPress={checkAgain} />
        </view>
        <HandOff title="Add your first library" url={`${serverOrigin() ?? ""}/welcome`}
          detail="Tell NoFlex what kind of media you have and where it lives on the server. This screen fills in as a scan finds titles." />
      </view>
    {:else}
      <CatalogState y={380} icon={app.viewer?.isAdmin ? "books" : "sparkle"} title={`Welcome, ${app.viewer?.name ?? ""}.`}
        actionLabel="Check again" action={app.viewer?.isAdmin ? checkAgain : home.refetch}
        detail={app.viewer?.isAdmin ? "Your libraries are empty so far. While a scan runs, titles appear here as they’re found. Scan or check the folders from Administration in a browser." : "Nothing has been shared with you yet. Ask the server’s administrator to grant you a library."} />
    {/if}
  {:else}
    <HeroRails id="home-rails" {rails} alive={isAlive} />
  {/if}
</view>
