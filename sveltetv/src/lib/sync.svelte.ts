// SPDX-License-Identifier: AGPL-3.0-only
//
// Carries watch state between the home server and linked ones on TV, mirroring
// web/src/lib/sync.ts so finishing a title or toggling watched status keeps
// every server up to date.

import { LINKED_SERVER_SYNCED, SYNC_WATCH_STATE, WATCH_SYNC_ITEMS } from "$lib/graphql/documents.js";
import { currentAccessToken, graphqlUrl } from "$lib/tokens.js";

export interface LinkedServer {
  id: string;
  origin: string;
  name: string;
  apiKey: string;
  syncEnabled: boolean;
  syncedUntil: string | null;
}

export interface SyncItem {
  externalIds: { namespace: string; value: string }[];
  season: number | null;
  episode: number | null;
  played: boolean;
  positionMs: number | null;
  lastPlayed: string;
}

const FIRST_SYNC_DAYS = 90;
const SYNC_DEADLINE_MS = 30_000;
const DEFER_SYNC_MS = 2000;

let linked: LinkedServer[] = [];
let running: Promise<void> | null = null;
let deferred: ReturnType<typeof setTimeout> | undefined;

export function setLinkedServers(list: readonly LinkedServer[]): void {
  linked = list.map((server) => ({ ...server }));
  if (!list.length && deferred !== undefined) {
    clearTimeout(deferred);
    deferred = undefined;
  }
}

export function listLinkedServers(): readonly LinkedServer[] {
  return linked;
}

const asInput = (items: readonly SyncItem[]): SyncItem[] =>
  items.map(({ externalIds, season, episode, played, positionMs, lastPlayed }) => ({
    externalIds: externalIds.map(({ namespace, value }) => ({ namespace, value })),
    season,
    episode,
    played,
    positionMs,
    lastPlayed,
  }));

async function postGraphql<Data>(
  endpoint: string,
  token: string,
  query: string,
  variables: Record<string, unknown>,
): Promise<Data> {
  const response = await fetch(endpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${token}`,
    },
    body: JSON.stringify({ query, variables }),
    signal: AbortSignal.timeout(SYNC_DEADLINE_MS),
  });
  if (!response.ok) throw new Error(`The server returned ${response.status}.`);
  const payload = await response.json();
  if (payload.errors?.length) {
    throw new Error(payload.errors.map((e: { message: string }) => e.message).join("; "));
  }
  return payload.data as Data;
}

async function syncWith(
  server: LinkedServer,
  home: { endpoint: string; token: string },
): Promise<void> {
  const startedAt = new Date().toISOString();
  const since =
    server.syncedUntil ?? new Date(Date.now() - FIRST_SYNC_DAYS * 86_400_000).toISOString();
  const remoteEndpoint = `${server.origin.replace(/\/+$/, "")}/graphql`;
  const [ours, theirs] = await Promise.all([
    postGraphql<{ watchSyncItems: SyncItem[] }>(home.endpoint, home.token, WATCH_SYNC_ITEMS.raw, { since }),
    postGraphql<{ watchSyncItems: SyncItem[] }>(remoteEndpoint, server.apiKey, WATCH_SYNC_ITEMS.raw, { since }),
  ]);
  const apply = (endpoint: string, token: string, items: readonly SyncItem[]) =>
    items.length
      ? postGraphql(endpoint, token, SYNC_WATCH_STATE.raw, { items: asInput(items) })
      : Promise.resolve();
  await Promise.all([
    apply(remoteEndpoint, server.apiKey, ours.watchSyncItems),
    apply(home.endpoint, home.token, theirs.watchSyncItems),
  ]);
  await postGraphql(home.endpoint, home.token, LINKED_SERVER_SYNCED.raw, {
    id: server.id,
    until: startedAt,
  });
  server.syncedUntil = startedAt;
}

/**
 * Sync watch state two-way with every linked server that allows it and has an
 * API key. Safe to call repeatedly: concurrent invocations share the in-flight
 * sync, and failures are swallowed so offline peers retry later.
 */
export function syncWatchState(): Promise<void> {
  running ??= (async () => {
    const token = currentAccessToken();
    const homeEndpoint = graphqlUrl();
    if (!token || !homeEndpoint.startsWith("http")) return;
    const home = { endpoint: homeEndpoint, token };
    const targets = linked.filter((server) => server.syncEnabled && server.apiKey);
    await Promise.all(
      targets.map((server) =>
        syncWith(server, home).catch((error: unknown) => {
          console.warn(`Couldn't sync watch state with ${server.name}; will retry.`, error);
        }),
      ),
    );
  })().finally(() => {
    running = null;
  });
  return running;
}

/** Wait briefly after progress/play stops so home commits finish first. */
export function scheduleSyncWatchState(): void {
  if (!linked.some((server) => server.syncEnabled && server.apiKey)) return;
  clearTimeout(deferred);
  deferred = setTimeout(() => {
    deferred = undefined;
    void syncWatchState();
  }, DEFER_SYNC_MS);
}
