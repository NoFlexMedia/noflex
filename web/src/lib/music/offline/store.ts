// SPDX-License-Identifier: AGPL-3.0-only
//
// Where kept music lives in the browser, one account at a time. An account is
// a server and a person on it (`<server id>:<user id>`), and everything of
// theirs is named after it, so signing out deletes it whole:
//
// - `noflex-music:<account>` (IndexedDB): what's kept, each track's facts,
//   the sweet fades between them, the playback cache's index, and the journal.
// - `noflex-music:<account>` (Cache Storage): kept tracks' bytes and their
//   albums' art, keyed by made-up same-origin paths nothing serves.
// - `noflex-music-cache:<account>` (Cache Storage): the playback cache's bytes.
//
// Bytes go to Cache Storage rather than the origin private file system: every
// browser has it, `put` streams a response to disk and keeps nothing of one
// that broke off, and a match hands back a disk-backed body to read as it
// plays. The service worker only ever deletes its own `noflex-shell-` caches.

const STORES = ["sources", "tracks", "transitions", "cached", "meta"] as const;
export type StoreName = (typeof STORES)[number];

const KEYS: Record<StoreName, string | null> = { sources: "key", tracks: "id", transitions: "key", cached: "id", meta: null };

export const dbName = (account: string): string => `noflex-music:${account}`;
export const keptCacheName = (account: string): string => `noflex-music:${account}`;
export const playedCacheName = (account: string): string => `noflex-music-cache:${account}`;

/** The made-up path a kept track's bytes are filed under. */
export const audioKey = (trackId: string): string => `/offline/music/audio/${encodeURIComponent(trackId)}`;
/** And a cached copy's. */
export const cachedKey = (trackId: string): string => `/offline/music/cache/${encodeURIComponent(trackId)}`;
/** And an album's or artist's art. */
export const artKey = (workId: string): string => `/offline/music/art/${encodeURIComponent(workId)}`;

const done = <T>(request: IDBRequest<T>): Promise<T> => new Promise((resolve, reject) => {
  request.onsuccess = () => resolve(request.result);
  request.onerror = () => reject(request.error);
});

/** One account's database. */
export class AccountDb {
  constructor(readonly account: string, private readonly db: IDBDatabase) {}

  static open(account: string): Promise<AccountDb> {
    const request = indexedDB.open(dbName(account), 1);
    request.onupgradeneeded = () => {
      for (const name of STORES) {
        if (request.result.objectStoreNames.contains(name)) continue;
        const keyPath = KEYS[name];
        request.result.createObjectStore(name, keyPath ? { keyPath } : undefined);
      }
    };
    return done(request).then((db) => {
      const opened = new AccountDb(account, db);
      // Signing out elsewhere deletes the database: let it.
      db.onversionchange = () => db.close();
      return opened;
    });
  }

  #store(name: StoreName, mode: IDBTransactionMode): IDBObjectStore {
    return this.db.transaction(name, mode).objectStore(name);
  }

  all<T>(name: StoreName): Promise<T[]> { return done(this.#store(name, "readonly").getAll()) as Promise<T[]>; }
  get<T>(name: StoreName, key: string): Promise<T | undefined> { return done(this.#store(name, "readonly").get(key)) as Promise<T | undefined>; }

  /** Write `values` in one transaction; for `meta`, `key` names the record. */
  put(name: StoreName, values: unknown[], key?: string): Promise<void> {
    const transaction = this.db.transaction(name, "readwrite");
    const store = transaction.objectStore(name);
    // Reactive proxies don't clone into IndexedDB; what's stored is plain JSON anyway.
    for (const value of values) store.put(JSON.parse(JSON.stringify(value)), key);
    return new Promise((resolve, reject) => {
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(transaction.error);
      transaction.onabort = () => reject(transaction.error);
    });
  }

  remove(name: StoreName, keys: string[]): Promise<void> {
    const transaction = this.db.transaction(name, "readwrite");
    const store = transaction.objectStore(name);
    for (const key of keys) store.delete(key);
    return new Promise((resolve, reject) => {
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(transaction.error);
    });
  }

  close(): void { this.db.close(); }
}

/** Delete everything kept for `account`: its database and both caches. */
export async function forgetAccount(account: string): Promise<void> {
  await Promise.all([
    caches.delete(keptCacheName(account)).catch(() => false),
    caches.delete(playedCacheName(account)).catch(() => false),
    new Promise<void>((resolve) => {
      const request = indexedDB.deleteDatabase(dbName(account));
      request.onsuccess = request.onerror = () => resolve();
      // Another tab holding it open closes it on `versionchange`; this waits for that.
      request.onblocked = () => {};
    }),
  ]);
}

// ---- who has music here ---------------------------------------------------------------------

/**
 * The accounts with music kept in this browser, and enough of each to open
 * Music for them while their server is away: no token, only who they are.
 */
export interface KeptAccount {
  account: string;
  server: { id: string; name: string; version?: string; backend?: string };
  viewer: { id: string; username: string; name: string | null };
}

const DIRECTORY = "noflex.music.offline";

export function keptAccounts(): KeptAccount[] {
  try {
    const list = JSON.parse(localStorage.getItem(DIRECTORY) ?? "[]");
    return Array.isArray(list) ? list.filter((entry) => typeof entry?.account === "string") : [];
  } catch {
    return [];
  }
}

function writeDirectory(list: KeptAccount[]): void {
  try {
    if (list.length) localStorage.setItem(DIRECTORY, JSON.stringify(list));
    else localStorage.removeItem(DIRECTORY);
  } catch { /* private mode: offline start needs this tab's own session then */ }
}

export function rememberAccount(entry: KeptAccount): void {
  writeDirectory([...keptAccounts().filter((each) => each.account !== entry.account), entry]);
}

export function forgetAccountEntry(account: string): void {
  writeDirectory(keptAccounts().filter((each) => each.account !== account));
}
