<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { getContext } from "svelte";
  import { Column, Row } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { runtime } from "$format";
  import { confirm } from "$lib/actionSheet.svelte.js";
  import { idInputs, parseIdSegment } from "$lib/externalIds.js";
  import { DISCOVER, DISCOVER_TITLE } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { canRequest, cancelRequest, discovery, ensureWatchlist, onWatchlist, openRequest, requestFor, requestNote, statusLabel, toggleWatchlist } from "$lib/requests.svelte.js";
  import { missingLine, requestMissingLabel, seasonEntries, toRequest, type SeasonEntry } from "$lib/seasons.js";
  import { showActions } from "$lib/actionSheet.svelte.js";
  import type { DiscoverItem } from "$lib/types.js";
  import Artwork from "$components/Artwork.svelte";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import { CATALOG_SCENE, type CatalogScene } from "$components/catalogScene.js";
  import Icon from "$components/Icon.svelte";
  import DiscoverCast from "$components/discover/DiscoverCast.svelte";
  import DiscoverRail from "$components/discover/DiscoverRail.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import SeasonRail from "$components/SeasonRail.svelte";
  import StatusChip from "$components/StatusChip.svelte";
  import { color, GUTTER, PAGE_WIDTH, PAGE_X, radius, SCREEN, type, weight } from "$theme";

  let { params, location }: RouteProps = $props();
  const navigate = useNavigate();
  const scene = getContext<CatalogScene | undefined>(CATALOG_SCENE);
  const kind = $derived(params.kind === "series" ? "SERIES" as const : "MOVIE" as const);
  const ids = $derived(parseIdSegment(params.id));
  const detail = createQuery(DISCOVER_TITLE, () => (ids ? { kind, ids } : null));
  const title = $derived(detail.data()?.discoverTitle);
  const item = $derived(title?.item);
  const series = $derived(kind === "SERIES");
  $effect(() => { ensureWatchlist(); });

  const HERO_HEIGHT = 760;
  const HERO_TOP = 72;
  const POSTER_WIDTH = 340;
  const POSTER_HEIGHT = 510;
  const INFO_X = POSTER_WIDTH + 60;
  const INFO_WIDTH = PAGE_WIDTH - INFO_X - GUTTER;

  const art = $derived(item ? { kind: item.kind, images: item.posterUrl ? [{ kind: "PRIMARY", url: item.posterUrl }] : [] } : null);
  const req = $derived(item ? requestFor(item) : null);
  const saved = $derived(item ? onWatchlist(item) : false);
  const requestable = $derived(!!item && canRequest(item.kind) && title?.availability !== "FULL");
  const HOLDING = { FULL: "In your library", PARTIAL: "Partly in your library", NONE: "Not in your library" } as const;
  const directors = $derived([...new Set((title?.crew ?? []).filter((person) => /^(Director|Creator)$/.test(person.role ?? "")).map((person) => person.name))]);
  const meta = $derived(title && item ? [item.year, runtime(title.runtimeMs), series && title.seasons.length ? `${title.seasons.filter((season) => season.number > 0).length} seasons` : "", title.status, title.certification].filter(Boolean).join("  ·  ") : "");
  const note = $derived.by(() => {
    if (req) return requestNote(req);
    if (!item?.work && item && !canRequest(item.kind)) return discovery.acquisition ? `You can’t request ${series ? "series" : "films"} here.` : "Requests aren’t set up on this server.";
    return "";
  });

  // Seasons as one row of cards, and what of them is still to ask for.
  const entries = $derived(series && title ? seasonEntries(title.seasons, [], req) : []);
  const partly = $derived(title?.availability === "PARTIAL");
  const missingSummary = $derived(partly ? missingLine(entries) : "");
  const askFor = $derived(partly && requestable ? toRequest(entries) : []);

  function pickSeason(entry: SeasonEntry) {
    const shown = item;
    if (!shown) return;
    const ask = requestable && !entry.requested && entry.state !== "full";
    const library = shown.work ? `/works/${shown.work.id}` : null;
    if (entry.state === "partial" && ask && library) {
      showActions({ title: entry.label, subtitle: `${entry.have} of ${entry.of} episodes in your library`, choices: [
        { value: "library", label: "Watch in your library" },
        { value: "request", label: `Request the rest of season ${entry.number}` },
      ], pick: (value) => { if (value === "library") navigate(library); else openRequest(shown, [entry.number]); } });
    } else if ((entry.state === "full" || entry.state === "partial") && library) navigate(library);
    else if (ask) openRequest(shown, [entry.number]);
    else if (entry.requested && req) {
      showActions({ title: entry.label, subtitle: `Requested · ${statusLabel(req)}`, choices: [{ value: "requests", label: "Go to my requests" }], pick: () => navigate("/requests") });
    }
  }

  $effect(() => {
    const url = item?.backdropUrl ?? item?.posterUrl;
    scene?.backdrop(location.key, url ? `${mediaUrl(url)}?size=full` : null);
  });

  // Like this, from the provider, once the page is up.
  let similar = $state.raw<DiscoverItem[]>([]);
  $effect(() => {
    similar = [];
    if (!item) return;
    let stale = false;
    // Every id the provider gave, not only the one in the address.
    void request(DISCOVER, { kind, list: "RECOMMENDED", input: { ids: idInputs(item.externalIds), query: null }, page: 1 })
      .then((data) => { if (!stale) similar = data.discover.items; }, () => {});
    return () => { stale = true; };
  });

  function withdraw() {
    const open = req;
    if (open) confirm("Withdraw your request?", `${open.title} stops being looked for. Anything already downloaded stays.`, "Withdraw", () => void cancelRequest(open));
  }
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  {#if !ids}
    <CatalogState y={380} error title="This title is out of reach" detail="Its address doesn’t name a title." />
  {:else if !title && (detail.error() || (!detail.fetching() && !title))}
    {#if discovery.loaded && !discovery.enabled}
      <CatalogState y={380} icon="compass" title="Discover is off" detail="Titles outside the library show only while an administrator has Discover turned on." />
    {:else}
      <CatalogState y={380} error title="Couldn’t open this title" detail={detail.error() || undefined} action={detail.refetch} />
    {/if}
  {:else if !title || !item || !art}
    <view y={HERO_TOP} width={POSTER_WIDTH} height={POSTER_HEIGHT} borderRadius={radius.m} color={color.surface2} skipFocus />
    <view x={INFO_X} y={430} width={680} height={66} borderRadius={radius.s} color={color.surface2} skipFocus />
    <view x={INFO_X} y={520} width={910} height={62} borderRadius={radius.s} color={color.surface2} skipFocus />
    <view x={INFO_X} y={596} width={220} height={76} borderRadius={radius.l} color={color.surface2} skipFocus />
  {:else}
    {@const shown = item}
    <Column id="discover-title" width={PAGE_WIDTH} height={SCREEN.height} scroll="always" gap={8}>
      <view width={PAGE_WIDTH} height={HERO_HEIGHT} forwardFocus={0}>
        <view x={INFO_X - 28} y={590} width={INFO_WIDTH + 28} height={92} clipping forwardFocus={0}>
          <Row x={28} y={6} width={INFO_WIDTH} height={80} gap={18} scroll="auto">
            {#if shown.work}
              <Button id="discover-watch" height={76} label="Watch in your library" icon="play" primary autofocus onPress={() => navigate(`/works/${shown.work!.id}`)} />
            {/if}
            {#if askFor.length && !req}
              <Button id="discover-request-missing" height={76} label={requestMissingLabel(askFor.length)} icon="plus" autofocus={!shown.work} onPress={() => openRequest(shown, askFor)} />
            {/if}
            {#if req}
              {#if series && requestable}
                <Button id="discover-request" height={76} label="Request more" icon="plus" autofocus={!shown.work} onPress={() => openRequest(shown)} />
              {/if}
              {#if req.canCancel}
                <Button id="discover-withdraw" height={76} label="Withdraw request" icon="x" autofocus={!shown.work && !(series && requestable)} onPress={withdraw} />
              {/if}
            {:else if requestable}
              {#if !askFor.length}
                <Button id="discover-request" height={76} label={series ? "Request series" : "Request"} icon="plus" primary autofocus={!shown.work} onPress={() => openRequest(shown)} />
              {/if}
            {/if}
            <Button id="discover-watchlist" height={76} label={saved ? "On your watchlist" : "Add to watchlist"} icon={saved ? "bookmark-simple-fill" : "bookmark-simple"}
              autofocus={!shown.work && !requestable && !req?.canCancel} onPress={() => void toggleWatchlist(shown)} />
          </Row>
        </view>
        <view y={HERO_TOP} width={POSTER_WIDTH} height={POSTER_HEIGHT} skipFocus>
          <Artwork work={art as never} width={POSTER_WIDTH} height={POSTER_HEIGHT} />
        </view>
        <view x={INFO_X} y={HERO_TOP} width={INFO_WIDTH} height={POSTER_HEIGHT} display="flex" flexDirection="column" justifyContent="flexEnd" gap={14} skipFocus>
          <view width={INFO_WIDTH} height={30} display="flex" gap={12}>
            <text fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>{series ? "SERIES  ·" : "FILM  ·"}</text>
            <text fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={title.availability === "FULL" ? color.success : title.availability === "PARTIAL" ? color.warning : color.text3}>{HOLDING[title.availability].toUpperCase()}</text>
          </view>
          <ScriptText width={INFO_WIDTH} maxLines={2} lineHeight={84} fontSize={72} fontWeight={weight.bold} text={shown.title} alternatives={[shown.originalTitle]} />
          <view width={INFO_WIDTH} height={36} display="flex" gap={14} alignItems="center">
            {#if shown.rating}
              <Icon name="star" size={28} color={color.warning} />
              <text fontSize={type.caption} fontWeight={weight.semibold} color={color.warning}>{shown.rating.toFixed(1)}</text>
            {/if}
            <text fontSize={type.caption} fontWeight={weight.semibold} color={color.text2}>{meta}</text>
          </view>
          {#if shown.genres.length}
            <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text3}>{shown.genres.join(" · ")}</text>
          {/if}
          {#if title.tagline}
            <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.body} fontWeight={weight.semibold}>{title.tagline}</text>
          {/if}
          <text width={1180} contain="width" maxLines={title.tagline || missingSummary ? 2 : 3} lineHeight={40} fontSize={type.body} color={color.text2}>{shown.overview ?? ""}</text>
          {#if directors.length}
            <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>{`${series ? "Created by" : "Directed by"} ${directors.join(", ")}`}</text>
          {/if}
          {#if missingSummary}
            <view width={INFO_WIDTH} height={34} display="flex" gap={12} alignItems="center">
              <Icon name="circle-half" size={28} color={color.warning} />
              <text width={INFO_WIDTH - 40} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={color.text}>{missingSummary}</text>
            </view>
          {/if}
        </view>
        {#if req || note}
          <view x={INFO_X} y={700} width={INFO_WIDTH} height={40} display="flex" gap={18} alignItems="center" skipFocus>
            {#if req}<StatusChip request={req} size="regular" />{/if}
            {#if note}<text height={40} lineHeight={40} fontSize={type.caption} color={color.text2}>{note}</text>{/if}
          </view>
        {/if}
      </view>
      {#if series && entries.length}
        <SeasonRail id="discover-seasons" {entries} request={req} onPick={pickSeason} />
      {/if}
      {#if title.cast.length}
        <DiscoverCast cast={title.cast} />
      {/if}
      {#if similar.length}
        <DiscoverRail id="discover-similar" title="More like this" items={similar} />
      {/if}
    </Column>
  {/if}
</view>
