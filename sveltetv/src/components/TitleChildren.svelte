<!-- SPDX-License-Identifier: AGPL-3.0-only -->

<script module lang="ts">
  const pickedSeason = new Map<string, string>();
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { useNavigate } from "sveltetv/primitives/router";
  import { markedEpisodes, pickUpNext, type UpNext } from "$lib/actions.svelte.js";
  import { fetchChildren } from "$lib/playback.svelte.js";
  import type { Work } from "$lib/types.js";
  import { setUserData, userDataOf } from "$lib/watch.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import WorkRail from "$components/WorkRail.svelte";
  import { color, PAGE_WIDTH, POSTER, RAIL_GAP, RAIL_HEADING, railHeight, radius, WIDE } from "../theme.js";

  let { work, onUpNext }: { work: Work; onUpNext: (next: UpNext | null) => void } = $props();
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

  function pickSeason(season: Work) {
    if (season.id === seasonId) open(season);
    else {
      seasonId = season.id;
      pickedSeason.set(work.id, season.id);
    }
  }
</script>

{#snippet skeleton(wide: boolean)}
  {@const size = wide ? WIDE : POSTER}
  <view width={PAGE_WIDTH} height={railHeight(wide)} skipFocus>
    <view width={210} height={30} y={10} borderRadius={radius.xs} color={color.surface2} />
    <view y={RAIL_HEADING} display="flex" gap={RAIL_GAP}>
      {#each Array(wide ? 4 : 7) as _}
        <view width={size.width} height={size.height} borderRadius={radius.m} color={color.surface2} />
      {/each}
    </view>
  </view>
{/snippet}

{#if !arrived && (work.kind === "SERIES" || work.kind === "ARTIST")}
  {@render skeleton(false)}
{/if}
{#if seasons.length}
  <WorkRail id="title-seasons" title="Seasons" works={seasons} onOpen={pickSeason} onMenu={openWorkMenu} />
{/if}
{#if (!arrived && (episodic || work.kind === "ALBUM")) || (seasonId && !episodesOf)}
  {@render skeleton(true)}
{/if}
{#if episodes.length}
  {#key episodesOf}
    <WorkRail id="title-episodes" title={seasons.find((season) => season.id === episodesOf)?.title ?? "Episodes"} works={episodes} wide onOpen={open} onMenu={openWorkMenu} />
  {/key}
{/if}
{#if flat.length}
  <WorkRail id="title-children" title={flatTitle} works={flat} wide={flatWide} onOpen={open} onMenu={openWorkMenu} />
{/if}
