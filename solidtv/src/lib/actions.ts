// SPDX-License-Identifier: AGPL-3.0-only
//
// What can be done to a title, shared by its page and the menu a card opens, so the
// two say and do the same: play or resume it, pick a version, mark it watched or
// not, favorite it, smart transcode it.

import { createSignal } from "solid-js";
import { timecode, versionLabel } from "$format";
import { MARK_FOR_SMART_TRANSCODING, MARK_PLAYED, MARK_UNPLAYED, MEDIA_FILES, SET_FAVORITE, SMART_MARKS_FOR_WORK, UNMARK_FOR_SMART_TRANSCODING, WORK_DETAIL } from "$lib/graphql/documents.js";
import { cached, request } from "$lib/graphql.js";
import { fetchChildren, playableHere, subtitleFor } from "$lib/playback.js";
import { thisDeviceId } from "$lib/session.js";
import type { Edition, MediaFile, SmartMarkState, UserData, Work } from "$lib/types.js";
import { attempt, toast } from "$lib/ui.js";
import { setUserData } from "$lib/watch.js";

// ---- playing ----------------------------------------------------------------

/** Progress under this plays from where it was without saying so, and offers no restart. */
const RESUME_AFTER_MS = 30_000;

/** Where Play picks up: nothing once it's been watched. */
export const resumeMsOf = (known: UserData | null | undefined) => (known && !known.played ? known.positionMs ?? 0 : 0);
export const offersResume = (resumeMs: number) => resumeMs > RESUME_AFTER_MS;
export const playLabel = (resumeMs: number) => (offersResume(resumeMs) ? `Resume from ${timecode(resumeMs)}` : "Play");
export const RESTART_LABEL = "Play from the beginning";

/** What Play means for a series or season: an episode in progress, else the next unwatched, else the first again. */
export interface UpNext { work: Work; resume?: boolean; rewatch?: boolean }

export function pickUpNext(episodes: Work[]): UpNext | null {
  const started = episodes.find((item) => !item.userData?.played && (item.userData?.positionMs ?? 0) > 0);
  const next = started ?? episodes.find((item) => !item.userData?.played);
  return next ? { work: next, resume: !!started } : episodes[0] ? { work: episodes[0], rewatch: true } : null;
}

export const upNextLabel = (next: UpNext) => `${next.resume ? "Resume" : next.rewatch ? "Watch again" : "Play"} ${subtitleFor(next.work)}`;

/** Every episode of a series or season, in order: what `pickUpNext` chooses from. */
export async function episodesOf(work: Work): Promise<Work[]> {
  const children = await fetchChildren(work.libraryId, work.id);
  const seasons = children.filter((child) => child.kind === "SEASON");
  if (!seasons.length) return children;
  const groups = await Promise.all(seasons.map((season) => fetchChildren(work.libraryId, season.id)));
  return groups.reduce((all, group) => all.concat(group), [] as Work[]);
}

// ---- versions ---------------------------------------------------------------

export const editionLabel = (edition: Edition) => edition.name || "Standard";
export const fileLabel = (file: MediaFile) => versionLabel(file.probe) ?? file.path.split("/").pop() ?? "File";

/** A title's editions, each with its versions best for this TV first, as its page lists them. */
export async function versionsOf(work: Work): Promise<{ edition: Edition; files: MediaFile[] }[]> {
  const detail = cached<{ editions: Edition[] }>(WORK_DETAIL, { id: work.id }) ?? await request<{ editions: Edition[] }>(WORK_DETAIL, { id: work.id });
  const here = await playableHere().catch(() => null);
  return Promise.all((detail.editions ?? []).map(async (edition) => {
    const media = await request<{ mediaFiles: MediaFile[] }>(MEDIA_FILES, { edition: edition.id, bestFor: here });
    return { edition, files: media.mediaFiles };
  }));
}

// ---- watched and favorites --------------------------------------------------

export const WATCHED_LABEL = "Mark as watched";
export const UNWATCHED_LABEL = "Mark as unwatched";

/** Unwatched also means starting over: it's offered for anything played or begun, and clears the progress. */
export const canMarkUnwatched = (known: UserData | null | undefined) => !!known && (known.played || (known.positionMs ?? 0) > 0);

export const favoriteLabel = (known: UserData | null | undefined) => (known?.favorite ? "Remove from favorites" : "Add to favorites");

