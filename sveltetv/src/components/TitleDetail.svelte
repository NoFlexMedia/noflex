<!-- SPDX-License-Identifier: AGPL-3.0-only -->

<script lang="ts">
  import { getContext, untrack } from "svelte";
  import { Column, Row, View, type ElementNode } from "svelte-tv-native";
  import { useLocation, useNavigate } from "svelte-tv-native/primitives/router";
  import { audioFormat, codecName, dynamicRange, levelName, probedCodec, profileName, runtime, techBadges, titleCase } from "$format";
  import { audioChoices, preferredAudio, preferredSubtitle, subtitleChoices } from "$tracks";
  import { chapterStops, type Stop } from "$player";
  import type { ClientCapabilities } from "$codecs";
  import { canMarkUnwatched, canSmartMark, editionLabel, favoriteLabel, fileLabel, loadSmartMarks, markWatched, NO_MARKS, offersResume, playLabel, RESTART_LABEL, resumeMsOf, setFavorite, smartMarkTip, toggleSmartMark, UNWATCHED_LABEL, upNextLabel, WATCHED_LABEL, type SmartMarks, type UpNext } from "$lib/actions.svelte.js";
  import { bytes } from "$lib/format.js";
  import { MEDIA_FILES, WORK_CRUMB } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import { latest, watchIndexing } from "$lib/indexing.svelte.js";
  import { pickImage } from "$lib/images.js";
  import { isPlayable, playableHere, player, playWork, subtitleFor } from "$lib/playback.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import type { Edition, Work } from "$lib/types.js";
  import { toast } from "$lib/ui.svelte.js";
  import { userDataOf } from "$lib/watch.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import Button from "$components/Button.svelte";
  import Chip from "$components/Chip.svelte";
  import { CATALOG_SCENE, type CatalogScene } from "$components/catalogScene.js";
  import Icon from "$components/Icon.svelte";
  import Sheet from "$components/Sheet.svelte";
  import TitleChapters from "$components/TitleChapters.svelte";
  import TitleChildren from "$components/TitleChildren.svelte";
  import TitleCredits from "$components/TitleCredits.svelte";
  import TitleFacts from "$components/TitleFacts.svelte";
  import TitleMark from "$components/TitleMark.svelte";
  import { endsAtNow } from "$lib/clock.svelte.js";
  import { idInputs, mergeIds } from "$lib/externalIds.js";
  import { DISCOVER_TITLE } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import { canRequest, discovery, onWatchlist, openRequest, requestFor, toggleWatchlist, watchable } from "$lib/requests.svelte.js";
  import { missingLine, requestMissingLabel, seasonEntries, toRequest } from "$lib/seasons.js";
  import type { DiscoverTitle } from "$lib/types.js";
  import { openReport, REPORTABLE, reporting } from "$lib/reports.svelte.js";
  import { revealSection } from "$lib/reveal.js";
  import { chip, color, GUTTER, motion, PAGE_WIDTH, PAGE_X, radius, richMotion, SCREEN, type, weight } from "../theme.js";

  let { work, editions, refetch }: { work: Work; editions: Edition[]; refetch: () => Promise<void> } = $props();
  const navigate = useNavigate();
  const location = useLocation();
  const scene = getContext<CatalogScene | undefined>(CATALOG_SCENE);
  const HERO_HEIGHT = 760;
  const ACTIONS_Y = 596;
  const PICKER_HEIGHT = 64;
  /** Under the first row: room for a focused icon's name and Play's progress. */
  const ROW_GAP = 52;
  const TIP_WIDTH = 320;
  const tipFade = { alpha: motion.fast };
  const HERO_TOP = 72;
  const HERO_ART = 510;
  const POSTER_WIDTH = 340;
  const INFO_X = POSTER_WIDTH + 60;
  const INFO_WIDTH = PAGE_WIDTH - INFO_X - GUTTER;
  const ACTION_LIFT = 28;
  const PROGRESS_WIDTH = 220;
  const LOGO_WIDTH = 720;
  const LOGO_HEIGHT = 168;

  let pickedEdition = $state<string | null>(null);
  const edition = $derived(editions.find((item) => item.id === pickedEdition) ?? editions[0]);

  // Wait for the TV's capabilities before asking for versions in playback order.
  let here = $state.raw<ClientCapabilities | null | undefined>(undefined);
  $effect(() => {
    let stale = false;
    void playableHere().then((capabilities) => { if (!stale) here = capabilities; }, () => { if (!stale) here = null; });
    return () => { stale = true; };
  });
  const media = createQuery(MEDIA_FILES, () => edition && here !== undefined ? { edition: edition.id, bestFor: here } : null);
  const files = $derived(media.data()?.mediaFiles ?? []);
  let pickedFile = $state<string | null>(null);
  const file = $derived(files.find((item) => item.id === pickedFile) ?? files[0]);
  const audioStreams = $derived(file?.probe?.audio ?? []);
  const subtitleTracks = $derived(file?.subtitleTracks ?? []);
  let pickedAudio = $state.raw<{ fileId: string; index: number } | null>(null);
  let pickedSubtitle = $state.raw<{ fileId: string; index: number | null } | null>(null);
  const audio = $derived(pickedAudio && pickedAudio.fileId === file?.id ? pickedAudio.index : preferredAudio(audioStreams, app.playbackPrefs));
  const subtitle = $derived(pickedSubtitle && pickedSubtitle.fileId === file?.id ? pickedSubtitle.index : preferredSubtitle(subtitleTracks, app.playbackPrefs));
  const chosenAudio = $derived(audioStreams[audio ?? 0]);
  const subtitleShown = $derived(subtitle == null ? "Subtitles off" : subtitleChoices(subtitleTracks).find((choice) => choice.value === String(subtitle))?.label ?? "Subtitles");
  const audioShown = $derived(audioChoices(audioStreams)[audio ?? 0]?.label ?? "Audio");

  const parent = createQuery(WORK_CRUMB, () => work.parentId ? { id: work.parentId } : null);
  const season = $derived(work.kind === "EPISODE" && work.parentId !== work.seriesId ? work.parentId : null);
  const show = $derived(work.kind === "EPISODE" || work.kind === "SEASON" ? work.seriesId : null);
  const art = $derived(latest(work));
  const indexing = $derived(art.indexing);
  let wasIndexing = false;
  $effect(() => {
    if (wasIndexing && !indexing) void untrack(refetch);
    wasIndexing = !!indexing;
    if (indexing) return watchIndexing(work.id);
  });
  const backdrop = $derived(pickImage(art.images, "backdrop") ?? pickImage(parent.data()?.work?.images, "backdrop"));
  $effect(() => {
    const route = location();
    if (route.pathname === `/works/${work.id}`) scene?.backdrop(route.key, backdrop);
  });
  const posterHeight = $derived(work.kind === "EPISODE" ? 191 : HERO_ART);
  const posterKind = $derived(work.kind === "EPISODE" ? "thumb" : "poster");
  const posterWork = $derived(pickImage(art.images, posterKind) ? art : { ...art, images: parent.data()?.work?.images });
  const poster = $derived(posterKind === "poster" && work.kind !== "PHOTO" && location().pathname === `/works/${work.id}`
    ? { route: location().key, work: work.id } : undefined);

  const known = $derived(userDataOf(work));
  const resumeMs = $derived(resumeMsOf(known));
  const playable = $derived(isPlayable(work));
  const episodic = $derived(work.kind === "SERIES" || work.kind === "SEASON");
  const length = $derived(edition?.runtimeMs ?? work.runtimeMs ?? 0);
  const progress = $derived(length ? Math.min(1, resumeMs / length) : 0);
  const pickers = $derived(editions.length > 1 || (playable && (files.length > 1 || audioStreams.length > 1 || subtitleTracks.length > 0)));
  const actionsHeight = $derived(76 + ROW_GAP + (pickers ? PICKER_HEIGHT : 0));
  const heroHeight = $derived(Math.max(HERO_HEIGHT, ACTIONS_Y + actionsHeight + 36));
  const genres = $derived(work.tags?.filter((tag) => tag.namespace === "genre").map((tag) => tag.display).slice(0, 4) ?? []);
  const parental = $derived(work.tags?.find((tag) => tag.namespace === "parental")?.display);
  const meta = $derived([subtitleFor(work) !== String(work.year) ? subtitleFor(work) : "", work.year, runtime(length), parental].filter(Boolean).join("  ·  "));
  const badges = $derived(playable ? techBadges(file?.probe, chosenAudio) : []);
  const ends = $derived(playable && length ? endsAtNow(length - resumeMs) : "");
  const stops = $derived.by(() => {
    const chapters = edition?.trickplay?.chapterCues?.length ? edition.trickplay.chapterCues : edition?.chapters;
    return chapters?.length ? chapterStops(chapters, !!edition?.trickplay?.sheets?.length, edition?.runtimeMs) : [];
  });
  const facts = $derived.by(() => {
    const video = file?.probe?.video;
    if (!video) return [];
    const fps = video.frame_rate ? ` @ ${Number(video.frame_rate).toFixed(3).replace(/\.?0+$/, "")} fps` : "";
    const rows: [string, string | null | undefined][] = [
      ["Video", [codecName(probedCodec(video)), profileName(video.profile), levelName(video.codec, video.level)].filter(Boolean).join(" · ")],
      ["Resolution", video.width && video.height ? `${video.width} × ${video.height}${fps}` : null],
      ["Dynamic range", dynamicRange(video) || "SDR"],
      ["Bit depth", video.bit_depth ? `${video.bit_depth}-bit${video.pixel_format ? ` · ${String(video.pixel_format).toUpperCase()}` : ""}` : null],
      ["Audio", chosenAudio ? audioFormat(chosenAudio) : null],
      ["Container", file?.container?.toUpperCase()],
      ["File size", bytes(file?.sizeBytes)],
    ];
    if (work.ratings?.length) for (const rating of work.ratings) rows.push([rating.name, `${rating.display}${rating.outOf ?? ""}`]);
    else if (work.communityRating) rows.push(["Community score", `${work.communityRating.toFixed(1)}/10`]);
    return rows.filter((row): row is [string, string] => !!row[1]);
  });

  let upNext = $state.raw<UpNext | null>(null);
  let nextReady = $state(false);
  let actions: ElementNode | undefined;
  let tipId = $state<IconAction>();

  function playNext() {
    if (upNext) void playWork(upNext.work);
    else if (nextReady) toast(`“${work.title}” has nothing to play yet.`);
  }

  function clearProgress() {
    actions?.searchChildrenById("title-watched")?.setFocus();
    void markWatched(work, false);
  }
  let marks = $state.raw<SmartMarks>(NO_MARKS);
  const listable = $derived(watchable(work) ? { kind: work.kind, title: work.title, year: work.year, externalIds: work.externalIds ?? [] } : null);
  const saved = $derived(!!listable && onWatchlist(listable));

  // What the discovery provider knows of a library series: the seasons it lacks, to request.
  let outside = $state.raw<DiscoverTitle | null>(null);
  $effect(() => {
    outside = null;
    if (work.kind !== "SERIES" || !discovery.enabled) return;
    let stale = false;
    const ids = idInputs(work.externalIds ?? []);
    if (!ids.length) return;
    void request(DISCOVER_TITLE, { kind: "SERIES", ids })
      .then((data) => { if (!stale) outside = data.discoverTitle; }, () => {});
    return () => { stale = true; };
  });
  // The seasons the library lacks, by the server's count: a line under the
  // overview, and a button beside Play that asks for them all at once.
  const outsideItem = $derived(outside ? { ...outside.item, externalIds: mergeIds(work.externalIds, outside.item.externalIds) } : null);
  const seriesRequest = $derived(outside ? requestFor({ ...outside.item, request: outside.item.request }) : null);
  const provided = $derived(outside ? seasonEntries(outside.seasons, [], seriesRequest) : []);
  const missingSummary = $derived(missingLine(provided));
  const askFor = $derived(outsideItem && canRequest("SERIES") ? toRequest(provided) : []);
  const canMark = $derived(canSmartMark(work));
  const actionLabels = $derived({
    "title-restart": RESTART_LABEL,
    "title-favorite": favoriteLabel(known),
    "title-watched": known?.played ? UNWATCHED_LABEL : WATCHED_LABEL,
    "title-unwatched": UNWATCHED_LABEL,
    "title-mark": smartMarkTip(marks, false),
    "title-mark-here": smartMarkTip(marks, true),
    "title-season": parent.data()?.work?.title ? `Go to ${parent.data()?.work?.title}` : "Go to season",
    "title-show": work.kind === "SEASON" && parent.data()?.work?.title ? `Go to ${parent.data()?.work?.title}` : "Go to show",
    "title-watchlist": saved ? "Remove from watchlist" : "Add to watchlist",
    "title-report": "Report a problem",
  });
  type IconAction = keyof typeof actionLabels;
  $effect(() => {
    if (!canMark) return;
    let stale = false;
    void loadSmartMarks(work.id).then((now) => { if (!stale) marks = now; }, () => {});
    return () => { stale = true; };
  });

  function toggleMark(thisTv: boolean) {
    void toggleSmartMark(work.id, thisTv, marks).then((now) => { if (now) marks = now; });
  }

  function start(fromStart: boolean, stop?: Stop) {
    void playWork(work, { editionId: edition?.id, mediaFileId: file?.id, audioStream: file ? audio : undefined, subtitleIndex: file ? subtitle : undefined, fromStart, positionMs: stop?.positionMs });
  }

  interface Picker {
    title: string;
    choices: { value: string; label: string; hint?: string }[];
    value: string;
    pick: (value: string) => void;
  }
  let sheet = $state.raw<Picker | null>(null);
  $effect.pre(() => { if (player.current && sheet) sheet = null; });

  function openPicker(kind: "edition" | "version" | "audio" | "subtitle") {
    const fileId = file?.id;
    switch (kind) {
      case "edition": sheet = { title: "Edition", choices: editions.map((item) => ({ value: item.id, label: editionLabel(item) })), value: edition?.id ?? "", pick: (id) => { pickedEdition = id; pickedFile = null; pickedAudio = null; pickedSubtitle = null; } }; break;
      case "version": sheet = { title: "Version", choices: files.map((item) => ({ value: item.id, label: fileLabel(item) })), value: fileId ?? "", pick: (id) => { pickedFile = id; if (id !== fileId) { pickedAudio = null; pickedSubtitle = null; } } }; break;
      case "audio": if (fileId) sheet = { title: "Audio", choices: audioChoices(audioStreams), value: String(audio ?? 0), pick: (value) => { pickedAudio = { fileId, index: Number(value) }; } }; break;
      case "subtitle": if (fileId) sheet = { title: "Subtitles", choices: subtitleChoices(subtitleTracks), value: subtitle == null ? "off" : String(subtitle), pick: (value) => { pickedSubtitle = { fileId, index: value === "off" ? null : Number(value) }; } }; break;
    }
  }
