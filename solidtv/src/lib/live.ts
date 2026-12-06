// SPDX-License-Identifier: AGPL-3.0-only
//
// GraphQL subscriptions over one shared `graphql-transport-ws` socket, through
// `graphql-ws` as on the web. The token rides in `connection_init`, because a
// browser's WebSocket can't set headers. Only the hosts with a WebSocket can
// use it; NativeScript's runtime has none. Not urql's `subscriptionExchange`: the
// retries, refusal handling and `onLive` are the TV's own, and nothing here is cached.

import { stringifyDocument } from "@urql/core";
import { createClient, type Client } from "graphql-ws";
import { authHeaders, currentAccessToken, graphqlUrl, refreshAccessToken } from "$lib/tokens.js";
import type { Document } from "$lib/graphql.js";
import type { ResultOf, VariablesOf } from "$lib/graphql/tada.js";

// The server closes a refused `connection_init` with 4403 (Forbidden).
const REFUSED = 4403;
const RETRY_MIN_MS = 500;
const RETRY_MAX_MS = 30_000;
const SILENT_MS = 35_000;

export const canSubscribe = () => typeof WebSocket !== "undefined";

const backoff = (failures: number) => Math.min(RETRY_MAX_MS, RETRY_MIN_MS * Math.pow(2, failures)) * (0.75 + Math.random() * 0.5);
const isRefusal = (error: unknown) => typeof error === "object" && error !== null && (error as { code?: unknown }).code === REFUSED;

function socketUrl(): string {
  const base = graphqlUrl();
  const absolute = /^https?:/.test(base) ? base : `${location.origin}${base}`;
  return `${absolute.replace(/^http/, "ws")}/ws`;
}

// Told when the socket closes, so each subscription stops counting as live.
const closedListeners = new Set<() => void>();
let client: Client | null = null;
let sentAccess: string | null = null;
let refreshing: Promise<void> | null = null;

// The server pings every 15 s, and pushes may be rare: this long without a word means the socket died
// silently (the TV asleep, the network gone), and terminating it is the quick way to reconnect.
let silence: ReturnType<typeof setTimeout> | undefined;
const heard = () => {
  clearTimeout(silence);
  silence = setTimeout(() => client?.terminate(), SILENT_MS);
};

// Made on first use: `createClient` throws where there's no WebSocket, and nothing may touch `location` at import.
function shared(): Client {
  client ??= createClient({
    url: socketUrl,
    connectionParams: () => {
      sentAccess = currentAccessToken();
      return authHeaders();
    },
    lazy: true,
    retryAttempts: Infinity,
    // Drops (a restart, the server's periodic re-validation, a flaky network) reconnect, and every
    // subscription resumes on the new socket. A refusal needs a fresh token first: see `subscribe`.
    shouldRetry: (event) => typeof event === "object" && event !== null && "code" in event && !isRefusal(event),
    retryWait: (retries) => new Promise((resolve) => setTimeout(resolve, backoff(retries))),
    on: {
      connected: heard,
      message: heard,
      closed: () => {
        clearTimeout(silence);
        for (const listener of closedListeners) listener();
      },
    },
  });
  return client;
}

/** Reconnect as whoever is active now, on whichever server: the socket speaks for the viewer it opened as. */
export function resetLive(): void { client?.terminate(); }

/**
 * Deliver each event's data to `onData` until the returned function is called, resuming when the socket drops.
 * `onLive` hears whether events are arriving, for a caller that fills the gaps some other way: true from the
 * subscription's first event on a socket, so one the server refuses never counts, false once that socket closes.
 */
export function subscribe<D extends Document>(document: D, variables: VariablesOf<D>, onData: (data: ResultOf<D>) => void, onLive?: (live: boolean) => void): () => void {
  let stopped = false;
  let failures = 0;
  let live = false;
  let dispose = () => {};
  let timer: ReturnType<typeof setTimeout> | undefined;
  const setLive = (next: boolean) => {
    if (next === live) return;
    live = next;
    onLive?.(next);
  };
  const onClosed = () => setLive(false);
  closedListeners.add(onClosed);

  const again = () => {
    if (stopped) return;
    timer = setTimeout(start, backoff(failures++));
  };

  function start(): void {
    if (stopped) return;
    dispose = shared().subscribe({ query: stringifyDocument(document), variables }, {
      // Only data counts: a subscription the server rejects answers with errors alone, then ends.
      next: (value) => {
        if (!value.data) return;
        failures = 0;
        setLive(true);
        onData(value.data as ResultOf<D>);
      },
      // The server ends these only when it refuses one or is going away: try again in a while.
      complete: () => {
        if (stopped) return;
        setLive(false);
        again();
      },
      error: (error) => {
        if (stopped) return;
        setLive(false);
        if (!isRefusal(error)) { again(); return; }
        // Usually an expired access token: take a fresh one, then resubscribe. A session that is gone ends up signed out.
        refreshing ??= refreshAccessToken(sentAccess).finally(() => { refreshing = null; });
        refreshing.then(again, () => {});
      },
    });
  }

  start();
  return () => {
    stopped = true;
    clearTimeout(timer);
    closedListeners.delete(onClosed);
    dispose();
  };
}
