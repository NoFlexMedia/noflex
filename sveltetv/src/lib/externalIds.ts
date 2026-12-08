// SPDX-License-Identifier: AGPL-3.0-only
//
// The one place the TV reads the ids a provider knows a title or a person by.
// They're opaque `{namespace, value}` pairs: nothing here, or anywhere that
// calls it, tells one namespace from another. The server tries every id it's
// sent, so the TV sends all it has; a title's address carries the first one,
// whole, and two answers are the same title when they share any id.

import type { VariablesOf } from "$lib/graphql/document.js";
import type { DISCOVER_PERSON } from "$lib/graphql/documents.js";

export interface ExternalId { namespace: string; value: string }
/** What the API takes back: the id as it gave it, without its label, link or typename. */
export type IdInput = VariablesOf<typeof DISCOVER_PERSON>["ids"][number];

export const idInput = (id: ExternalId): IdInput => ({ namespace: id.namespace, value: id.value });
export const idInputs = (ids: readonly ExternalId[] = []): IdInput[] => ids.map(idInput);

/** Every id in `lists`, once each: all a title is known by, to send. */
export function mergeIds<T extends ExternalId>(...lists: readonly (readonly T[] | null | undefined)[]): T[] {
  const out: T[] = [];
  for (const id of lists.flatMap((list) => list ?? [])) {
    if (!out.some((other) => other.namespace === id.namespace && other.value === id.value)) out.push(id);
  }
  return out;
}

/** One key per id, so two answers about the same title meet whichever ids each carries. */
export const titleKeys = (kind: string, ids: readonly ExternalId[] = []): string[] => ids.map((id) => `${kind}:${id.namespace}:${id.value}`);

export function sameTitle(a: { kind: string; externalIds?: readonly ExternalId[] }, b: { kind: string; externalIds?: readonly ExternalId[] }): boolean {
  const keys = titleKeys(a.kind, a.externalIds);
  return titleKeys(b.kind, b.externalIds).some((key) => keys.includes(key));
}

/** A path segment naming an id, or null for something no provider knows. */
export function idSegment(ids: readonly ExternalId[] = []): string | null {
  const id = ids[0];
  return id ? encodeURIComponent(`${id.namespace}:${id.value}`) : null;
}

/** The ids a path segment names, as the router hands it over (already decoded), ready to send. */
export function parseIdSegment(segment: string | undefined): IdInput[] | null {
  const at = segment?.indexOf(":") ?? -1;
  if (!segment || at <= 0 || at === segment.length - 1) return null;
  return [{ namespace: segment.slice(0, at), value: segment.slice(at + 1) }];
}

/** Where a title opens: its library page once the viewer can play it, else its page in Discover. */
export function titlePath(item: { kind: string; externalIds?: readonly ExternalId[]; work?: { id: string } | null }): string | null {
  if (item.work) return `/works/${item.work.id}`;
  const segment = idSegment(item.externalIds);
  return segment ? `/discover/${item.kind === "SERIES" ? "series" : "movie"}/${segment}` : null;
}

/** A person from a provider's cast, or null when it gave no id for them. */
export function personPath(person: { externalIds?: readonly ExternalId[] }): string | null {
  const segment = idSegment(person.externalIds);
  return segment ? `/discover/person/${segment}` : null;
}
