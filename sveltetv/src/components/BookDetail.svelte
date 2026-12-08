<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { getContext } from "svelte";
  import { Column, Row, View } from "svelte-tv-native";
  import { useLocation, useNavigate } from "svelte-tv-native/primitives/router";
  import { timecode } from "$format";
  import { favoriteLabel, markWatched, setFavorite } from "$lib/actions.svelte.js";
  import { audiobook, listen } from "$lib/audiobook.svelte.js";
  import { chaptersOf, chapterTitle, credited, length, names, positionValue, seriesLine, timeline, totalMs } from "$lib/books.js";
  import { BOOK_EXTRAS, MEDIA_FILES, TAG_WORKS } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import { pickImage } from "$lib/images.js";
  import type { Edition, Work } from "$lib/types.js";
  import { userDataOf } from "$lib/watch.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import Button from "$components/Button.svelte";
  import { CATALOG_SCENE, type CatalogScene } from "$components/catalogScene.js";
  import ScriptText from "$components/ScriptText.svelte";
  import SettingsRow from "$components/SettingsRow.svelte";
  import Sheet from "$components/Sheet.svelte";
  import WorkRail from "$components/WorkRail.svelte";
  import { color, GUTTER, PAGE_WIDTH, PAGE_X, SCREEN, SHEET_PAD, SHEET_WIDTH, type, weight } from "$theme";

  /**
   * An audiobook's page: its square cover, who wrote and reads it, its series,
   * its chapters and its recordings. An ebook's says where to read it: the TV
   * has no reader.
   */
  let { work, editions }: { work: Work; editions: Edition[] } = $props();
  const navigate = useNavigate();
  const location = useLocation();
  const scene = getContext<CatalogScene | undefined>(CATALOG_SCENE);
  const audio = $derived(work.kind === "AUDIO_BOOK");
  const COVER = 420;
  const HERO_HEIGHT = 760;
  const INFO_X = COVER + 60;
  const INFO_WIDTH = PAGE_WIDTH - INFO_X - GUTTER;

  let pickedEdition = $state<string | null>(null);
  let choosing = $state(false);
  const edition = $derived(editions.find((item) => item.id === pickedEdition) ?? editions[0]);
  const media = createQuery(MEDIA_FILES, () => (audio && edition ? { edition: edition.id, bestFor: null } : null));
  const parts = $derived(timeline(media.data()?.mediaFiles ?? []));
  const runtimeMs = $derived(totalMs(parts) || edition?.runtimeMs || work.runtimeMs || 0);
  const chapters = $derived(audio ? chaptersOf(edition?.chapters, parts) : []);
  const extras = createQuery(BOOK_EXTRAS, () => ({ id: work.id }));
  const places = $derived(extras.data()?.work?.id === work.id ? extras.data()!.work!.bookSeries : []);
  const series = createQuery(TAG_WORKS, () => (places[0] ? { id: places[0].series.id } : null));
  const seriesBooks = $derived.by(() => {
    const tag = series.data()?.tag;
    if (!tag) return [];
    const placeIn = (item: (typeof tag.works.nodes)[number]) => item.bookSeries.find((place) => place.series.id === tag.id)?.position;
    return [...tag.works.nodes].sort((a, b) => positionValue(placeIn(a)) - positionValue(placeIn(b)) || a.title.localeCompare(b.title));
  });
  const authors = $derived(names(credited(work.credits, "Author")));
  const narrators = $derived(names(credited(work.credits, "Narrator")));
  const genres = $derived(work.tags?.filter((tag) => tag.namespace === "genre").map((tag) => tag.display).slice(0, 4) ?? []);
  const known = $derived(userDataOf(work));
  const listening = $derived(audiobook.current?.work.id === work.id);
  const resumeMs = $derived(listening ? audiobook.positionMs : known && !known.played ? known.positionMs ?? 0 : 0);
  const progress = $derived(runtimeMs && resumeMs ? Math.min(1, resumeMs / runtimeMs) : 0);
  const listenLabel = $derived(audiobook.preparing === work.id ? "Starting…" : known?.played ? "Listen again" : resumeMs > 30_000 ? `Resume from ${timecode(resumeMs)}` : "Listen");
  const meta = $derived([work.year, audio && runtimeMs ? length(runtimeMs) : "", editions.length > 1 ? `${editions.length} recordings` : ""].filter(Boolean).join("  ·  "));

  $effect(() => {
    const route = location();
    if (route.pathname === `/works/${work.id}`) scene?.backdrop(route.key, pickImage(work.images, "backdrop"));
  });
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  <Column id="book-content" width={PAGE_WIDTH} height={SCREEN.height} scroll="always" gap={8}>
    <view width={PAGE_WIDTH} height={HERO_HEIGHT} forwardFocus={0}>
      <view x={INFO_X - 28} y={590} width={INFO_WIDTH + 28} height={92} clipping forwardFocus={0}>
        <Row x={28} y={6} width={INFO_WIDTH} height={80} gap={18} scroll="auto">
          {#if audio}
            <Button id="book-listen" height={76} label={listenLabel} icon="headphones" primary autofocus disabled={!parts.length || !!audiobook.preparing}
              onPress={() => void listen(work, { editionId: edition?.id })} />
            {#if resumeMs > 30_000 && !known?.played}
              <Button id="book-restart" height={76} label="From the beginning" icon="clock-counter-clockwise" iconOnly onPress={() => void listen(work, { editionId: edition?.id, fromStart: true })} />
            {/if}
          {/if}
          <Button id="book-favorite" height={76} label={favoriteLabel(known)} icon={known?.favorite ? "heart-fill" : "heart"} iconOnly autofocus={!audio}
            onPress={() => { void setFavorite(work, !known?.favorite); }} />
          {#if audio}
            <Button id="book-finished" height={76} label={known?.played ? "Mark as not started" : "Mark as finished"} icon={known?.played ? "check-circle" : "check"} iconOnly
              onPress={() => { void markWatched(work, !known?.played); }} />
            {#if editions.length > 1}
              <Button id="book-recordings" height={76} label={edition?.name || "Recording"} icon="stack" onPress={() => { choosing = true; }} />
            {/if}
          {/if}
          {#if places[0]}
            <Button id="book-series" height={76} label={places[0].series.display} icon="books" onPress={() => navigate(`/book-series/${places[0]!.series.id}`)} />
          {/if}
        </Row>
      </view>
      <view y={582 - COVER} width={COVER} height={COVER} skipFocus>
        <Artwork {work} kind="poster" width={COVER} height={COVER} />
      </view>
      <view x={INFO_X} y={72} width={INFO_WIDTH} height={510} display="flex" flexDirection="column" justifyContent="flexEnd" gap={12} skipFocus>
        <text fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>{audio ? "AUDIOBOOK" : "EBOOK"}</text>
        {#if places.length}
          <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={color.accent}>{places.map(seriesLine).join("  ·  ")}</text>
        {/if}
        <ScriptText width={INFO_WIDTH} maxLines={2} lineHeight={84} fontSize={72} fontWeight={weight.bold} text={work.title} alternatives={[work.originalTitle, work.sortTitle]} />
        {#if authors}<text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.body} color={color.text}>{`by ${authors}`}</text>{/if}
        {#if audio && narrators}<text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>{`Read by ${narrators}`}</text>{/if}
        {#if meta}<text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={color.text2}>{meta}</text>{/if}
        {#if genres.length}<text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text3}>{genres.join(" · ")}</text>{/if}
        <text width={1180} contain="width" maxLines={3} lineHeight={40} fontSize={type.body} color={color.text2}>{work.overview ?? ""}</text>
      </view>
      {#if !audio}
        <text x={INFO_X} y={700} width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text2} skipFocus>There’s no reader on the TV. Open this book in NoFlex on your phone, tablet or computer.</text>
      {:else if progress > 0 && !known?.played}
        <view x={INFO_X + 28} y={684} width={220} height={6} borderRadius={3} color={color.surface3} skipFocus>
          <view width={220 * progress} height={6} borderRadius={3} color={color.accent} />
        </view>
      {/if}
    </view>
    {#if chapters.length}
      <!-- Each chapter is the page column's own row, so Up and Down walk them and the page scrolls with focus; the first carries the heading. -->
      {#each chapters as chapter, index (index)}
        <view id={index ? undefined : "book-chapters"} width={PAGE_WIDTH - GUTTER} height={(index ? 0 : 72) + 100} forwardFocus={index ? 0 : 1}>
          {#if !index}
            <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>Chapters</text>
          {/if}
          <view y={index ? 0 : 72} width={PAGE_WIDTH - GUTTER} height={100} forwardFocus={0}>
            <SettingsRow id={`book-chapter-${index}`} width={PAGE_WIDTH - GUTTER} label={chapterTitle(chapter, index)} detail={`Chapter ${index + 1}`} value={timecode(chapter.positionMs)}
              onPress={() => void listen(work, { editionId: edition?.id, positionMs: chapter.positionMs })} />
          </view>
        </view>
      {/each}
    {/if}
    {#if seriesBooks.length > 1}
      <WorkRail id="book-series-rail" title={places[0]?.series.display ?? "Series"} works={seriesBooks} onOpen={(book) => navigate(`/works/${book.id}`)} onMenu={openWorkMenu} />
    {/if}
  </Column>
</view>

{#if choosing}
  <Sheet title="Recordings" subtitle={work.title} value={edition?.id ?? ""}
    choices={editions.map((item) => ({ value: item.id, label: item.name || "Recording", hint: item.runtimeMs ? length(item.runtimeMs) : undefined }))}
    onPick={(id) => { pickedEdition = id; choosing = false; }} onDismiss={() => { choosing = false; }} />
{/if}
