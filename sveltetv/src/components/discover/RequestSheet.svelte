<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Row } from "svelte-tv-native";
  import { idInputs } from "$lib/externalIds.js";
  import { DISCOVER_TITLE, REQUEST_MEDIA, REQUEST_POLICY } from "$lib/graphql/documents.js";
  import type { ResultOf } from "$lib/graphql/document.js";
  import { request } from "$lib/graphql.svelte.js";
  import { closeRequest, discovery, noteRequest, requestDialog, type Requestable } from "$lib/requests.svelte.js";
  import type { DiscoverSeason } from "$lib/types.js";
  import { toast } from "$lib/ui.svelte.js";
  import Button from "$components/Button.svelte";
  import KeyboardSheet from "$components/keyboard/KeyboardSheet.svelte";
  import SettingsRow from "$components/SettingsRow.svelte";
  import Sheet from "$components/Sheet.svelte";
  import { color, SHEET_PAD, SHEET_WIDTH, type } from "$theme";

  /** The request dialog, as a sheet a remote works down: quality, seasons, a note, Request. */
  let { item, seasons: picked }: { item: Requestable; seasons: number[] | null } = $props();
  const width = SHEET_WIDTH - 2 * SHEET_PAD;
  const series = $derived(item.kind === "SERIES");
  let policy = $state.raw<ResultOf<typeof REQUEST_POLICY>["requestPolicy"] | null>(null);
  let seasons = $state.raw<DiscoverSeason[]>([]);
  let anime = $state(false);
  let loading = $state(true);
  let error = $state("");
  let saving = $state(false);
  let typing = $state(false);
  // svelte-ignore state_referenced_locally
  let form = $state({ quality: "STANDARD" as "STANDARD" | "UHD", all: !picked?.length, seasons: picked ?? [], future: true, comment: "" });

  $effect(() => {
    let stale = false;
    Promise.all([
      request(REQUEST_POLICY).then((data) => data.requestPolicy),
      series ? request(DISCOVER_TITLE, { kind: "SERIES", ids: idInputs(item.externalIds) }).then((data) => data.discoverTitle) : null,
    ]).then(([nextPolicy, title]) => {
      if (stale) return;
      policy = nextPolicy;
      seasons = title?.seasons ?? [];
      anime = !!title?.anime;
      loading = false;
    }, (cause) => {
      if (stale) return;
      loading = false;
      error = cause instanceof Error ? cause.message : String(cause);
    });
    return () => { stale = true; };
  });

  const uhd = $derived(discovery.canRequestUhd && !!policy?.requestUhd);
  const approves = $derived(policy && (form.quality === "UHD" ? policy.autoApproveUhd : series ? policy.autoApproveSeries : policy.autoApproveMovies));
  const quota = $derived(policy && !policy.unlimited ? (series ? policy.seriesQuota : policy.movieQuota) : null);
  const shown = $derived(seasons.filter((season) => season.number > 0 || season.availability !== "FULL"));
  const held = (season: DiscoverSeason) => season.availability === "FULL";
  const wanted = $derived(shown.filter((season) => !held(season)));
  // "All seasons" is on whenever every season still wanted is picked, however they were picked.
  // Specials don't hold it back: a whole-series request is every regular season.
  const regular = $derived(wanted.filter((season) => season.number > 0));
  const all = $derived(form.all || (regular.length > 0 && regular.every((season) => form.seasons.includes(season.number))));
  const chosen = $derived(form.all ? wanted.map((season) => season.number) : form.seasons);
  const ready = $derived(!loading && !error && (!series || all || form.seasons.length > 0));
  const note = $derived(!policy ? "" : `${approves ? "It’s fetched without waiting for approval." : "An administrator approves it before it’s fetched."}${quota != null ? ` You can request ${quota} ${series ? "series" : quota === 1 ? "film" : "films"} every ${policy.quotaDays} ${policy.quotaDays === 1 ? "day" : "days"}.` : ""}`);

  function toggle(number: number) {
    const base = chosen;
    form.all = false;
    form.seasons = base.includes(number) ? base.filter((other) => other !== number) : [...base, number].sort((a, b) => a - b);
  }

  function seasonNote(season: DiscoverSeason) {
    if (season.availability === "PARTIAL") return `${season.episodesInLibrary} of ${season.airedEpisodeCount ?? season.episodeCount} in your library`;
    if (held(season)) return "In your library";
    return `${season.episodeCount} ${season.episodeCount === 1 ? "episode" : "episodes"}`;
  }

  async function submit() {
    if (!ready || saving) return;
    // Closing hands the sheet a null item before it unmounts.
    const asked = item;
    saving = true;
    try {
      const input = {
        kind: item.kind,
        externalIds: idInputs(item.externalIds),
        title: item.title,
        year: item.year ?? null,
        quality: uhd ? form.quality : "STANDARD" as const,
        seasons: series && !all ? form.seasons : [],
        episodes: [],
        monitorFuture: series ? form.future : false,
        comment: form.comment.trim() || null,
        posterUrl: item.posterUrl ?? null,
        anime,
        language: item.originalLanguage ?? null,
      };
      const { joined, request: made } = (await request(REQUEST_MEDIA, { input })).requestMedia;
      noteRequest(made);
      closeRequest();
      if (joined) toast("Already requested — we’ll let you know too", "success");
      else if (made.status === "PENDING") toast(`Requested ${asked.title}. An administrator approves it first.`, "success");
      else toast(`Requested ${asked.title}`, "success");
    } catch (cause) {
      toast(cause instanceof Error ? cause.message : String(cause), "error");
    } finally {
      saving = false;
    }
  }

  const submitLabel = $derived(saving ? "Requesting…" : series && !loading && !all && form.seasons.length ? `Request ${form.seasons.length} ${form.seasons.length === 1 ? "season" : "seasons"}` : "Request");
