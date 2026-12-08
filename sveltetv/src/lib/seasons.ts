// SPDX-License-Identifier: AGPL-3.0-only
//
// A series' seasons as one row of cards: what the library holds of each, by
// the server's own reckoning (`availability`: complete once every aired
// episode is here), what a request already asks for, and what's still to
// ask for. Nothing here counts episodes against each other again.

/** A season as the discovery provider lists it, with the server's availability. */
export interface ProviderSeason {
  number: number;
  title: string;
  airDate?: string | null;
  episodeCount: number;
  airedEpisodeCount?: number | null;
  posterUrl?: string | null;
  episodesInLibrary: number;
  availability: "FULL" | "PARTIAL" | "NONE";
}

/** What a series' open request asks for: every season when `seasons` is empty. */
export interface AskedFor {
  seasons: readonly number[];
}

/** What a season card says of it. */
export type SeasonState = "full" | "partial" | "missing" | "unaired";

export interface SeasonEntry<W = unknown> {
  number: number;
  /** "Season 3", "Specials", or the provider's own title. */
  label: string;
  year?: string;
  state: SeasonState;
  /** For a partial season: episodes here, of those aired. */
  have?: number;
  of?: number;
  /** An open request asks for it. */
  requested: boolean;
  /** The provider's poster, for a season the library doesn't hold. */
  posterUrl?: string | null;
  /** The library's season, when it holds some of it. */
  work?: W;
}

export const seasonLabel = (season: { number: number; title?: string | null }): string =>
  season.title || (season.number ? `Season ${season.number}` : "Specials");

/** Whether `request` asks for season `number`. */
export const asks = (request: AskedFor | null | undefined, number: number): boolean =>
  !!request && (!request.seasons.length || request.seasons.includes(number));

/** Nothing of it has aired yet, so there's nothing to have. */
export function unaired(season: ProviderSeason, today = new Date().toISOString().slice(0, 10)): boolean {
  if (season.availability !== "NONE") return false;
  if (season.airedEpisodeCount != null) return season.airedEpisodeCount === 0;
  return !!season.airDate && season.airDate.slice(0, 10) > today;
}

/** Seasons worth a card: specials only when the provider lists some. */
export const listed = (seasons: readonly ProviderSeason[]): ProviderSeason[] =>
  seasons.filter((season) => season.number > 0 || season.episodeCount > 0);

/**
 * One card per season: the provider's list, each joined to the library's
 * season of that number, and any season only the library knows, as held.
 * Without a provider, the library's seasons alone.
 */
export function seasonEntries<W extends { indexNumber?: number | null; title: string; year?: number | null }>(
  provider: readonly ProviderSeason[] | null | undefined,
  library: readonly W[],
  request: AskedFor | null | undefined,
  today?: string,
): SeasonEntry<W>[] {
  const byNumber = new Map<number, W>();
  for (const work of library) if (work.indexNumber != null) byNumber.set(work.indexNumber, work);
  const seenSeasons = new Set<number>();
  const providerSeasons = listed(provider ?? []).filter((season) => {
    if (seenSeasons.has(season.number)) return false;
    seenSeasons.add(season.number);
    return true;
  });
  const entries: SeasonEntry<W>[] = providerSeasons.map((season) => {
    const work = byNumber.get(season.number);
    byNumber.delete(season.number);
    const state: SeasonState = season.availability === "FULL" ? "full"
      : season.availability === "PARTIAL" ? "partial"
      : unaired(season, today) ? "unaired" : "missing";
    return {
      number: season.number,
      label: seasonLabel(season),
      year: season.airDate?.slice(0, 4) || undefined,
      state,
      ...(state === "partial" ? { have: season.episodesInLibrary, of: season.airedEpisodeCount ?? season.episodeCount } : {}),
      requested: state !== "full" && asks(request, season.number),
      posterUrl: season.posterUrl,
      work,
    };
  });
  // Seasons the provider doesn't list (or no provider at all): the library's word.
  const extra = library.filter((work) => work.indexNumber == null || byNumber.has(work.indexNumber));
  for (const work of extra) {
    entries.push({
      number: work.indexNumber ?? -1,
      label: work.title || seasonLabel({ number: work.indexNumber ?? 0 }),
      year: work.year ? String(work.year) : undefined,
      state: "full",
      requested: false,
      work,
    });
  }
  return entries.sort((a, b) => (a.number === 0 ? 1e6 : a.number) - (b.number === 0 ? 1e6 : b.number));
}

/** Seasons still to ask for: missing or partly here, aired, and no open request asks for them. */
export const toRequest = (entries: readonly SeasonEntry[]): number[] =>
  entries.filter((entry) => (entry.state === "missing" || entry.state === "partial") && !entry.requested && entry.number > 0).map((entry) => entry.number);

/** "3", "3, 5–7", "1–4": runs of seasons, with an en dash. */
export function seasonRuns(numbers: readonly number[]): string {
  const sorted = [...new Set(numbers)].sort((a, b) => a - b);
  const runs: string[] = [];
  for (let index = 0; index < sorted.length;) {
    let end = index;
    while (end + 1 < sorted.length && sorted[end + 1] === sorted[end]! + 1) end++;
    const from = sorted[index]!;
    const to = sorted[end]!;
    runs.push(to === from ? String(from) : to === from + 1 ? `${from}, ${to}` : `${from}–${to}`);
    index = end + 1;
  }
  return runs.join(", ");
}

/**
 * What the library lacks, in a line: "Missing seasons 3, 5–7", "Missing 4
 * episodes of season 2", or both joined. Specials and seasons yet to air
 * don't count. Empty when nothing aired is missing.
 */
export function missingLine(entries: readonly SeasonEntry[]): string {
  const counted = entries.filter((entry) => entry.number > 0);
  const whole = counted.filter((entry) => entry.state === "missing").map((entry) => entry.number);
  const part = counted.filter((entry) => entry.state === "partial");
  const parts: string[] = [];
  if (whole.length) parts.push(`${whole.length === 1 ? "season" : "seasons"} ${seasonRuns(whole)}`);
  if (part.length === 1) {
    const only = part[0]!;
    const gone = Math.max(0, (only.of ?? 0) - (only.have ?? 0));
    parts.push(gone ? `${gone} ${gone === 1 ? "episode" : "episodes"} of season ${only.number}` : `episodes of season ${only.number}`);
  } else if (part.length) {
    parts.push(`episodes of seasons ${seasonRuns(part.map((entry) => entry.number))}`);
  }
  return parts.length ? `Missing ${parts.join(" and ")}` : "";
}

/** The action row's button for what's missing: "Request 3 missing seasons". */
export const requestMissingLabel = (count: number): string =>
  `Request ${count} missing ${count === 1 ? "season" : "seasons"}`;