const [episodeMarks, setEpisodeMarks] = createSignal(0);
/** Counts marks that took episodes with them, or changed one, for whatever lists episodes to read them again. */
export const markedEpisodes = episodeMarks;

/** Resolves false, having said why, when the server refused. */
export const markWatched = (target: Work, played: boolean) => attempt(async () => {
  const data = played ? (await request(MARK_PLAYED, { id: target.id })).markPlayed : (await request(MARK_UNPLAYED, { id: target.id })).markUnplayed;
  setUserData(target.id, data);
  if (target.kind === "SERIES" || target.kind === "SEASON" || target.kind === "EPISODE") setEpisodeMarks((count) => count + 1);
});

export const setFavorite = (work: Work, favorite: boolean) => attempt(async () => {
  const data = await request(SET_FAVORITE, { id: work.id, favorite });
  setUserData(work.id, data.setFavorite);
});

// ---- smart transcoding ------------------------------------------------------

/** For every device with smart transcoding on (`device`), and for this TV alone (`here`), independently. */
export interface SmartMarks { device: boolean; here: boolean; anyDeviceOn: boolean; deviceState: string; hereState: string }

export const NO_MARKS: SmartMarks = { device: false, here: false, anyDeviceOn: true, deviceState: "", hereState: "" };
export const canSmartMark = (work: Pick<Work, "kind"> | null | undefined) => ["MOVIE", "SERIES", "SEASON", "EPISODE"].indexOf(work?.kind ?? "") >= 0;
export const SMART_MARK_LABEL = "Mark for smart transcoding";
export const SMART_HERE_LABEL = "Smart transcode for this TV";

const MARK_STATE: Record<SmartMarkState, string> = { WAITING: "in the queue", PREPARING: "preparing", READY: "ready", NOT_NEEDED: "plays as it is", TOO_LARGE: "too large for this server", NO_DEVICES: "no device has it on", NO_SPACE: "waiting for space", FAILED: "failed", DISABLED: "off on this server" };
const markState = (mark?: { state: SmartMarkState; progress: number }) => (!mark ? "" : mark.state === "PREPARING" ? `preparing ${Math.round(mark.progress * 100)}%` : MARK_STATE[mark.state]);

export async function loadSmartMarks(workId: string): Promise<SmartMarks> {
  const me = thisDeviceId();
  const data = await request<{ mySmartTranscodeMarks: { device?: { id: string } | null; state: SmartMarkState; progress: number }[]; myDevices: { smartTranscode: boolean }[] }>(SMART_MARKS_FOR_WORK, { work: workId });
  return {
    device: data.mySmartTranscodeMarks.some((mark) => !mark.device),
    here: data.mySmartTranscodeMarks.some((mark) => mark.device?.id === me),
    anyDeviceOn: data.myDevices.some((device) => device.smartTranscode),
    deviceState: markState(data.mySmartTranscodeMarks.find((mark) => !mark.device)),
    hereState: markState(data.mySmartTranscodeMarks.find((mark) => mark.device?.id === me)),
  };
}

/** Where a mark stands, said for whoever's about to press OK on it. */
export const smartMarkTip = (marks: SmartMarks, thisTv: boolean) => (thisTv
  ? marks.here ? `For this TV: ${marks.hereState}. OK unmarks it` : SMART_HERE_LABEL
  : marks.device ? `For your devices: ${marks.deviceState}. OK unmarks it` : SMART_MARK_LABEL);

/** Marks or unmarks, and says what that means. Resolves with the marks as they now stand, or null when refused. */
export async function toggleSmartMark(workId: string, thisTv: boolean, marks: SmartMarks): Promise<SmartMarks | null> {
  const marked = thisTv ? marks.here : marks.device;
  let now: SmartMarks | null = null;
  await attempt(async () => {
    await request(marked ? UNMARK_FOR_SMART_TRANSCODING : MARK_FOR_SMART_TRANSCODING, { work: workId, device: thisTv ? thisDeviceId() : null });
    // The mark stands even if reading it back doesn't.
    const after = await loadSmartMarks(workId).catch(() => marks);
    now = after;
    if (marked) toast("Unmarked", "success");
    else if (thisTv) toast("It’ll be ready for this TV next", "success");
    else if (after.anyDeviceOn) toast("Marked. It’ll be ready next on your devices with smart transcoding on", "success");
    else toast("Marked, but none of your devices has smart transcoding on. Turn it on in Settings", "info");
  });
  return now;
}
