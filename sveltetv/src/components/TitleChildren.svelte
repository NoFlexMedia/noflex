<!-- SPDX-License-Identifier: AGPL-3.0-only -->

<script module lang="ts">
  const pickedSeason = new Map<string, string>();
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { View, type ElementNode } from "svelte-tv-native";
  import { useNavigate } from "svelte-tv-native/primitives/router";
  import { markedEpisodes, pickUpNext, type UpNext } from "$lib/actions.svelte.js";
  import { showActions } from "$lib/actionSheet.svelte.js";
  import { fetchChildren } from "$lib/playback.svelte.js";
  import { canRequest, openRequest, statusLabel, type Requestable } from "$lib/requests.svelte.js";
  import { seasonEntries, type ProviderSeason, type SeasonEntry } from "$lib/seasons.js";
  import type { RequestChip, Work } from "$lib/types.js";
  import { setUserData, userDataOf } from "$lib/watch.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import SeasonRail from "$components/SeasonRail.svelte";
  import SkeletonPulse from "$components/SkeletonPulse.svelte";
  import WorkRail from "$components/WorkRail.svelte";
  import { color, PAGE_WIDTH, POSTER, RAIL_GAP, RAIL_HEADING, railHeight, radius, WIDE } from "../theme.js";

  /**
   * A series' seasons and the chosen season's episodes, an artist's albums, an
   * album's tracks. A series' seasons are one row of cards, joined to what the
   * discovery provider lists (`outside`) so missing seasons show among them.
   */
  let { work, onUpNext, outside = null }: {
    work: Work;
    onUpNext: (next: UpNext | null) => void;
    outside?: { item: Requestable; seasons: readonly ProviderSeason[]; request: RequestChip | null } | null;
  } = $props();
  const navigate = useNavigate();
  const episodic = $derived(work.kind === "SERIES" || work.kind === "SEASON");
  let top = $state.raw<Work[]>([]);
  let groups = $state.raw<Work[][] | null>(null);
  let seasonId = $state<string | null>(null);
  let episodes = $state.raw<Work[]>([]);
  let episodesOf = $state<string | null>(null);
  let arrived = $state(false);

  const seasons = $derived(top.filter((child) => child.kind === "SEASON"));
  const flat = $derived(top.filter((child) => child.kind !== "SEASON"));
  const flatTitle = $derived(work.kind === "ARTIST" ? "Albums" : work.kind === "ALBUM" ? "Tracks" : "Episodes");
  const flatWide = $derived(flat.some((child) => child.kind === "EPISODE" || child.kind === "TRACK"));
  const open = (child: Work) => navigate(`/works/${child.id}`);

  // A series-wide mark changes every child's state on the server, including local progress overrides.
  function reread(items: Work[], marked: boolean) {
    if (marked) for (const item of items) if (item.userData) setUserData(item.id, item.userData);
  }

  $effect(() => {
    const { id, libraryId } = work;
    const marked = markedEpisodes() > 0;
    const findNext = episodic;
    let stale = false;
    void (async () => {
      const children = await fetchChildren(libraryId, id);
      if (stale) return;
      reread(children, marked);
      top = children;
      arrived = true;
      const options = children.filter((child) => child.kind === "SEASON");
      const picked = pickedSeason.get(id);
      if (!options.some((option) => option.id === seasonId)) {
        seasonId = options.find((option) => option.id === picked)?.id ?? options[0]?.id ?? null;
      }
      if (!findNext) return;
      const all = options.length ? await Promise.all(options.map((option) => fetchChildren(libraryId, option.id))) : [children];
      if (stale) return;
      for (const group of all) reread(group, marked);
      groups = all;
    })().catch(() => {
      if (stale) return;
      arrived = true;
      if (findNext) groups = [];
    });
    return () => { stale = true; };
  });

  $effect(() => {
    const id = seasonId;
    const library = work.libraryId;
    const marked = markedEpisodes() > 0;
    if (!id) return;
    let stale = false;
    void fetchChildren(library, id).then((list) => {
      if (stale) return;
      reread(list, marked);
      episodes = list;
      episodesOf = id;
    }, () => {});
    return () => { stale = true; };
  });

  $effect(() => {
    if (!episodic || !groups) return;
    const next = pickUpNext(groups.flat().map((item) => ({ ...item, userData: userDataOf(item) })));
    untrack(() => onUpNext(next));
  });

  const entries = $derived(seasonEntries(outside?.seasons, seasons, outside?.request));
  const current = $derived(seasons.find((season) => season.id === seasonId)?.indexNumber ?? null);
  let rails = $state.raw<ElementNode>();
  let toEpisodes = $state(false);

  // OK on a season shows its episodes and goes down to them.
  $effect(() => {
    if (!toEpisodes || episodesOf !== seasonId || !episodes.length || !rails) return;
    toEpisodes = false;
    const node = rails;
    queueMicrotask(() => node.searchChildrenById("title-episodes")?.setFocus());
  });

  function showSeason(season: Work) {
    seasonId = season.id;
    pickedSeason.set(work.id, season.id);
    toEpisodes = true;
  }

  // Held seasons open their episodes; missing ones, and the rest of a partial one, are requested.
  function pickSeason(entry: SeasonEntry<Work>) {
    const ask = outside && canRequest("SERIES") && !entry.requested && entry.state !== "full" ? outside.item : null;
    if (entry.work && entry.state !== "partial") return showSeason(entry.work);
    if (entry.work && !ask) return showSeason(entry.work);
    if (entry.work && ask) {
      const held = entry.work;
      showActions({ title: entry.label, subtitle: `${entry.have} of ${entry.of} episodes in your library`, choices: [
        { value: "episodes", label: "Show its episodes" },
        { value: "request", label: `Request the rest of ${entry.label.toLowerCase().startsWith("season") ? `season ${entry.number}` : entry.label}` },
      ], pick: (value) => { if (value === "episodes") showSeason(held); else openRequest(ask, [entry.number]); } });
      return;
    }
    if (ask) return openRequest(ask, [entry.number]);
    if (entry.requested && outside?.request) {
      showActions({ title: entry.label, subtitle: `Requested · ${statusLabel(outside.request)}`, choices: [{ value: "requests", label: "Go to my requests" }],
        pick: () => navigate("/requests") });
    }
  }
