<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  import type { Work } from "$lib/types.js";
  import { HERO_TEXT } from "./FocusHero.svelte";

  /**
   * The rails sit under the hero, the focused one always at the top of their
   * room: a rail scrolled past slides up behind the hero, out of sight.
   */
  export const RAILS_TOP = HERO_TEXT.top + HERO_TEXT.height + 12;
  export const RAIL_INSET = 12;

  /** `onOpen`: what OK on a card does, where it isn't opening the title's page (a mix plays). */
  export interface HeroRail { id: string; title: string; works?: readonly Work[] | null; wide?: boolean; square?: boolean; round?: boolean; onOpen?: (work: Work) => void }
</script>

<script lang="ts">
  import { getContext, setContext, type Snippet } from "svelte";
  import { Column } from "svelte-tv-native";
  import { useLocation, useNavigate } from "svelte-tv-native/primitives/router";
  import { pickImage } from "$lib/images.js";
  import { player, playWork } from "$lib/playback.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import { CATALOG_SCENE, FOCUSED_WORK, type CatalogScene, type FocusedWork } from "./catalogScene.js";
  import FocusHero from "./FocusHero.svelte";
  import WorkRail from "./WorkRail.svelte";
  import { GUTTER, PAGE_WIDTH, PAGE_X, SCREEN } from "$theme";

  /**
   * A page of rails under a hero that describes the focused card, as Home
   * and a category's shelves are. `top` goes above the first rail. Play on
   * the remote plays the focused card.
   */
  let { id, rails, top, alive = () => true }: { id: string; rails: readonly HeroRail[]; top?: Snippet; alive?: () => boolean } = $props();
  const navigate = useNavigate();
  const location = useLocation();
  const scene = getContext<CatalogScene | undefined>(CATALOG_SCENE);
  const open = (work: Work) => navigate(`/works/${work.id}`);

  // The hero describes the card in focus, in its latest state after a refetch.
  let focused = $state.raw<Work>();
  setContext<FocusedWork>(FOCUSED_WORK, (work) => { focused = work; });
  const first = $derived(rails.find((rail) => rail.works?.length)?.works?.[0]);
  const hero = $derived.by(() => {
    const id = focused?.id;
    for (const rail of rails) for (const work of rail.works ?? []) if (work.id === id) return work;
    return focused ?? first;
  });
  // The hero follows focus a moment behind: a press moves the ring in its own frame,
  // and keys pressed or held faster than this (Android repeats every 50 ms) pass
  // cards without describing each.
  const TRAIL = 80;
  let trailing = $state.raw<Work>();
  const described = $derived(trailing ?? hero);
  $effect(() => {
    const work = hero;
    const timer = setTimeout(() => { trailing = work; }, TRAIL);
    return () => clearTimeout(timer);
  });
  // Cards set the backdrop once focus rests on them; until one has, the first card's.
  $effect(() => {
    if (alive() && !focused && first) scene?.backdrop(location().key, pickImage(first.images, "backdrop"));
  });

  function playKey(_event: KeyboardEvent, key?: string) {
    if (key !== "PlayPause" && key !== "Play" || !hero || player.preparing) return false;
    const own = rails.find((rail) => rail.onOpen && rail.works?.some((work) => work.id === hero.id));
    if (own?.onOpen) { own.onOpen(hero); return true; }
    void playWork(hero);
    return true;
  }
</script>

<FocusHero work={described} width={PAGE_WIDTH - GUTTER} />
<view x={-PAGE_X} y={RAILS_TOP} width={SCREEN.width} height={SCREEN.height - RAILS_TOP} clipping forwardFocus={0}>
  <Column {id} x={PAGE_X} y={RAIL_INSET} width={PAGE_WIDTH} height={SCREEN.height * 3} scroll="always" gap={8} onKeyPress={playKey}>
    {#if top}{@render top()}{/if}
    {#each rails as rail (rail.id)}
      {#if rail.works?.length}
        <WorkRail id={rail.id} title={rail.title} works={rail.works} wide={rail.wide} square={rail.square} round={rail.round} captions={false}
          onOpen={rail.onOpen ?? open} onMenu={rail.onOpen ? undefined : openWorkMenu} />
      {/if}
    {/each}
  </Column>
</view>
