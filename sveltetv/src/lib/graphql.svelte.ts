// SPDX-License-Identifier: AGPL-3.0-only
//
// One Houdini client and normalized cache per viewer. `request` sends one
// operation; `createQuery` draws from the cache and keeps listening to it.

import { fetch as fetchPlugin, getCurrentConfig, HoudiniClient } from "$houdini/runtime";
import type { RequestHandler } from "$houdini/runtime/plugins/fetch";
import { ArtifactKind, CachePolicy, DataSource, type CachePolicies, type GraphQLError } from "houdini/runtime";
import { untrack } from "svelte";
import { ApiError, gatewayUnavailable, SERVER_UNAVAILABLE, UNREACHABLE } from "$refresh";
import { normalizedCache } from "$lib/graphql/cache.js";
import type { Args, Document, ResultOf, VariablesOf } from "$lib/graphql/document.js";
import { LOOKUPS } from "$lib/graphql/policies.js";
import { activeAccount, authHeaders, currentAccessToken, graphqlUrl, hasSession, refreshAccessToken } from "$lib/tokens.js";

export { isConnectionError } from "$refresh";
export type { Document } from "$lib/graphql/document.js";

const AUTH_ERROR = /authentication required|invalid token|token expired|unauthenticated/i;
const uncached = new Set(["Login", "Logout", "LockSession", "UnlockSession", "CreateDeviceCode", "PollDeviceCode", "RememberedProfiles"]);

interface RequestOptions {
  /** A refused token isn't the active one's to refresh. */
  noRefresh?: boolean;
  /** Prevent queued sends and auth retries after the caller's session or action has changed. */
  isCurrent?: () => boolean;
  policy?: CachePolicies;
}

type RequestMetadata = Pick<RequestOptions, "noRefresh" | "isCurrent">;

function requireCurrent(isCurrent: () => boolean): void {
  if (!isCurrent()) throw new Error("This request is no longer current.");
}

function sender(url: string, inScope: () => boolean): RequestHandler {
  return async ({ fetch, name, text, variables, metadata }) => {
    const { noRefresh, isCurrent } = (metadata ?? {}) as RequestMetadata;
    const maySend = () => inScope() && (isCurrent?.() ?? true);
    // The caller can close playback in the same turn it queues a replacement.
    if (isCurrent) await Promise.resolve();
    const requestBody = JSON.stringify({ operationName: name, query: text, variables });
    const post = async (refreshAllowed: boolean): ReturnType<RequestHandler> => {
      requireCurrent(maySend);
      const sentAccess = currentAccessToken();
      const retry = async () => {
        requireCurrent(maySend);
        await refreshAccessToken(sentAccess);
        return post(false);
      };
      let response: Response;
      try {
        response = await fetch(url, { method: "POST", body: requestBody, headers: { Accept: "application/json", "Content-Type": "application/json", ...authHeaders() } });
      } catch (cause) {
        if (cause instanceof Error && cause.name === "AbortError") throw cause;
        throw new Error(UNREACHABLE);
      }
      if (!response.ok) {
        if (refreshAllowed && hasSession() && (response.status === 401 || response.status === 403)) return retry();
        if (gatewayUnavailable(response.status)) throw new Error(SERVER_UNAVAILABLE);
        const message = `The server returned ${response.status}.`;
        throw response.status < 500 ? new ApiError(message) : new Error(message);
      }
      let body: string;
      try { body = await response.text(); } catch { throw new Error(UNREACHABLE); }
      // A successful late playback response is still needed to stop its unused stream.
      let payload: Awaited<ReturnType<RequestHandler>>;
      try { payload = JSON.parse(body); } catch { throw new Error("The server returned an unreadable response."); }
      if (refreshAllowed && hasSession() && payload?.errors?.some((item) => AUTH_ERROR.test(item.message))) return retry();
      return { data: payload?.data ?? null, errors: payload?.errors ?? null };
    };
    return post(!noRefresh);
  };
}

function refused(errors: readonly GraphQLError[]): ApiError {
  return new ApiError(
    errors.map((item) => item.message).join("; "),
    errors.flatMap((item) => {
      const code = (item.extensions as Record<string, unknown> | undefined)?.code;
      return typeof code === "string" ? [code] : [];
    }),
    (errors[0]?.extensions ?? {}) as Record<string, unknown>,
  );
}

// A new viewer gets an empty cache, including while an old operation is still on the wire.
let current: ReturnType<typeof makeClient> | null = null;
let epoch = $state(0);

function makeClient(url: string, viewer: string | null, generation: number) {
  const inScope = () => epoch === generation && graphqlUrl() === url && (activeAccount()?.id ?? null) === viewer;
  const cache = normalizedCache(getCurrentConfig());
  return { ...cache, inScope, client: new HoudiniClient({ cache: cache.cache, plugins: [fetchPlugin(sender(url, inScope))] }) };
}

// No server or viewer is known at import time.
const client = () => current?.inScope() ? current : (current = makeClient(graphqlUrl(), activeAccount()?.id ?? null, epoch));

export function resetCache(): void {
  current = null;
  epoch += 1;
}
/** Changes with the viewer: something put together from answers asked for before then belongs to the last one. */
export const cacheEpoch = (): number => epoch;

const policyOf = (document: Document) => document.kind === ArtifactKind.Query ? document.policy ?? CachePolicy.NetworkOnly : CachePolicy.NetworkOnly;
const variablesOf = (document: Document, variables: object | undefined) => ({ ...document.input?.defaults, ...variables });
// These are client caches even when the TV's GraphQL tests run in Node.
const cacheParams = { serverSideFallback: false };

