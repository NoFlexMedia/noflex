// SPDX-License-Identifier: AGPL-3.0-only

export interface LibraryScope { id: string; server: string | null }

/** The home server is null; a linked library ID means nothing on any other server. */
export function filtersFor(server: string | null, library: LibraryScope | null, year: number | null) {
  if (library && library.server !== server) return undefined;
  return library || year != null ? { libraryId: library?.id ?? null, year } : null;
}

export function exactYear(value: string | null): number | null {
  return value && /^[1-9]\d{3}$/.test(value) ? Number(value) : null;
}

export function meaningMatch(mode: string, fields: readonly string[]): boolean {
  return mode === "HYBRID" && fields.length === 1 && fields[0] === "meaning";
}

export function outsideKinds(kinds: readonly string[]): { movies: boolean; series: boolean } {
  return { movies: !kinds.length || kinds.includes("MOVIE"), series: !kinds.length || kinds.includes("SERIES") };
}