</script>

{#snippet skeleton(wide: boolean)}
  {@const size = wide ? WIDE : POSTER}
  <view width={PAGE_WIDTH} height={railHeight(wide)} skipFocus>
    <SkeletonPulse>
      <view width={210} height={30} y={10} borderRadius={radius.xs} color={color.surface2} />
      <view y={RAIL_HEADING} display="flex" gap={RAIL_GAP}>
        {#each Array(wide ? 4 : 7) as _}
          <view width={size.width} height={size.height} borderRadius={radius.m} color={color.surface2} />
        {/each}
      </view>
    </SkeletonPulse>
  </view>
{/snippet}

{#if !arrived && (work.kind === "SERIES" || work.kind === "ARTIST")}
  {@render skeleton(false)}
{/if}
{#if arrived && entries.length}
  <SeasonRail {entries} request={outside?.request} {current} onPick={pickSeason} onMenu={(entry) => { if (entry.work) openWorkMenu(entry.work); }} />
{/if}
{#if (!arrived && (episodic || work.kind === "ALBUM")) || (seasonId && !episodesOf)}
  {@render skeleton(true)}
{/if}
{#if episodes.length}
  {#key episodesOf}
    <View ref={(node) => { rails = node; }} width={PAGE_WIDTH} height={railHeight(true)} forwardFocus={0}>
      <WorkRail id="title-episodes" title={seasons.find((season) => season.id === episodesOf)?.title ?? "Episodes"} works={episodes} wide onOpen={open} onMenu={openWorkMenu} />
    </View>
  {/key}
{/if}
{#if flat.length}
  <WorkRail id="title-children" title={flatTitle} works={flat} wide={flatWide} onOpen={open} onMenu={openWorkMenu} />
{/if}
