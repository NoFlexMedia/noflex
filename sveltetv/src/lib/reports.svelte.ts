// SPDX-License-Identifier: AGPL-3.0-only
//
// Problem reports: whether the viewer may report, the one report sheet the app
// mounts, and what a report captured, as one line. In the web's words
// (`web/src/lib/reports.svelte.ts`), so every client reports the same thing.

import { timecode } from "$format";
import { REPORTING_ALLOWED } from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import type { VariablesOf } from "$lib/graphql/document.js";
import type { REPORT_PROBLEM } from "$lib/graphql/documents.js";

export type ProblemCategory = VariablesOf<typeof REPORT_PROBLEM>["input"]["category"];
type PlanKind = NonNullable<NonNullable<VariablesOf<typeof REPORT_PROBLEM>["input"]["playback"]>["plan"]>;

/** In the order the sheet offers them. */
export const CATEGORIES: readonly { value: ProblemCategory; label: string; hint: string }[] = [
  { value: "VIDEO", label: "Video", hint: "Blocky, stutters, wrong colours" },
  { value: "AUDIO", label: "Audio", hint: "Out of sync, missing, too quiet" },
  { value: "SUBTITLES", label: "Subtitles", hint: "Missing, out of sync, wrong language" },
  { value: "PLAYBACK", label: "Won’t play", hint: "Doesn’t start or stops partway" },
  { value: "METADATA", label: "Wrong title or details", hint: "A bad match, wrong artwork or description" },
  { value: "OTHER", label: "Other", hint: "Anything else" },
];

export const categoryLabel = (category: string): string => CATEGORIES.find((item) => item.value === category)?.label ?? category;

/** What a report can be about: a film, a series or an episode. */
export const REPORTABLE = ["MOVIE", "SERIES", "EPISODE"];

/** Whether the viewer may report problems: never a guest, and as their policy says. */
export const reporting = $state({ allowed: false });

export async function loadReporting(isCurrent: () => boolean): Promise<void> {
  try {
    const allowed = (await request(REPORTING_ALLOWED)).requestPolicy.reportProblems;
    if (isCurrent()) reporting.allowed = allowed;
  } catch {
    if (isCurrent()) reporting.allowed = false;
  }
}

/** What the player was doing, as `ProblemPlaybackInput` takes it. */
export interface CapturedPlayback {
  positionMs?: number | null;
  audio?: string | null;
  subtitles?: string | null;
  plan?: PlanKind | null;
  reasons?: string[];
}

/**
 * The subtitles a report captures, as the server stores them: the shown
 * track's name, as the player names it, or null when none shows. Never a
 * label of our own such as "Subtitles off", which would read as a track.
 */
export function capturedSubtitles(index: number | null | undefined, choices: readonly { value: string; label: string }[]): string | null {
  if (index == null) return null;
  return choices.find((choice) => choice.value === String(index))?.label ?? null;
}

export interface ReportTarget {
  work: { id: string; kind: string; title: string; year?: number | null; seriesTitle?: string | null; indexNumber?: number | null; parentIndex?: number | null };
  editionId?: string | null;
  mediaFileId?: string | null;
  /** How the version is named, for the captured line. */
  version?: string | null;
  playback?: CapturedPlayback | null;
}

/** The one report sheet: what it's about, while it's open. */
export const reportSheet = $state<{ target: ReportTarget | null }>({ target: null });

export function openReport(target: ReportTarget): void { reportSheet.target = target; }
export function closeReport(): void { reportSheet.target = null; }

/** How a report was served: played as it is, or the work the server did. */
const PLAN: Record<string, string> = {
  DIRECT_PLAY: "Direct play",
  REMUX: "Direct stream",
  TRANSCODE_AUDIO: "Audio transcoded",
  TRANSCODE_VIDEO: "Video transcoded",
  TRANSCODE: "Transcoded",
};
export const planLabel = (plan: string | null | undefined): string => (plan ? PLAN[plan] ?? plan : "");

/** An episode's place, "S1 · E2", or nothing. */
export function episodePlace(work: ReportTarget["work"] | null | undefined): string {
  if (work?.kind !== "EPISODE" || work.indexNumber == null) return "";
  return work.parentIndex != null ? `S${work.parentIndex} · E${work.indexNumber}` : `E${work.indexNumber}`;
}

/** What the sheet is about: "Breaking Bad · S1 · E2 · Pilot", "Heat (1995)". */
export function reportHeading(work: ReportTarget["work"] | null | undefined): string {
  if (!work) return "";
  if (work.kind === "EPISODE") return [work.seriesTitle, episodePlace(work), work.title].filter(Boolean).join(" · ");
  return work.year ? `${work.title} (${work.year})` : work.title;
}

/**
 * What was captured, in one quiet line: "At 1:02:13 · English 5.1 · English
 * subtitles · Direct play · NoFlex for Android TV". Subtitles off says so only
 * when the player said.
 */
export function capturedLine(playback: CapturedPlayback | null | undefined, extra: (string | null | undefined)[] = []): string {
  const parts: string[] = [];
  if (playback?.positionMs != null) parts.push(`At ${timecode(playback.positionMs)}`);
  if (playback?.audio) parts.push(playback.audio);
  if (playback?.subtitles) parts.push(/subtitle/i.test(playback.subtitles) ? playback.subtitles : `${playback.subtitles} subtitles`);
  if (playback?.plan) parts.push(planLabel(playback.plan));
  for (const item of extra) if (item) parts.push(item);
  return parts.join(" · ");
}
