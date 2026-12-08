// SPDX-License-Identifier: AGPL-3.0-only
//
// Titles outside the library: whether Discover shows, what a request's
// status reads as, the request dialog, and the watchlist. Shared by every
// card, page and menu that shows such a title, so they say the same thing.

import { requestChip } from "$status";
import {
  AddToWatchlistStore,
  CancelMediaRequestStore,
  DiscoveryStatusStore,
  MediaRequestUpdatesStore,
  ProviderCreditsStore,
  RemoveFromWatchlistStore,
  WatchlistStore,
} from "$houdini";
import { request } from "$lib/graphql.js";
import { onReconnect } from "$lib/live.js";
import { attempt, confirmAction, toast } from "$lib/ui.svelte.js";

/**
 * An id as GraphQL gives it: opaque, and read together with its title's kind,
 * as one provider's film and series ids may overlap. Its label and link are
 * the server's to work out.
 */
export interface ExternalId { namespace: string; value: string; label?: string; url?: string | null }

/** What `discoveryStatus` says the viewer may do. */
export const discovery = $state({
  loaded: false,
  enabled: false,
  canRequestMovies: false,
  canRequestSeries: false,
  canRequestUhd: false,
  providers: false,
  acquisition: false,
  /** Where discovery counts release dates and streaming services (ISO 3166-1). */
  region: "US",
});

/** Read it again: at sign-in, and after an administrator changes the settings. */
export async function loadDiscovery(): Promise<void> {
  try {
    const data = await request(new DiscoveryStatusStore());
    Object.assign(discovery, data.discoveryStatus, { loaded: true });
  } catch {
    // A server without the feature, or one that's unreachable: Discover stays hidden.
    discovery.loaded = true;
  }
}

/** A connection's error as the service put it, without the plugin's error code in front. */
export const serviceError = (error: string | null | undefined): string => (error ?? "").replace(/^[a-z_]+: /, "");

export const canRequest = (kind: string): boolean => (kind === "SERIES" ? discovery.canRequestSeries : discovery.canRequestMovies);

// ---- status -----------------------------------------------------------------

export { REQUEST_STATUSES } from "$status";
/** Still on its way: neither in the library nor given up on. */
export const OPEN_STATUSES = ["PENDING", "APPROVED", "SUBMITTED", "SEARCHING", "AWAITING_RELEASE", "QUEUED", "DOWNLOADING", "IMPORTING", "PARTIALLY_AVAILABLE"];

/** What a request's status reads as, in full: "Pending approval", "Downloading 40%". */
export const statusLabel = (req: { status: string; progress?: number | null } | null | undefined): string => (req ? requestChip(req).label : "");
/** A status's full name, without a download's progress. */
export const statusName = (status: string): string => requestChip({ status }).label;

// ---- live requests ------------------------------------------------------------

const keysOf = (kind: string, ids: readonly ExternalId[] = []) => ids.map((id) => `${kind}:${id.namespace}:${id.value}`);

/** A stable key for a title outside the library, which has no id of NoFlex's own: for keyed lists. */
export const itemKey = (item: { kind: string; title?: string; externalIds?: readonly ExternalId[] }): string =>
  keysOf(item.kind, item.externalIds).join("\0") || `${item.kind}:${item.title ?? ""}`;

/**
 * Titles once each, the first showing kept. Two are the same when they share
 * any id of the same kind: whichever providers described them, never a
 * favoured one.
 */
export function distinctTitles<Item extends { kind: string; title?: string; externalIds?: readonly ExternalId[] }>(items: readonly Item[]): Item[] {
  const seen = new Set<string>();
  return items.filter((item) => {
    const keys = keysOf(item.kind, item.externalIds);
    const full = itemKey(item);
    if (seen.has(full) || keys.some((key) => seen.has(key))) return false;
    seen.add(full);
    for (const key of keys) seen.add(key);
    return true;
  });
}

/**
 * Requests as the server last pushed them, by every external id they carry,
 * so a card read before a request was made or moved on shows where it is now.
 */
