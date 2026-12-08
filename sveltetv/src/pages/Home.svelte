<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  const selections = new Map<string, string>();
</script>

<script lang="ts">
  import { getContext, untrack } from "svelte";
  import { Column, Row, View } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { runtime, titleCase } from "$format";
  import { HOME, SERVER_ACTIVITY_UPDATES } from "$lib/graphql/documents.js";
  import { cacheEpoch, createQuery } from "$lib/graphql.svelte.js";
  import { pickImage } from "$lib/images.js";
  import { player, playWork } from "$lib/playback.svelte.js";
  import { audiobook } from "$lib/audiobook.svelte.js";
  import { canSubscribe, subscribe } from "$lib/live.js";
  import { app, refreshLibraries } from "$lib/session.svelte.js";
  import { serverOrigin } from "$lib/tokens.js";
  import type { Work } from "$lib/types.js";
  import { poll } from "$lib/ui.svelte.js";
  import { userDataOf } from "$lib/watch.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import { CATALOG_SCENE, type CatalogScene } from "$components/catalogScene.js";
  import HandOff from "$components/HandOff.svelte";
  import Icon from "$components/Icon.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import WorkRail from "$components/WorkRail.svelte";
  import CatalogSkeleton from "./CatalogSkeleton.svelte";
  import { color, GUTTER, motion, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "$theme";

  let { isAlive, location }: RouteProps = $props();
  const navigate = useNavigate();
  const open = (work: Work) => navigate(`/works/${work.id}`);
  const scene = getContext<CatalogScene | undefined>(CATALOG_SCENE);
  const TOP_LEVEL = ["MOVIE", "SERIES", "ALBUM", "AUDIO_BOOK"];
  const HERO_HEIGHT = 760;
  const HERO_DWELL = 9000;
  const EMPTY_POLL_MS = 10_000;
  const FILL_MS = 4000;
  const home = createQuery(HOME);
  const data = $derived(home.data());
  const empty = $derived(!!data && !data.recentlyAdded.nodes.length && !data.continueWatching.nodes.length);
  const featured = $derived.by(() => {
    const pool = (data?.recentlyAdded.nodes ?? []).filter((work) => TOP_LEVEL.includes(work.kind));
    const withArt = pool.filter((work) => pickImage(work.images, "backdrop"));
    return (withArt.length ? withArt : pool).slice(0, 6);
  });
  // Ebooks have no reader on the TV, and books in progress are listened to, not watched.
  const shown = (works: readonly Work[] | undefined) => works?.filter((work) => work.kind !== "BOOK");
  const rails = $derived([
    { id: "continue-watching", title: "Continue watching", works: shown(data?.continueWatching.nodes)?.filter((work) => work.kind !== "AUDIO_BOOK"), wide: true },
    { id: "continue-listening", title: "Continue listening", works: data?.continueWatching.nodes.filter((work) => work.kind === "AUDIO_BOOK"), square: true },
    { id: "recently-added", title: "Recently added", works: shown(data?.recentlyAdded.nodes) },
    { id: "recommended", title: "Recommended", works: shown(data?.recommendations.nodes) },
    { id: "watch-again", title: "Watch again", works: shown(data?.recentlyPlayed.nodes) },
  ]);
  const selectionKey = $derived(`${cacheEpoch()}:${location.key}`);
  let featuredId = $state<string | undefined>(untrack(() => selections.get(selectionKey)));
  $effect(() => { featuredId = selections.get(selectionKey); });
  let atHero = $state(false);
  const index = $derived(Math.max(0, featured.findIndex((work) => work.id === featuredId)));
  const current = $derived(featured[index]);
  const checkAgain = () => { void refreshLibraries(); void home.refetch(); };

  $effect(() => {
    if (isAlive() && atHero && current) scene?.backdrop(location.key, pickImage(current.images, "backdrop"));
  });
  $effect(() => {
    if (isAlive() && atHero && !player.current && featured.length > 1) return poll(advance, HERO_DWELL);
  });

  function advance() {
    const next = (index + 1) % featured.length;
    featuredId = featured[next]?.id;
    if (featuredId) {
      selections.delete(selectionKey);
      selections.set(selectionKey, featuredId);
      if (selections.size > 16) selections.delete(selections.keys().next().value!);
    }
  }

  function resumeLabel(work: Work): string {
    const known = userDataOf(work);
    if (known && !known.played && (known.positionMs ?? 0) > 60_000) {
      const left = work.runtimeMs ? runtime(work.runtimeMs - (known.positionMs ?? 0)) : "";
      return left ? `Resume · ${left} left` : "Resume";
    }
    return "Play";
  }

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
      <view skipFocus>
        <view y={350} width={670} height={72} color={color.surface2} />
        <view y={466} width={880} height={28} color={color.surface2} />
        <view y={596} width={280} height={76} color={color.surface2} />
        <CatalogSkeleton columns={4} rows={1} width={448} height={252} gap={32} y={HERO_HEIGHT + 80} captions={false} />
      </view>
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
    <Column id="home-rails" width={PAGE_WIDTH} height={SCREEN.height * 3} scroll="always" gap={8}>
      {#if current}
        {@const hero = current}
        <View id="home-hero" width={PAGE_WIDTH} height={HERO_HEIGHT} forwardFocus={0} onFocusChanged={(focused) => { atHero = focused; }}>
          <Row y={596} width={1000} height={80} gap={20} scroll="none">
            <Button id="hero-play" label={player.preparing === hero.id ? "Preparing…" : resumeLabel(hero)} icon="play" primary height={76}
              disabled={!!player.preparing} onPress={() => { void playWork(hero); }} />
            <Button id="hero-info" label="More info" icon="info" height={76} onPress={() => open(hero)} />
          </Row>
          <view y={120} width={1200} height={452} display="flex" flexDirection="column" justifyContent="flexEnd" gap={18} skipFocus>
            <text fontSize={type.caption} fontWeight={weight.semibold} color={color.text3} letterSpacing={3}>JUST ADDED</text>
            <ScriptText width={1200} maxLines={2} lineHeight={92} fontSize={type.display} fontWeight={weight.bold} text={hero.title} alternatives={[hero.originalTitle, hero.sortTitle]} />
            <view width={1000} height={36} display="flex" gap={14} alignItems="center">
              {#if hero.communityRating}
                <Icon name="star" size={28} color={color.warning} />
                <text width={52} height={36} lineHeight={36} fontSize={type.caption} fontWeight={weight.semibold} color={color.warning}>{hero.communityRating.toFixed(1)}</text>
              {/if}
              <text width={860} height={36} lineHeight={36} fontSize={type.caption} fontWeight={weight.semibold} color={color.text2}>{[hero.year, titleCase(hero.kind), runtime(hero.runtimeMs)].filter(Boolean).join("  ·  ")}</text>
            </view>
            <text width={1000} contain="width" maxLines={3} lineHeight={42} fontSize={type.body} color={color.text2}>{hero.overview ?? ""}</text>
          </view>
          <view x={PAGE_WIDTH - GUTTER - featured.length * 44} y={630} width={featured.length * 44} height={6} display="flex" gap={8} skipFocus>
            {#each featured as work, position (work.id)}
              <view width={36} height={4} borderRadius={2} color={position === index ? color.text : color.surface3} transition={{ color: motion.out }} />
            {/each}
          </view>
        </View>
      {/if}
      {#each rails as rail (rail.id)}
        {#if rail.works?.length}
          <WorkRail id={rail.id} title={rail.title} works={rail.works} wide={rail.wide} square={rail.square} onOpen={open} onMenu={openWorkMenu} />
        {/if}
      {/each}
    </Column>
  {/if}
</view>