</script>

<Sheet title={`Request ${item.title}`} subtitle={[item.year, series ? "Series" : "Film"].filter(Boolean).join(" · ")} note={note || undefined}
  page={loading ? "loading" : error ? "error" : "form"}
  onDismiss={() => { if (requestDialog.item === item) closeRequest(); }}>
  {#if error}
    <text {width} height={110} contain="width" maxLines={3} lineHeight={34} fontSize={type.caption} color={color.danger} skipFocus>{error}</text>
  {:else if loading}
    {#each [0, 1, 2] as index (index)}
      <view {width} height={100} borderRadius={16} color={color.surface} skipFocus />
    {/each}
  {:else}
    {#if uhd}
      <SettingsRow id="request-quality" {width} label="Quality" value={form.quality === "UHD" ? "4K" : "Standard"} onPress={() => { form.quality = form.quality === "UHD" ? "STANDARD" : "UHD"; }} />
    {/if}
    {#if series}
      <SettingsRow id="request-all" {width} label="All seasons" autofocus
        detail={wanted.length && wanted.length < shown.length ? `The ${wanted.length} not in your library` : shown.length ? undefined : "No seasons are listed yet"}
        checked={all} onPress={() => { if (all) { form.all = false; form.seasons = []; } else form.all = true; }} />
      {#each shown as season, index (`${season.number}:${index}`)}
        <SettingsRow id={`request-season-${season.number}`} {width} label={season.title || (season.number ? `Season ${season.number}` : "Specials")}
          detail={seasonNote(season)} checked={held(season) || chosen.includes(season.number)} onPress={() => { if (!held(season)) toggle(season.number); }} />
      {/each}
      <SettingsRow id="request-future" {width} label="Future seasons" detail="Keep watching for seasons still to come" checked={form.future} onPress={() => { form.future = !form.future; }} />
    {/if}
    <SettingsRow id="request-comment" {width} label="Note for the administrator" value={form.comment || "Optional"} autofocus={!series} onPress={() => { typing = true; }} />
  {/if}
  <Row {width} height={80} gap={18} scroll="none">
    <Button id="request-submit" label={submitLabel} primary disabled={!ready || saving} height={76} onPress={() => void submit()} />
    <Button id="request-cancel" label="Cancel" height={76} autofocus={!!error || loading} onPress={closeRequest} />
  </Row>
</Sheet>

{#if typing}
  <KeyboardSheet title="Note for the administrator" detail={`About your request for ${item.title}`} value={form.comment} placeholder="Optional" max={500}
    onDone={(value) => { form.comment = value; typing = false; }} onDismiss={() => { typing = false; }} />
{/if}