const pushed = $state<{ byKey: Record<string, any>; version: number }>({ byKey: {}, version: 0 });

/** Remember a request the viewer just made or one the server pushed. */
export function noteRequest(req: any): void {
  if (!req?.kind) return;
  for (const key of keysOf(req.kind, req.externalIds)) pushed.byKey[key] = req;
  pushed.version++;
}

/** The newest the viewer knows of a title's request: pushed, or as it was read. */
export function requestFor(item: { kind: string; externalIds?: readonly ExternalId[]; request?: any }): any {
  for (const key of keysOf(item.kind, item.externalIds)) {
    const hit = pushed.byKey[key];
    if (hit && (!item.request || hit.id === item.request.id || Date.parse(hit.updatedAt ?? 0) >= Date.parse(item.request.updatedAt ?? 0))) return hit.status === "CANCELLED" ? null : hit;
  }
  return item.request ?? null;
}

/** Bumped by every pushed change, for lists that read themselves again on one. */
export const requestPushes = () => pushed.version;

/**
 * Follow the viewer's requests (every request, for an administrator) for as
 * long as they're signed in. Returns the disposer.
 */
export function followRequests(): () => void {
  const store = new MediaRequestUpdatesStore();
  const off = store.subscribe((result) => {
    const req = result.data?.mediaRequestUpdates;
    if (req) noteRequest(req);
  });
  void store.listen();
  // Changes while the socket was down are gone; what's shown reads itself again.
  const offReconnect = onReconnect(() => { pushed.version++; });
  return () => { off(); offReconnect(); void store.unlisten(); };
}

export async function cancelRequest(req: any): Promise<boolean> {
  if (!(await confirmAction({ title: `Withdraw your request for ${req.title}?`, message: "It stops being looked for. Anything already downloaded stays.", confirmLabel: "Withdraw", danger: true }))) return false;
  const result = await attempt(() => request(new CancelMediaRequestStore(), { id: req.id }), "Request withdrawn");
  if (result) noteRequest(result.cancelMediaRequest);
  return !!result;
}

// ---- the request dialog -------------------------------------------------------

/** The one request dialog, mounted by the layout: what it's for, and seasons picked to start with. */
export const requestDialog = $state<{ open: boolean; item: any; seasons: number[] | null }>({ open: false, item: null, seasons: null });

export function openRequest(item: any, seasons: number[] | null = null): void {
  requestDialog.item = item;
  requestDialog.seasons = seasons;
  requestDialog.open = true;
}

/** `ExternalIdInput`s from what GraphQL gave, without its typename, label or link. */
export const idInputs = (ids: readonly ExternalId[] | null | undefined = []) => (ids ?? []).map(({ namespace, value }) => ({ namespace, value }));

/** Every id in `lists`, once each: all a title is known by, to send. */
export function mergeIds<T extends ExternalId>(...lists: readonly (readonly T[] | null | undefined)[]): T[] {
  const out: T[] = [];
  for (const id of lists.flatMap((list) => list ?? [])) {
    if (!out.some((other) => other.namespace === id.namespace && other.value === id.value)) out.push(id);
  }
  return out;
}

/**
 * Where a title opens: its library page once the viewer can play it, else
 * `/discover/{kind}/{namespace}/{value}` by the first id it carries, as the
 * server ordered them. The value is encoded whole: a provider's may hold a
 * slash (`movie/603`).
 */
export function titleHref(item: { kind: string; externalIds?: readonly ExternalId[]; work?: { id: string } | null }): string | null {
  if (item.work) return `/works/${item.work.id}`;
  const id = item.externalIds?.[0];
  return id ? `/discover/${item.kind.toLowerCase()}/${encodeURIComponent(id.namespace)}/${encodeURIComponent(id.value)}` : null;
}

/**
 * Where a person outside the library opens: `/people/{namespace}:{value}`,
 * one encoded segment. A library person's is their tag's id, a UUID, which
 * never holds a colon.
 */
