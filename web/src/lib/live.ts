// SPDX-License-Identifier: AGPL-3.0-only
//
// Subscriptions over one shared `graphql-transport-ws` socket, adapted to
// Houdini's subscription plugin. Browsers can't put headers on an upgrade,
// so the bearer token rides in `connection_init`.

import { createClient } from "graphql-ws";
import type { SubscriptionClient } from "$houdini/runtime/plugins/subscription";
import { authHeaders, currentAccessToken, refreshAccessToken } from "$lib/tokens.js";

// The server closes a refused `connection_init` with 4403 (Forbidden).
const REFUSED = new Set([4403]);

const reconnectListeners = new Set<() => void>();
const stateListeners = new Set<(connected: boolean) => void>();
let connected = false;
let refusedHandler: () => void = () => {};
let everConnected = false;
let initAccess: string | null = null;
let refreshing: Promise<void> | null = null;
// Whether a token refresh was already spent on a refusal since the last ack.
let refreshed = false;

// The server pings every 15 s, and status is pushed only when it changes:
// this long without a word means the socket died silently (a laptop asleep,
// a network change), so it's dropped and reconnected.
const SILENT_MS = 35_000;
let silence: ReturnType<typeof setTimeout> | undefined;
const heard = () => {
  clearTimeout(silence);
  silence = setTimeout(() => socket.terminate(), SILENT_MS);
};

const isRefusal = (error: unknown) => typeof error === "object" && error !== null && "code" in error && REFUSED.has((error as { code: number }).code);

const socket = createClient({
  url: () => `${location.protocol === "https:" ? "wss:" : "ws:"}//${location.host}/graphql/ws`,
  connectionParams: () => {
    initAccess = currentAccessToken();
    return authHeaders();
  },
  lazy: true,
  retryAttempts: Infinity,
  // Drops (the server's periodic re-validation, a restart, a flaky network)
  // reconnect; a refusal needs a fresh token first, handled per subscription.
  shouldRetry: (event) => typeof event === "object" && event !== null && "code" in event && !isRefusal(event),
  retryWait: (retries) => new Promise((resolve) => setTimeout(resolve, Math.min(30_000, 500 * 2 ** retries) * (0.75 + Math.random() * 0.5))),
  on: {
    message: heard,
    connected: () => {
      heard();
      refreshed = false;
      setConnected(true);
      if (everConnected) for (const listener of reconnectListeners) listener();
      everConnected = true;
    },
    closed: () => {
      clearTimeout(silence);
      setConnected(false);
    },
  },
});

function setConnected(value: boolean) {
  if (connected === value) return;
  connected = value;
  for (const listener of stateListeners) listener(value);
}

/**
 * Call `listener` with whether the socket is connected, now and on every
 * change. It connects only while something is subscribed. Returns the
 * disposer.
 */
export function onLiveState(listener: (connected: boolean) => void): () => void {
  stateListeners.add(listener);
  listener(connected);
  return () => { stateListeners.delete(listener); };
}

/** Called when the socket is still refused after a token refresh. */
export function onLiveRefused(handler: () => void): void { refusedHandler = handler; }

export function isLiveConnected(): boolean {
  return connected;
}

/**
 * Subscribe to a GraphQL subscription while falling back to interval polling
 * (`fallBack` every `pollMs`) only when the WebSocket is disconnected or the
 * subscription refuses. Re-runs `fallBack` after a reconnect to catch up.
 */
export function followSubscription<T>(
  store: {
    subscribe: (run: (r: { data: T | null; errors?: unknown[] | null }) => void) => () => void;
    listen: () => unknown;
    unlisten: () => unknown;
  },
  onData: (data: T) => void,
  fallBack: () => void,
  pollMs: number,
  graceMs = 3000,
): () => void {
  let timer: ReturnType<typeof setInterval> | undefined;
  let grace: ReturnType<typeof setTimeout> | undefined;
  let refused = false;
  const stopPolling = () => {
    clearInterval(timer);
    timer = undefined;
  };
  const startPolling = () => {
    if (timer !== undefined) return;
    timer = setInterval(fallBack, pollMs);
    fallBack();
  };
  const off = store.subscribe((result) => {
    if (result.errors?.length) {
      refused = true;
      startPolling();
      return;
    }
    if (result.data) onData(result.data);
  });
  void store.listen();
  const offState = onLiveState((up) => {
    clearTimeout(grace);
    if (up && !refused) stopPolling();
    else if (!up) grace = setTimeout(startPolling, graceMs);
  });
  const offReconnect = onReconnect(() => fallBack());
  return () => {
    clearTimeout(grace);
    stopPolling();
    offState();
    offReconnect();
    off();
    void store.unlisten();
  };
}

/**
 * Run `listener` after every reconnect: events that fired while the socket
 * was down are lost, so subscribers refetch what they mirror. Returns the
 * disposer.
 */
export function onReconnect(listener: () => void): () => void {
  reconnectListeners.add(listener);
  return () => { reconnectListeners.delete(listener); };
}

export const live: SubscriptionClient = {
  subscribe(payload, handlers) {
    let active = true;
    let dispose = () => {};
    const start = () => {
      dispose = socket.subscribe(payload as { query: string }, {
        next: (value) => handlers.next(value as Parameters<typeof handlers.next>[0]),
        complete: handlers.complete,
        error: (error) => {
          if (!active) return;
          if (!isRefusal(error)) { handlers.error(error as {}); return; }
          // Usually an expired access token: refresh once and resubscribe.
          // Refused again with a fresh token means the session itself is gone.
          if (!refreshing && refreshed) {
            refusedHandler();
            handlers.error(new Error("Live updates need you to sign in again."));
            return;
          }
          refreshed = true;
          refreshing ??= refreshAccessToken(initAccess).finally(() => { refreshing = null; });
          refreshing.then(() => { if (active) start(); }, (cause) => { if (active) handlers.error(cause); });
        },
      });
    };
    start();
    return () => {
      active = false;
      dispose();
    };
  },
};
