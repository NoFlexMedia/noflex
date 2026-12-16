<!-- SPDX-License-Identifier: AGPL-3.0-only -->

<script lang="ts">
  import { titleCase } from "$format";
  import { canMarkUnwatched, canSmartMark, editionLabel, episodesOf, favoriteLabel, fileLabel, loadSmartMarks, markWatched, NO_MARKS, offersResume, pickUpNext, playLabel, RESTART_LABEL, resumeMsOf, setFavorite, SMART_HERE_LABEL, SMART_MARK_LABEL, toggleSmartMark, UNWATCHED_LABEL, upNextLabel, versionsOf, WATCHED_LABEL, type SmartMarks, type UpNext } from "$lib/actions.svelte.js";
  import { cacheEpoch } from "$lib/graphql.svelte.js";
  import { latest } from "$lib/indexing.svelte.js";
  import { isPlayable, playWork, subtitleFor, type PlayOptions } from "$lib/playback.svelte.js";
  import { changeSetting, settings } from "$lib/settings.svelte.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import { userDataOf } from "$lib/watch.svelte.js";
  import { closeWorkMenu, openedWorkMenu, type WorkMenuEntry } from "$lib/workMenu.svelte.js";
  import Sheet, { type SheetChoice } from "$components/Sheet.svelte";

  let { entry, go }: { entry: WorkMenuEntry; go: (path: string) => void } = $props();
  const work = $derived(latest(entry.work));
  const known = $derived(userDataOf(work));
  const playable = $derived(isPlayable(work));
  const episodic = $derived(work.kind === "SERIES" || work.kind === "SEASON");
  const episode = $derived(work.kind === "EPISODE");
  const resumeMs = $derived(resumeMsOf(known));
  const season = $derived(episode && work.parentId !== work.seriesId ? work.parentId : null);
  const show = $derived(episode || work.kind === "SEASON" ? work.seriesId : null);
  const series = $derived(episode || work.kind === "SEASON" ? work.seriesTitle : null);
  const title = $derived(series ?? work.title);
  const subtitle = $derived([
    subtitleFor(work),
    series && !/^episode \d+$/i.test(work.title) ? work.title : "",
    episode || series ? "" : titleCase(work.kind),
  ].filter(Boolean).join(" · "));

  let upNext = $state.raw<UpNext | null>(null);
  let marks = $state.raw<SmartMarks>(NO_MARKS);
  let nextReady: Promise<UpNext | null> = Promise.resolve(null);
  let marksReady: Promise<SmartMarks> = Promise.resolve(NO_MARKS);
  let versions = $state.raw<(SheetChoice & Required<Pick<PlayOptions, "editionId" | "mediaFileId">>)[] | null>(null);
  let loadingVersions = $state(false);
  let selectedAction = $state("play");

  const actions = $derived.by(() => {
    const list: SheetChoice[] = [];
    if (playable || episodic) {
      list.push({ value: "play", id: "work-menu-play", label: episodic ? upNext ? upNextLabel(upNext) : "Play" : playLabel(resumeMs) });
    }
    if (playable) {
      if (offersResume(resumeMs)) list.push({ value: "restart", label: RESTART_LABEL });
      list.push({ value: "versions", label: loadingVersions ? "Finding versions…" : "Play version…", more: true });
    }
    if (!known?.played) list.push({ value: "watched", label: WATCHED_LABEL });
    if (canMarkUnwatched(known)) list.push({ value: "unwatched", label: UNWATCHED_LABEL, hint: known?.played ? undefined : "Forgets where you stopped" });
    list.push({ value: "favorite", label: favoriteLabel(known) });
    if (canSmartMark(work)) {
      list.push({ value: "smart", label: SMART_MARK_LABEL, hint: marks.device ? `For your devices: ${marks.deviceState}` : undefined, on: marks.device });
      list.push({ value: "smart-here", label: SMART_HERE_LABEL, hint: marks.here ? `For this TV: ${marks.hereState}` : undefined, on: marks.here });
    }
    if (season) list.push({ value: "season", label: "Go to season" });
    if (show) list.push({ value: "show", label: "Go to show" });
    list.push({ value: "title", label: "Go to title" });
    return list.map((item) => ({ ...item, on: item.on ?? false }));
  });

  $effect(() => {
    if (!settings.cardMenuKnown) changeSetting("cardMenuKnown", true);
  });

  $effect(() => {
    let stale = false;
    nextReady = episodic ? episodesOf(work).then(pickUpNext) : Promise.resolve(null);
    marksReady = canSmartMark(work) ? loadSmartMarks(work.id).catch(() => NO_MARKS) : Promise.resolve(NO_MARKS);
    void nextReady.then((next) => { if (!stale) upNext = next; }, () => {});
    void marksReady.then((now) => { if (!stale) marks = now; });
    return () => { stale = true; };
  });

  const isOpen = () => openedWorkMenu() === entry;

  function dismiss() {
    if (!isOpen()) return false;
    closeWorkMenu();
    return true;
  }

  function openVersions() {
    if (!isOpen() || loadingVersions) return;
    loadingVersions = true;
    const target = work;
    void attempt(async () => {
      const found = await versionsOf(target).catch((error: unknown) => {
        if (isOpen()) throw error;
        return [];
      });
      if (!isOpen()) return;
      const several = found.length > 1;
      const list = found.flatMap(({ edition, files }) => files.map((file) => ({
        value: file.id,
        editionId: edition.id,
        mediaFileId: file.id,
        label: several ? editionLabel(edition) : fileLabel(file),
        hint: several ? fileLabel(file) : undefined,
      })));
      if (!list.length) throw new Error(`“${target.title}” has nothing playable attached yet.`);
      versions = list;
    }).finally(() => { if (isOpen()) loadingVersions = false; });
  }

  function start(options?: PlayOptions) {
    const target = work;
    if (dismiss()) void playWork(target, options);
  }

  function play() {
    if (playable) { start(); return; }
    const { title } = work;
    const epoch = cacheEpoch();
    if (!dismiss()) return;
    void nextReady.then((next) => {
      if (cacheEpoch() !== epoch) return;
      if (next) void playWork(next.work);
      else toast(`“${title}” has nothing to play yet.`);
    }, () => { if (cacheEpoch() === epoch) toast(`“${title}” is out of reach.`, "error"); });
  }

  function watched(played: boolean) {
    const target = work;
    if (!dismiss()) return;
    void markWatched(target, played).then((done) => {
      if (done) toast(played ? "Marked as watched" : "Marked as unwatched", "success");
    });
  }

  function favorite() {
    const target = work;
    const added = !known?.favorite;
    if (!dismiss()) return;
    void setFavorite(target, added).then((done) => {
      if (done) toast(added ? "Added to favorites" : "Removed from favorites", "success");
    });
  }

  function smart(thisTv: boolean) {
    const { id } = work;
    const epoch = cacheEpoch();
    if (!dismiss()) return;
    void marksReady.then((now) => { if (cacheEpoch() === epoch) return toggleSmartMark(id, thisTv, now); });
  }

  function pick(value: string) {
    if (!isOpen()) return;
    if (versions) {
      const version = versions.find((item) => item.value === value);
      if (version) start({ editionId: version.editionId, mediaFileId: version.mediaFileId });
      return;
    }
    switch (value) {
      case "play": play(); break;
      case "restart": start({ fromStart: true }); break;
      case "versions": selectedAction = value; openVersions(); break;
      case "watched": watched(true); break;
      case "unwatched": watched(false); break;
      case "favorite": favorite(); break;
      case "smart": smart(false); break;
      case "smart-here": smart(true); break;
      case "season": if (season) go(`/works/${season}`); break;
      case "show": if (show) go(`/works/${show}`); break;
      case "title": go(`/works/${work.id}`); break;
    }
  }
</script>

<Sheet title={versions ? "Play version" : title} subtitle={versions ? title : subtitle}
  page={versions ? "versions" : "actions"} choices={versions ?? actions} value={versions ? "" : selectedAction}
  onPick={pick} onDismiss={() => { if (!isOpen()) return; if (versions) versions = null; else dismiss(); }} />
