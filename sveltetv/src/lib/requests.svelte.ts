// SPDX-License-Identifier: AGPL-3.0-only
//
// Titles outside the library: whether Discover shows, what a request's status
// reads as, the request dialog, the watchlist and the notifications count.
// Every card, page and sheet that shows such a title reads it here, so they
// say the same thing, in the web's words (`web/src/lib/requests.svelte.ts`).

import { ADD_TO_WATCHLIST, CANCEL_MEDIA_REQUEST, DISCOVERY_STATUS, MEDIA_REQUEST_UPDATES, REMOVE_FROM_WATCHLIST, REQUEST_PREFERENCES, SET_REQUEST_PREFERENCES, UNREAD_NOTIFICATION_UPDATES, UNREAD_NOTIFICATIONS, WATCHLIST } from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import { idInputs, titleKeys, type ExternalId } from "$lib/externalIds.js";
import { canSubscribe, subscribe } from "$lib/live.js";
import { requestChip } from "$status";
import type { DiscoverItem, RequestChip, WatchlistItem } from "$lib/types.js";
import { toast } from "$lib/ui.svelte.js";

/** What `discoveryStatus` says the viewer may do. */
export const discovery = $state({
  loaded: false,
  enabled: false,
  canRequestMovies: false,
  canRequestSeries: false,
  canRequestUhd: false,
  acquisition: false,
});

export async function loadDiscovery(isCurrent: () => boolean): Promise<void> {
  try {
    const status = (await request(DISCOVERY_STATUS)).discoveryStatus;
    if (isCurrent()) Object.assign(discovery, status, { loaded: true });
  } catch {
    // A server without the feature, or one out of reach: Discover stays hidden.
    if (isCurrent()) discovery.loaded = true;
  }
}

export const canRequest = (kind: string): boolean => (kind === "SERIES" ? discovery.canRequestSeries : discovery.canRequestMovies);

// ---- status -----------------------------------------------------------------

/** A request's status in words, as its regular chip reads it (`$status`). */
export function statusLabel(req: { status: string; progress?: number | null } | null | undefined): string {
  return req ? requestChip(req).label : "";
}

/**
 * What a title page says of its request, in the words My requests uses for
 * where one came from: "From your Watchlist. We’ll let you know when it’s ready."
 */
export function requestNote(req: Pick<RequestChip, "mine" | "onBehalf" | "origin" | "status">): string {
  const who = !req.mine ? "Someone asked for this"
    : req.onBehalf ? "Requested for you by an administrator"
    : req.origin === "WATCHLIST" ? "From your Watchlist"
    : "You asked for this";
  return req.status === "AVAILABLE" || req.status === "PARTIALLY_AVAILABLE" ? `${who}. It plays in your library now.` : `${who}. We’ll let you know when it’s ready.`;
}

// ---- live requests ------------------------------------------------------------

/**
 * Requests as the server last pushed them, by every id they carry, so a card
 * read before a request was made or moved on shows where it is now.
 */
const pushed = $state<{ byKey: Record<string, RequestChip>; version: number }>({ byKey: {}, version: 0 });

/** Remember a request the viewer just made, or one the server pushed. */
export function noteRequest(req: RequestChip | null | undefined): void {
  if (!req?.kind) return;
  for (const key of titleKeys(req.kind, req.externalIds)) pushed.byKey[key] = req;
  pushed.version++;
}

/** The newest the viewer knows of a title's request: pushed, or as it was read. */
export function requestFor(item: { kind: string; externalIds?: readonly ExternalId[]; request?: RequestChip | null }): RequestChip | null {
  for (const key of titleKeys(item.kind, item.externalIds)) {
    const hit = pushed.byKey[key];
    if (hit && (!item.request || hit.id === item.request.id || Date.parse(hit.updatedAt) >= Date.parse(item.request.updatedAt))) {
      return hit.status === "CANCELLED" ? null : hit;
    }
  }
  return item.request ?? null;
}

/** Bumped by every pushed change, for lists that read themselves again on one. */
export const requestPushes = (): number => pushed.version;

export async function cancelRequest(req: { id: string; title: string }): Promise<boolean> {
  try {
    noteRequest((await request(CANCEL_MEDIA_REQUEST, { id: req.id })).cancelMediaRequest);
    toast("Request withdrawn", "success");
    return true;
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
    return false;
  }
}

// ---- the request dialog -------------------------------------------------------

export interface Requestable {
  kind: DiscoverItem["kind"];
  title: string;
  year?: number | null;
  externalIds: readonly ExternalId[];
  posterUrl?: string | null;
  originalLanguage?: string | null;
}

/** The one request dialog, mounted by the app: what it's for, and the seasons picked to start with. */
export const requestDialog = $state<{ item: Requestable | null; seasons: number[] | null }>({ item: null, seasons: null });

export function openRequest(item: Requestable, seasons: number[] | null = null): void {
  requestDialog.seasons = seasons;
  requestDialog.item = item;
}

export function closeRequest(): void {
  requestDialog.item = null;
}

// ---- the watchlist --------------------------------------------------------------

export const watchlist = $state<{ items: WatchlistItem[]; loaded: boolean; loading: boolean; error: string }>({ items: [], loaded: false, loading: false, error: "" });

