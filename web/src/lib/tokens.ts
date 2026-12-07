// SPDX-License-Identifier: AGPL-3.0-only
//
// Token storage and single-flight refresh, free of any framework import so
// every transport (the fetch client, the WebSocket client, a future
// GraphQL-client plugin) shares one copy of the session.

import { ApiError, redeemRefreshToken } from "$refresh";

export interface SessionResult { token?: string; accessToken?: string; refreshToken: string }

/** Why the session ended; `reused` means the server saw a replayed refresh token and revoked the session. */
export class SessionExpiredError extends Error {
  constructor(readonly reason: "expired" | "reused") {
    super(reason === "reused" ? "You were signed out because this session was used from somewhere else." : "Your session has expired.");
    this.name = "SessionExpiredError";
  }
}

export const GRAPHQL_URL = "/graphql";
const ACCESS_KEY = "noflex.accessToken";
const REFRESH_KEY = "noflex.refreshToken";
const TAB_KEY = "noflex.tabId";
// Long enough for a reloading tab's previous document to release its lock.
const TAB_CLAIM_WAIT_MS = 3000;
// A cached document lets go within a millisecond or two of being asked; a
// copied tab waits this long before getting its own session.
const TAB_COPY_WAIT_MS = 500;

const browser = typeof window !== "undefined" && typeof sessionStorage !== "undefined";

// Tokens live in sessionStorage by design: they die with the tab and are
// never readable from another origin's storage partition.
let accessToken: string | null = browser ? sessionStorage.getItem(ACCESS_KEY) : null;
let refreshToken: string | null = browser ? sessionStorage.getItem(REFRESH_KEY) : null;
let refreshPromise: Promise<void> | null = null;
let expiredHandler: (error: SessionExpiredError) => void = () => {};

// "Duplicate tab" clones sessionStorage, so two tabs would spend one refresh
// token and the server's reuse detection would revoke the session for both.
// Each tab holds a lock named after its id while it lives; a tab that cannot
// take the lock for an inherited id is the copy and drops the session, to get
// one of its own from the tab it copied (`$lib/tabs`).
const tabClaim: Promise<void> = browser ? claimTab() : Promise.resolve();
/** Settles once this tab knows whether the session in its storage is its own. */
export const tabReady = (): Promise<void> => tabClaim;

function holdTabLock(id: string, waitMs: number): Promise<boolean> {
  return new Promise((resolve) => {
    navigator.locks
      .request(`noflex.tab:${id}`, { signal: AbortSignal.timeout(waitMs) }, () => { resolve(true); return new Promise<never>(() => {}); })
      .catch((error: unknown) => resolve(!(error instanceof DOMException && (error.name === "TimeoutError" || error.name === "AbortError"))));
  });
}

async function claimTab(): Promise<void> {
  if (!("locks" in navigator)) return;
  const inherited = sessionStorage.getItem(TAB_KEY);
  // The lock is asked for, never looked up: this tab's previous document,
  // kept in the back/forward cache after a typed address or a link, still
  // holds it, and `locks.query()` says so, but asking evicts that document
  // and is granted at once. A lock that stays held is the original tab's.
  // A reload waits longer, for its previous document to unload.
  const reload = (performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming | undefined)?.type === "reload";
  if (inherited && await holdTabLock(inherited, reload ? TAB_CLAIM_WAIT_MS : TAB_COPY_WAIT_MS)) return;
  if (inherited) clearSession();
  const id = crypto.randomUUID();
  sessionStorage.setItem(TAB_KEY, id);
  await holdTabLock(id, TAB_CLAIM_WAIT_MS);
}

/** Register the one handler told when the server ends the session. */
export function onSessionExpired(handler: (error: SessionExpiredError) => void): void { expiredHandler = handler; }
export function hasSession(): boolean { return Boolean(refreshToken); }
/** The access token requests are currently sent with; pass it back to `refreshAccessToken` after a rejection. */
export function currentAccessToken(): string | null { return accessToken; }

/** The server requests currently go to, when it isn't this page's own. */
let activeServer: { origin: string; apiKey: string } | null = null;
/** Direct application requests and media URLs at a linked server, or back home with `null`. */
export function useServer(server: { origin: string; apiKey: string } | null): void { activeServer = server; }
export function usingLinkedServer(): boolean { return activeServer !== null; }
export function activeGraphqlUrl(): string { return activeServer ? `${activeServer.origin}${GRAPHQL_URL}` : GRAPHQL_URL; }
/** Credentials for the active server. `authHeaders` always means this page's own. */
export function activeHeaders(): Record<string, string> { return activeServer ? { Authorization: `Bearer ${activeServer.apiKey}` } : authHeaders(); }
/** A URL from an API response as this page must request it: responses use paths relative to the server that sent them. */
export function mediaUrl<Url extends string | null | undefined>(url: Url): Url | string { return activeServer && url?.startsWith("/") ? `${activeServer.origin}${url}` : url; }

export function authHeaders(): Record<string, string> { return accessToken ? { Authorization: `Bearer ${accessToken}` } : {}; }

export function saveSession(result: SessionResult): void {
  const nextAccess = result.token ?? result.accessToken;
  if (!nextAccess || !result.refreshToken) throw new Error("The server returned an incomplete session.");
  accessToken = nextAccess;
  refreshToken = result.refreshToken;
  if (browser) {
    sessionStorage.setItem(ACCESS_KEY, accessToken);
    sessionStorage.setItem(REFRESH_KEY, refreshToken);
  }
}

export function clearSession(): void {
  accessToken = null;
  refreshToken = null;
  if (!browser) return;
  sessionStorage.removeItem(ACCESS_KEY);
  sessionStorage.removeItem(REFRESH_KEY);
}

function expire(error: SessionExpiredError): never {
  clearSession();
  expiredHandler(error);
  throw error;
}

const redeem = (token: string): Promise<SessionResult> => redeemRefreshToken(GRAPHQL_URL, token);

/**
 * Rotate the token pair, then let the caller retry with `authHeaders()`.
 * Single-flight: every caller during one refresh shares it, because a
 * second refresh with the same token looks like replay to the server.
 * Pass the access token a rejected request carried (`currentAccessToken()`
 * at send time) to skip refreshing when another caller already replaced it.
 * A server refusal, or no session at all, clears the session, fires the
 * expired handler once, and rejects with `SessionExpiredError`; an
 * unreachable server rejects with a plain `Error` and keeps the session.
 */
export function refreshAccessToken(staleAccess?: string | null): Promise<void> {
  if (staleAccess !== undefined && staleAccess !== accessToken && accessToken) return Promise.resolve();
  refreshPromise ??= (async () => {
    await tabClaim;
    const token = refreshToken;
    if (!token) return expire(new SessionExpiredError("expired"));
    try {
      saveSession(await redeem(token));
    } catch (error) {
      if (!(error instanceof ApiError)) throw error;
      // A sign-in that finished mid-refresh owns the session now.
      if (refreshToken !== token) return;
      return expire(new SessionExpiredError(error.codes.includes("REFRESH_TOKEN_REUSED") ? "reused" : "expired"));
    }
  })().finally(() => { refreshPromise = null; });
  return refreshPromise;
}
