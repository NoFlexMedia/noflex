<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  import type { ResultOf } from "$lib/graphql/document.js";
  import type { HERO_WORK } from "$lib/graphql/documents.js";
  import type { Work } from "$lib/types.js";

  type Detail = NonNullable<ResultOf<typeof HERO_WORK>["work"]>;
  // Coming back to a card shows its details at once.
  const details = new Map<string, Detail>();
  const series = new Map<string, Work>();
  const KEEP = 200;

  function remember<T>(map: Map<string, T>, id: string, value: T) {
    map.delete(id);
    map.set(id, value);
    if (map.size > KEEP) map.delete(map.keys().next().value!);
  }

  /** Where the hero starts, and the room it takes: the same for every card, so the rails under it never move. */
  export const HERO_TEXT = { top: 110, height: 388 } as const;
</script>

<script lang="ts">
  import { View, type ElementNode } from "svelte-tv-native";
  import { runtime, titleCase } from "$format";
  import { resumeMsOf } from "$lib/actions.svelte.js";
  import { endsAtNow } from "$lib/clock.svelte.js";
  import { HERO_WORK as HERO, WORK_CRUMB } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import { latest } from "$lib/indexing.svelte.js";
  import { isPlayable, subtitleFor } from "$lib/playback.svelte.js";
  import { userDataOf } from "$lib/watch.svelte.js";
  import Chip from "./Chip.svelte";
  import Icon from "./Icon.svelte";
  import ScriptText from "./ScriptText.svelte";
  import TitleMark from "./TitleMark.svelte";
  import { color, type, weight } from "$theme";

  /**
   * What Home says about the card in focus, as a streaming app's hero does:
   * its logo or name, the facts in a line, the start of its story and who's
   * in it. Details beyond the card's own come once focus rests on it.
   */
  let { work, width }: { work?: Work; width: number } = $props();
  // After HeroRails' trail: some 220 ms after focus lands.
  const DWELL = 140;
  // An episode's own title takes a line from its show's logo.
  const MARK = { width: 760, height: 180, episode: 116 };
  const TEXT_WIDTH = $derived(Math.min(1120, width));

  const shown = $derived(work ? latest(work) : undefined);
  const episode = $derived(shown?.kind === "EPISODE");
  const seriesId = $derived(episode ? shown?.seriesId ?? null : null);
  let detail = $state.raw<Detail>();
  let show = $state.raw<Work>();
  const known = $derived(shown && detail?.id === shown.id ? detail : undefined);
  const showWork = $derived(seriesId && show?.id === seriesId ? show : undefined);

  $effect(() => {
    const id = shown?.id;
    const parent = seriesId;
    if (!id) return;
    detail = details.get(id);
    if (parent && series.has(parent)) show = series.get(parent);
    let stale = false;
    // Held keys pass cards faster than their details could arrive.
    const timer = setTimeout(() => {
      if (!details.has(id)) {
        void request(HERO, { id }).then((data) => {
          if (!data.work) return;
          remember(details, id, data.work);
          if (!stale) detail = data.work;
        }, () => {});
      }
      if (parent && !series.has(parent)) {
        void request(WORK_CRUMB, { id: parent }).then((data) => {
          if (!data.work) return;
          remember(series, parent, data.work);
          if (!stale) show = data.work;
        }, () => {});
      }
    }, DWELL);
    return () => { stale = true; clearTimeout(timer); };
  });

  const markWork = $derived(episode
    ? showWork ?? { title: shown?.seriesTitle ?? shown?.title ?? "", originalTitle: null, sortTitle: "", images: [] }
    : shown);
  const resumeMs = $derived(shown ? resumeMsOf(userDataOf(shown)) : 0);
  const left = $derived(shown?.runtimeMs && resumeMs > 60_000 ? shown.runtimeMs - resumeMs : 0);
  const genres = $derived(known?.tags.filter((tag) => tag.namespace === "genre").slice(0, 3).map((tag) => tag.display).join(", ") ?? "");
  const parental = $derived(known?.tags.find((tag) => tag.namespace === "parental")?.display);
  const facts = $derived(shown ? [
    episode ? subtitleFor(shown) : "",
    shown.year,
    shown.kind === "MOVIE" || episode ? "" : shown.kind === "AUDIO_BOOK" ? "Audiobook" : titleCase(shown.kind),
    left ? `${runtime(left)} left` : runtime(shown.runtimeMs),
    genres,
  ].filter(Boolean).join("  ·  ") : "");
  const ends = $derived(shown && isPlayable(shown) && shown.runtimeMs ? endsAtNow(shown.runtimeMs - resumeMs) : "");
  const people = $derived.by(() => {
    const credits = known?.credits ?? [];
    const cast = credits.filter((credit) => credit.role === "Actor").slice(0, 4).map((credit) => credit.name);
    if (cast.length) return cast.join(", ");
    const directors = credits.filter((credit) => credit.role === "Director").slice(0, 2).map((credit) => credit.name);
    return directors.length ? `Directed by ${directors.join(" and ")}` : "";
  });
  const overview = $derived(known?.overview ?? shown?.overview ?? "");
  const rated = $derived(!!shown?.communityRating);

  let column = $state.raw<ElementNode>();
  let row = $state.raw<ElementNode>();
  // A part shown or hidden, or the title mark's height, moves what follows: lay the
  // flexes out again once those props are written. A text that changes size does so itself.
  $effect(() => {
    void [episode, rated, parental, ends];
    row?.updateLayout();
    column?.updateLayout();
  });