export async function loadWatchlist(): Promise<void> {
  watchlist.loading = true;
  try {
    watchlist.items = (await request(WATCHLIST)).watchlist;
    watchlist.loaded = true;
    watchlist.error = "";
  } catch (cause) {
    watchlist.error = cause instanceof Error ? cause.message : String(cause);
  } finally {
    watchlist.loading = false;
  }
}

/** Read once per viewer, by whatever first shows it. */
export function ensureWatchlist(): void {
  if (!watchlist.loaded && !watchlist.loading) void loadWatchlist();
}

function entryFor(kind: string, ids: readonly ExternalId[] = []): WatchlistItem | null {
  const keys = new Set(titleKeys(kind, ids));
  return watchlist.items.find((entry) => titleKeys(entry.kind, entry.externalIds).some((key) => keys.has(key))) ?? null;
}

/** Whether a title is on the watchlist; until the list is read, as the title said. */
export function onWatchlist(item: { kind: string; externalIds?: readonly ExternalId[]; onWatchlist?: boolean }): boolean {
  return watchlist.loaded ? !!entryFor(item.kind, item.externalIds) : !!item.onWatchlist;
}

/** Only films and series go on it, and only ones a provider knows. */
export const watchable = (item: { kind: string; externalIds?: readonly ExternalId[] } | null | undefined): boolean =>
  !!item && (item.kind === "MOVIE" || item.kind === "SERIES") && !!item.externalIds?.length;

/** Put a title on the watchlist or take it off. */
export async function toggleWatchlist(item: Requestable): Promise<void> {
  if (!watchlist.loaded) await loadWatchlist();
  const entry = entryFor(item.kind, item.externalIds);
  try {
    if (entry) {
      watchlist.items = watchlist.items.filter((other) => other.key !== entry.key);
      try {
        await request(REMOVE_FROM_WATCHLIST, { key: entry.key });
      } catch (cause) {
        watchlist.items = [entry, ...watchlist.items];
        throw cause;
      }
      toast(`${item.title} is off your watchlist`, "success");
      return;
    }
    const input = { kind: item.kind, externalIds: idInputs(item.externalIds), title: item.title, year: item.year ?? null, posterUrl: item.posterUrl ?? null };
    const added = (await request(ADD_TO_WATCHLIST, { input })).addToWatchlist;
    watchlist.items = [added, ...watchlist.items.filter((other) => other.key !== added.key)];
    if (added.request) noteRequest(added.request);
    toast(`${item.title} is on your watchlist`, "success");
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
  }
}

// ---- notifications ------------------------------------------------------------------

export const notifications = $state({ unread: 0, version: 0 });

// ---- following the viewer -------------------------------------------------------------

/**
 * Follow the viewer's requests and unread notifications for as long as they're
 * signed in, and read what Discover may do. Returns the disposer, which also
 * forgets everything here, so the next viewer starts clean.
 */
export function followViewer(): () => void {
  let current = true;
  const isCurrent = () => current;
  void loadDiscovery(isCurrent);
  const readCount = () => request(UNREAD_NOTIFICATIONS).then((data) => { if (current) notifications.unread = data.unreadNotificationCount; }, () => {});
  void readCount();
  const stops: (() => void)[] = [];
  if (canSubscribe()) {
    stops.push(subscribe(MEDIA_REQUEST_UPDATES, {}, (data) => noteRequest(data.mediaRequestUpdates), (live) => {
      // What changed while the socket was down is gone; what's shown reads itself again.
      if (live) pushed.version++;
    }));
    stops.push(subscribe(UNREAD_NOTIFICATION_UPDATES, {}, (data) => {
      notifications.unread = data.unreadNotificationCount;
      notifications.version++;
    }, (live) => { if (live) void readCount(); }));
  }
  return () => {
    current = false;
    for (const stop of stops) stop();
    forgetViewer();
  };
}

/** Forget everything of the viewer's here, so the next one starts clean. */
export function forgetViewer(): void {
  Object.assign(discovery, { loaded: false, enabled: false, canRequestMovies: false, canRequestSeries: false, canRequestUhd: false, acquisition: false });
  pushed.byKey = {};
  pushed.version++;
  Object.assign(watchlist, { items: [], loaded: false, loading: false, error: "" });
  notifications.unread = 0;
  requestDialog.item = null;
  Object.assign(requestPrefs, { watchlist: false, watchlistAllowed: false, loaded: false });
}

// ---- requesting from the watchlist ----------------------------------------------------

export const requestPrefs = $state<{ watchlist: boolean; watchlistAllowed: boolean; loaded: boolean }>({ watchlist: false, watchlistAllowed: false, loaded: false });

export async function loadRequestPrefs(): Promise<void> {
  try {
    Object.assign(requestPrefs, (await request(REQUEST_PREFERENCES)).requestPreferences, { loaded: true });
  } catch { /* the toggle stays hidden */ }
}

export async function setWatchlistRequests(on: boolean): Promise<void> {
  const before = requestPrefs.watchlist;
  requestPrefs.watchlist = on;
  try {
    Object.assign(requestPrefs, (await request(SET_REQUEST_PREFERENCES, { watchlist: on })).setRequestPreferences);
    toast(on ? "Titles you add to your Watchlist are requested for you" : "Your Watchlist no longer requests for you", "success");
  } catch (cause) {
    requestPrefs.watchlist = before;
    toast(cause instanceof Error ? cause.message : String(cause), "error");
  }
}
