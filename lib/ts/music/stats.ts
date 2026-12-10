// SPDX-License-Identifier: AGPL-3.0-only
//
// Your listening (`myListeningStats`): the periods a listener picks between,
// how long they listened as words, and the server's day-by-day series put
// into as many bars as a chart can show. Flutter ports it
// (`flutter/lib/features/music/listening_stats.dart`): change both together.

/** What the period picker offers, as `StatsRange` values. */
export const LISTENING_PERIODS = [
  { value: "LAST_7_DAYS", label: "Week", long: "the last 7 days" },
  { value: "LAST_30_DAYS", label: "Month", long: "the last 30 days" },
  { value: "LAST_YEAR", label: "Year", long: "the last year" },
  { value: "ALL_TIME", label: "All time", long: "all time" },
] as const;

export type ListeningPeriod = (typeof LISTENING_PERIODS)[number]["value"];

export interface ListeningDayLike { start: string; listens: number; listenedMs: number }
export interface ListeningPoint { start: string; listens: number; listenedMs: number }
export type ListeningBucket = "DAY" | "WEEK" | "MONTH";

/** Past this many days a bar is a week, and past `WEEKS_UP_TO` a month, so a chart never holds hundreds of slivers. */
const DAYS_UP_TO = 45;
const WEEKS_UP_TO = 400;

/**
 * The days (oldest first, each starting at local midnight in the asked
 * offset) as bars: one a day for a month, a week each for up to a year, else
 * a calendar month each. A bar starts where its first day does.
 */
export function listeningSeries(days: readonly ListeningDayLike[]): { bucket: ListeningBucket; points: ListeningPoint[] } {
  const bucket: ListeningBucket = days.length <= DAYS_UP_TO ? "DAY" : days.length <= WEEKS_UP_TO ? "WEEK" : "MONTH";
  const points: ListeningPoint[] = [];
  let key = "";
  days.forEach((day, index) => {
    // The server writes each start in the asked offset, so its date is the listener's own.
    const next = bucket === "DAY" ? String(index) : bucket === "WEEK" ? String(Math.floor(index / 7)) : day.start.slice(0, 7);
    const last = points.at(-1);
    if (last && next === key) {
      last.listens += day.listens;
      last.listenedMs += day.listenedMs;
    } else {
      points.push({ start: day.start, listens: day.listens, listenedMs: day.listenedMs });
      key = next;
    }
  });
  return { bucket, points };
}

/** Time listened in words: "0 min", "45 min", "3 h 20 min", "128 h". */
export function listenedTime(ms: number): string {
  const minutes = Math.round(ms / 60_000);
  if (ms > 0 && minutes < 1) return "<1 min";
  if (minutes < 60) return `${minutes} min`;
  if (minutes >= 600) return `${Math.round(minutes / 60).toLocaleString("en-US")} h`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest ? `${hours} h ${rest} min` : `${hours} h`;
}

/** "1 listen", "12 listens". */
export const listensLabel = (count: number): string => `${count.toLocaleString("en-US")} ${count === 1 ? "listen" : "listens"}`;