</script>

{#if shown && markWork}
  <!-- What a card may lack stays mounted, hidden and out of the flex, so moving
       along a rail changes text and props rather than mounting nodes. -->
  <View bind:ref={column} y={HERO_TEXT.top} {width} height={HERO_TEXT.height} display="flex" flexDirection="column" gap={16} skipFocus>
    <TitleMark work={markWork} width={Math.min(MARK.width, width)} height={episode ? MARK.episode : MARK.height} />
    <view width={TEXT_WIDTH} height={48} flexItem={episode} alpha={episode ? 1 : 0} skipFocus>
      <ScriptText width={TEXT_WIDTH} lineHeight={48} fontSize={type.title} fontWeight={weight.semibold} text={episode ? shown.title : ""} />
    </view>
    <view bind:this={row} width={width} height={40} display="flex" flexDirection="row" alignItems="center" gap={14} skipFocus>
      <view height={40} display="flex" flexDirection="row" alignItems="center" gap={14} flexItem={rated} alpha={rated ? 1 : 0} skipFocus>
        <Icon name="star" size={28} color={color.warning} />
        <text height={40} lineHeight={40} fontSize={type.caption} fontWeight={weight.semibold} color={color.warning}>{shown.communityRating?.toFixed(1) ?? ""}</text>
      </view>
      <text height={40} lineHeight={40} fontSize={type.caption} fontWeight={weight.semibold} color={color.text}>{facts}</text>
      <view height={40} display="flex" flexDirection="row" alignItems="center" flexItem={!!parental} alpha={parental ? 1 : 0} skipFocus>
        <Chip label={parental ?? ""} size="regular" shape="square" look="outline" />
      </view>
      <text height={40} lineHeight={40} fontSize={type.caption} fontWeight={weight.semibold} color={color.text2} flexItem={!!ends} alpha={ends ? 1 : 0}>{ends}</text>
    </view>
    <text width={TEXT_WIDTH} height={84} contain="both" maxLines={2} lineHeight={42} fontSize={type.body} color={color.text2}>{overview}</text>
    <text width={TEXT_WIDTH} height={36} lineHeight={36} contain="width" maxLines={1} fontSize={type.caption} color={color.text3}>{people}</text>
  </View>
{/if}