</script>

{#snippet iconAction(id: IconAction, icon: string, onPress: () => void, primary = false, autofocus = false)}
  <View {id} width={76} height={76} forwardFocus={0}
    onFocusChanged={(has) => { if (has) tipId = id; else if (tipId === id) tipId = undefined; }}>
    <Button label={actionLabels[id]} {icon} {onPress} {primary} {autofocus} iconOnly height={76} />
    <!-- Names itself underneath while focused, as the player's buttons do. -->
    <text x={(76 - TIP_WIDTH) / 2} y={76 + 14} width={TIP_WIDTH} contain="width" maxLines={1} textAlign="center"
      fontSize={22} fontWeight={weight.semibold} color={color.text2} alpha={tipId === id ? 1 : 0}
      transition={richMotion() ? tipFade : undefined} skipFocus>{actionLabels[id]}</text>
  </View>
{/snippet}

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  <!-- The details stay in view while the focused card below them is on screen. -->
  <Column id="title-content" width={PAGE_WIDTH} height={SCREEN.height} scroll="always" gap={8}
    onSelectedChanged={(index, column, section) => index > 0 && revealSection(column, section)}>
    <view width={PAGE_WIDTH} height={heroHeight} forwardFocus={0}>
      <view x={INFO_X - ACTION_LIFT} y={ACTIONS_Y - ACTION_LIFT} width={INFO_WIDTH + ACTION_LIFT} height={actionsHeight + 2 * ACTION_LIFT} clipping forwardFocus={0}>
        <Column x={ACTION_LIFT} y={ACTION_LIFT} width={INFO_WIDTH} height={actionsHeight} gap={ROW_GAP} scroll="none">
        <Row ref={(node) => { actions = node; }} width={INFO_WIDTH} height={76} gap={18}
          scroll="auto" endOffset={GUTTER + ACTION_LIFT}>
          {#if playable}
            <Button id="title-play" height={76} label={player.preparing === work.id ? "Starting…" : playLabel(resumeMs)} icon="play" primary autofocus onPress={() => start(false)} />
            {#if offersResume(resumeMs)}
              {@render iconAction("title-restart", "clock-counter-clockwise", () => start(true))}
            {/if}
          {:else if episodic}
            <Button id="title-play" height={76} label={upNext ? upNextLabel(upNext) : "Play"} icon="play" primary autofocus onPress={playNext} />
          {/if}
          {#if askFor.length && outsideItem}
            {@const item = outsideItem}
            <Button id="title-request-missing" height={76} label={requestMissingLabel(askFor.length)} icon="plus" onPress={() => openRequest(item, askFor)} />
          {/if}
          {@render iconAction("title-favorite", known?.favorite ? "heart-fill" : "heart", () => { void setFavorite(work, !known?.favorite); }, false, !playable && !episodic)}
          {@render iconAction("title-watched", known?.played ? "check-circle" : "check", () => { void markWatched(work, !known?.played); })}
          {#if canMarkUnwatched(known) && !known?.played}
            {@render iconAction("title-unwatched", "eye-slash", clearProgress)}
          {/if}
          {#if canMark}
            {@render iconAction("title-mark", "sparkle", () => toggleMark(false), marks.device)}
            {@render iconAction("title-mark-here", "television", () => toggleMark(true), marks.here)}
          {/if}
          {#if season}
            {@render iconAction("title-season", "list-numbers", () => navigate(`/works/${season}`))}
          {/if}
          {#if show}
            {@render iconAction("title-show", "television-simple", () => navigate(`/works/${show}`))}
          {/if}
          {#if listable}
            {@const entry = listable}
            {@render iconAction("title-watchlist", saved ? "bookmark-simple-fill" : "bookmark-simple", () => { void toggleWatchlist(entry); })}
          {/if}
          {#if reporting.allowed && REPORTABLE.includes(work.kind)}
            {@render iconAction("title-report", "flag", () => openReport({ work, editionId: edition?.id, mediaFileId: file?.id, version: file ? fileLabel(file) : null }))}
          {/if}
        </Row>
        {#if pickers}
          <!-- What plays, under Play, as the web's track pickers are: each shows its current choice. -->
          <Row width={INFO_WIDTH} height={PICKER_HEIGHT} gap={14} scroll="auto" endOffset={GUTTER + ACTION_LIFT}>
            {#if playable && subtitleTracks.length}<Button height={PICKER_HEIGHT} quiet label={subtitleShown} announce={`Subtitles, ${subtitleShown}`} icon={subtitle == null ? "subtitles" : "subtitles-fill"} onPress={() => openPicker("subtitle")} />{/if}
            {#if playable && audioStreams.length > 1}<Button height={PICKER_HEIGHT} quiet label={audioShown} announce={`Audio, ${audioShown}`} icon="translate" onPress={() => openPicker("audio")} />{/if}
            {#if playable && files.length > 1}<Button height={PICKER_HEIGHT} quiet label={file ? fileLabel(file) : "Version"} announce={`Version, ${file ? fileLabel(file) : ""}`} icon="film-strip" onPress={() => openPicker("version")} />{/if}
            {#if editions.length > 1}<Button height={PICKER_HEIGHT} quiet label={edition?.name || "Edition"} announce={`Edition, ${edition?.name ?? ""}`} icon="stack" onPress={() => openPicker("edition")} />{/if}
          </Row>
        {/if}
        </Column>
      </view>
      <view y={HERO_TOP + HERO_ART - posterHeight} width={POSTER_WIDTH} height={posterHeight} skipFocus>
        <Artwork work={posterWork} kind={posterKind} {poster} width={POSTER_WIDTH} height={posterHeight} />
      </view>
      <view x={INFO_X} y={HERO_TOP} width={INFO_WIDTH} height={HERO_ART} display="flex" flexDirection="column" justifyContent="flexEnd" gap={14} skipFocus>
        <text fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>{titleCase(work.kind).toUpperCase()}</text>
        <TitleMark {work} width={Math.min(LOGO_WIDTH, INFO_WIDTH)} height={LOGO_HEIGHT} lineHeight={84} fontSize={72} fixed={false} />
        <view width={INFO_WIDTH} height={36} display="flex" gap={14} alignItems="center">
          {#if work.communityRating}
            <Icon name="star" size={28} color={color.warning} />
            <text fontSize={type.caption} fontWeight={weight.semibold} color={color.warning}>{work.communityRating.toFixed(1)}</text>
          {/if}
          <text fontSize={type.caption} fontWeight={weight.semibold} color={color.text2}>{meta}</text>
          {#if ends}
            <text fontSize={type.caption} fontWeight={weight.semibold} color={color.text3}>{ends}</text>
          {/if}
        </view>
        {#if genres.length}
          <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text3}>{genres.join(" · ")}</text>
        {/if}
        {#if badges.length}
          <view width={INFO_WIDTH} height={chip.compact.line + 2 * chip.compact.insetY} display="flex" gap={10}>
            {#each badges as badge}
              <Chip label={badge} shape="square" look="outline" />
            {/each}
          </view>
        {/if}
        {#if work.tagline}
          <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.body} fontWeight={weight.semibold}>{work.tagline}</text>
        {/if}
        <text width={1180} contain="width" maxLines={work.tagline || missingSummary ? 2 : 3} lineHeight={40} fontSize={type.body} color={color.text2}>{work.overview ?? ""}</text>
        {#if missingSummary}
          <view width={INFO_WIDTH} height={34} display="flex" gap={12} alignItems="center">
            <Icon name="circle-half" size={28} color={color.warning} />
            <text width={INFO_WIDTH - 40} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={color.text}>{missingSummary}</text>
          </view>
        {/if}
      </view>
      {#if playable && progress > 0}
        <view x={INFO_X + 28} y={ACTIONS_Y + 76 + 12} width={PROGRESS_WIDTH} height={6} borderRadius={3} color={color.surface3} skipFocus>
          <view width={PROGRESS_WIDTH * progress} height={6} borderRadius={3} color={color.accent} />
        </view>
      {/if}
    </view>
    {#if episodic || work.kind === "ARTIST" || work.kind === "ALBUM"}
      <TitleChildren {work} onUpNext={(next) => { upNext = next; nextReady = true; }}
        outside={outside && outsideItem ? { item: outsideItem, seasons: outside.seasons, request: seriesRequest } : null} />
    {/if}
    {#if stops.length}
      <TitleChapters {stops} trick={edition?.trickplay} onChoose={(stop) => start(false, stop)} />
    {/if}
    {#if work.credits?.length}
      <TitleCredits credits={work.credits} />
    {/if}
    {#if facts.length}
      <TitleFacts {facts} />
    {/if}
  </Column>
  {#if work.kind === "PHOTO"}
    <view x={PAGE_WIDTH - 900} y={140} width={820} height={800} skipFocus>
      <Artwork work={art} width={820} height={800} />
    </view>
  {/if}
</view>

{#if sheet}
  {@const open = sheet}
  <!-- Rows with the pick ticked and each track's detail, as the player's menus show them. -->
  <Sheet title={open.title} choices={open.choices} value={open.value}
    onPick={(value) => { open.pick(value); sheet = null; }} onDismiss={() => { sheet = null; }} />
{/if}