/** Send one operation and return its data. With CacheAndNetwork, refresh behind a cached answer. */
export async function request<D extends Document>(document: D, ...[variables, options]: Args<D, [options?: RequestOptions]>): Promise<ResultOf<D>> {
  if (options?.isCurrent) requireCurrent(options.isCurrent);
  const owner = client();
  const params = variablesOf(document, variables);
  const policy = uncached.has(document.name) ? CachePolicy.NoCache : options?.policy ?? policyOf(document);
  const result = await owner.client.observe<ResultOf<D>, VariablesOf<D>>({ artifact: document }).send({
    variables: params,
    policy: policy === CachePolicy.CacheOrNetwork && owner.stale(document, params) ? CachePolicy.NetworkOnly : policy,
    metadata: options,
    fetch: globalThis.fetch,
    cacheParams: { ...cacheParams, disableSubscriptions: true },
  });
  if (result.errors?.length) throw refused(result.errors);
  if (!result.data) throw new Error("The server returned an empty response.");
  if (owner.inScope()) owner.record(document, params, result.data);
  return result.data;
}

/** Read what playing a title or a card's menu needs of it: from the cache when it's there (`LOOKUPS`). */
export function lookup<D extends Document>(document: D, ...[variables, options]: Args<D, [options?: Pick<RequestOptions, "isCurrent">]>): Promise<ResultOf<D>> {
  if (!LOOKUPS.has(document.name)) throw new Error(`${document.name} isn't read as a lookup; add it to LOOKUPS`);
  return request<Document>(document, variables ?? {}, { ...options, policy: CachePolicy.CacheOrNetwork }) as Promise<ResultOf<D>>;
}

/** Fetch into the cache ahead of need, on intent: a card holding focus, say. Failures are the page's to report. */
export function preload<D extends Document>(document: D, ...[variables]: Args<D>): void {
  void request<Document>(document, variables ?? {}, { policy: CachePolicy.CacheOrNetwork }).catch(() => {});
}

export interface Query<Data> {
  data: () => Data | undefined;
  error: () => string;
  fetching: () => boolean;
  refetch: () => Promise<void>;
}

/**
 * Draw the cache and keep listening while the page is up. A failure keeps what's
 * on screen and reports alongside it. Null variables hold the query, showing nothing.
 */
export function createQuery<D extends Document>(document: D, variables: () => VariablesOf<D> | null = () => ({}) as VariablesOf<D>): Query<ResultOf<D>> {
  const policy = policyOf(document);
  const input = $derived(variables());
  const key = $derived(input ? `${epoch}:${JSON.stringify(input)}` : null);
  let shown = $state<string | null>(null);
  let data = $state.raw<ResultOf<D> | undefined>(undefined);
  let error = $state("");
  let fetching = $state(false);
  let refresh: (() => Promise<void>) | null = null;

  $effect(() => {
    const asked = key;
    shown = asked;
    data = undefined;
    error = "";
    fetching = !!asked;
    if (!asked) return;
    const owner = client();
    const abortController = new AbortController();
    const stillWatching = () => !abortController.signal.aborted && owner.inScope() && untrack(() => key) === asked;
    const store = owner.client.observe<ResultOf<D>, VariablesOf<D>>({ artifact: document });
    const params = variablesOf(document, untrack(() => input)!);
    const send = { variables: params, fetch: globalThis.fetch, cacheParams, abortController };
    const stop = store.subscribe((result) => {
      if (!stillWatching()) return;
      if (result.data) data = result.data;
      if (result.errors?.length) error = refused(result.errors).message;
      else if (result.source === DataSource.Network) error = "";
    });

    let pending: Promise<void> | null = null;
    const run = (reload: boolean) => pending ??= (async () => {
      fetching = true;
      try {
        if (!reload && policy === CachePolicy.CacheAndNetwork) {
          // CacheAndNetwork's send resolves at the cache hit, not when the network is done.
          await store.send({ ...send, policy: CachePolicy.CacheOnly });
          if (!stillWatching()) return;
        }
        const network = reload || policy === CachePolicy.CacheAndNetwork || (policy === CachePolicy.CacheOrNetwork && owner.stale(document, params));
        const result = await store.send({ ...send, policy: network ? CachePolicy.NetworkOnly : policy });
        if (stillWatching() && result.data && !result.errors?.length) owner.record(document, params, result.data);
      } catch (cause) {
        if (stillWatching()) error = cause instanceof Error ? cause.message : String(cause);
      } finally {
        if (stillWatching()) fetching = false;
      }
    })().finally(() => { pending = null; });

    refresh = () => run(true);
    const stopStale = owner.onChildrenStale(() => {
      if (!stillWatching() || !owner.stale(document, params)) return;
      if (pending) void pending.then(() => { if (stillWatching()) return run(true); });
      else void run(true);
    });
    void run(false);
    return () => {
      refresh = null;
      abortController.abort();
      stopStale();
      stop();
    };
  });

  return {
    // A reused page must not show an answer for the old variables or viewer while the effect catches up.
    data: () => key && key === shown ? data : undefined,
    error: () => key && key === shown ? error : "",
    fetching: () => !!key && (key !== shown || fetching),
    refetch: async () => { if (key && shown === key) await refresh?.(); },
  };
}
