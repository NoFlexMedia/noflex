// SPDX-License-Identifier: AGPL-3.0-only
//
// Problem reports: whether the viewer may report, the one report dialog the
// layout mounts, what a report captured as a line, and reports as the server
// pushes them. The title page, card menus, the player, the bell and both
// lists of reports go through here, so they say the same thing.

import { OpenProblemReportCountStore, OpenProblemReportCountUpdatesStore, ProblemReportUpdatesStore, ReportingAllowedStore } from "$houdini";
import { timecode } from "$format";
import { request } from "$lib/graphql.js";
import { onReconnect } from "$lib/live.js";
import { LiveQuery } from "$lib/liveQuery.svelte.js";

/** In the order the dialog offers them. */
export const CATEGORIES = [
  { value: "VIDEO", label: "Video", hint: "Blocky, stutters, wrong colours" },
  { value: "AUDIO", label: "Audio", hint: "Out of sync, missing, too quiet" },
  { value: "SUBTITLES", label: "Subtitles", hint: "Missing, out of sync, wrong language" },
  { value: "PLAYBACK", label: "Won’t play", hint: "Doesn’t start or stops partway" },
  { value: "METADATA", label: "Wrong title or details", hint: "A bad match, wrong artwork or description" },
  { value: "OTHER", label: "Other", hint: "Anything else" },
] as const;

export const categoryLabel = (category: string): string => CATEGORIES.find((item) => item.value === category)?.label ?? category;

/** Problems with the file rather than with what describes it. */
export const isFileProblem = (category: string): boolean => ["VIDEO", "AUDIO", "SUBTITLES", "PLAYBACK"].includes(category);

/** Whether the viewer may report problems: never a guest, and as their policy says. */
export const reporting = $state({ allowed: false, loaded: false });

/** Read at sign-in, and again after an administrator changes the policy. */
export async function loadReporting(): Promise<void> {
  try {
    const data = await request(new ReportingAllowedStore());
    reporting.allowed = !!data.requestPolicy.reportProblems;
  } catch {
    reporting.allowed = false;
  }
  reporting.loaded = true;
}

/** What the player was doing, as `ProblemPlaybackInput` takes it. */
export interface CapturedPlayback {
  positionMs?: number | null;
  audio?: string | null;
  subtitles?: string | null;
  plan?: string | null;
  reasons?: string[];
}

export interface ReportTarget {
  work: any;
  editionId?: string | null;
  mediaFileId?: string | null;
  /** How the version is named, for the captured line. */
  version?: string | null;
  playback?: CapturedPlayback | null;
  /**
   * Reported from the player: the player's own dialog shows it, mounted in
   * it so it shows in fullscreen. One the layout mounts, portalled in, would
   * leave bits-ui's pointer lock on the page when it closes.
   */
  player?: boolean;
}

/** The one report dialog, mounted by the layout. */
export const reportDialog = $state<{ open: boolean; target: ReportTarget | null }>({ open: false, target: null });

export function openReport(target: ReportTarget): void {
  reportDialog.target = target;
  reportDialog.open = true;
}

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
export function episodePlace(work: any): string {
  if (work?.kind !== "EPISODE" || work.indexNumber == null) return "";
  return work.parentIndex != null ? `S${work.parentIndex} · E${work.indexNumber}` : `E${work.indexNumber}`;
}

/**
 * What was captured, in one quiet line: "At 1:02:13 · English 5.1 · English
 * subtitles". Subtitles off says so only when the player said.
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

// ---- live reports -----------------------------------------------------------

const pushed = $state({ version: 0 });

/** Bumped by every pushed report, for lists that read themselves again on one. */
export const reportPushes = () => pushed.version;

/**
 * Follow the viewer's reports (every report, for an administrator) for as long
 * as they're signed in. The cache takes each pushed report in place; lists that
 * a new one joins read themselves again. Returns the disposer.
 */
export function followReports(): () => void {
  const store = new ProblemReportUpdatesStore();
  const off = store.subscribe((result) => {
    if (result.data?.problemReportUpdates) pushed.version++;
  });
  void store.listen();
  const offReconnect = onReconnect(() => { pushed.version++; });
  return () => { off(); offReconnect(); void store.unlisten(); };
}

/** How many reports are open, pushed as they change. Administrators only. */
export function openCount(): LiveQuery<{ openProblemReportCount: number }> {
  return new LiveQuery(new OpenProblemReportCountStore(), [new OpenProblemReportCountUpdatesStore()], 60_000);
}