export function personHref(person: { externalIds?: readonly ExternalId[] }): string | null {
  const id = person.externalIds?.[0];
  return id ? `/people/${encodeURIComponent(`${id.namespace}:${id.value}`)}` : null;
}

/** The provider id a `/people/…` address names, or null for a library person's tag id. */
export function personAddress(segment: string): { namespace: string; value: string } | null {
  const at = segment.indexOf(":");
  return at > 0 ? { namespace: segment.slice(0, at), value: segment.slice(at + 1) } : null;
}

// ---- the watchlist --------------------------------------------------------------

export const watchlist = $state<{ items: any[]; loaded: boolean; loading: boolean; error: string }>({ items: [], loaded: false, loading: false, error: "" });

export async function loadWatchlist(): Promise<void> {
  watchlist.loading = true;
  try {
    const data = await request(new WatchlistStore());
    watchlist.items = data.watchlist;
    watchlist.loaded = true;
    watchlist.error = "";
  } catch (cause) {
    watchlist.error = cause instanceof Error ? cause.message : String(cause);
  } finally {
    watchlist.loading = false;
  }
}

/** Read once per session, by whatever first shows it. */
export function ensureWatchlist(): void {
  if (!watchlist.loaded && !watchlist.loading) void loadWatchlist();
}

function entryFor(kind: string, ids: readonly ExternalId[] = []): any {
  const keys = new Set(keysOf(kind, ids));
  return watchlist.items.find((entry) => keysOf(entry.kind, entry.externalIds).some((key) => keys.has(key))) ?? null;
}

/** Whether a title is on the watchlist; until the list is read, as the title said. */
export function onWatchlist(item: { kind: string; externalIds?: readonly ExternalId[]; onWatchlist?: boolean }): boolean {
  return watchlist.loaded ? !!entryFor(item.kind, item.externalIds) : !!item.onWatchlist;
}

/** Only films and series go on it, and only ones a provider knows. */
export const watchable = (item: any): boolean => ["MOVIE", "SERIES"].includes(item?.kind) && !!item.externalIds?.length;

/** Put a title on the watchlist or take it off. `item` is a discovered title or a library work. */
export async function toggleWatchlist(item: { kind: string; title: string; year?: number | null; externalIds: readonly ExternalId[]; posterUrl?: string | null; onWatchlist?: boolean }): Promise<void> {
  if (!watchlist.loaded) await loadWatchlist();
  const entry = entryFor(item.kind, item.externalIds);
  if (entry) {
    watchlist.items = watchlist.items.filter((other) => other.key !== entry.key);
    const done = await attempt(() => request(new RemoveFromWatchlistStore(), { key: entry.key }));
    if (done) toast(`${item.title} is off your watchlist`, "info", { label: "Undo", run: () => void toggleWatchlist(item) });
    else watchlist.items = [entry, ...watchlist.items.filter((other) => other.key !== entry.key)];
    return;
  }
  const input = { kind: item.kind, externalIds: idInputs(item.externalIds), title: item.title, year: item.year ?? null, posterUrl: item.posterUrl ?? null };
  const result = await attempt(() => request(new AddToWatchlistStore(), { input }), `${item.title} is on your watchlist`);
  if (result) watchlist.items = [result.addToWatchlist, ...watchlist.items.filter((other) => other.key !== result.addToWatchlist.key)];
}

// ---- provider credits -------------------------------------------------------------

/** How to credit each provider, by plugin id; read once, by whatever first shows one. */
export const credits = $state<{ byProvider: Record<string, any>; asked: boolean }>({ byProvider: {}, asked: false });

export function ensureCredits(): void {
  if (credits.asked) return;
  credits.asked = true;
  request(new ProviderCreditsStore()).then(
    (data) => { credits.byProvider = Object.fromEntries(data.providerAttributions.map((credit: any) => [credit.provider, credit])); },
    () => { credits.asked = false; },
  );
}
