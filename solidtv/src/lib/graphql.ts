// SPDX-License-Identifier: AGPL-3.0-only
//
// The GraphQL client: urql with graphcache's normalized cache, one client per viewer.
// `request` sends one operation, `createQuery` is what a page draws, painting from the
// cache and then the network. Auth rides on each request with one refresh-and-retry,
// and transport failures are told apart from refusals.

import { Client, createRequest, fetchExchange, type CombinedError, type OperationContext, type OperationResult, type OperationResultSource, type RequestPolicy, type TypedDocumentNode } from "@urql/core";
import { createEffect, createSignal, onCleanup, type Accessor } from "solid-js";
import { ApiError } from "$refresh";
import { normalizedCache } from "$lib/graphql/cache.js";
import { LOOKUPS, POLICIES } from "$lib/graphql/policies.js";
import type { ResultOf, VariablesOf } from "$lib/graphql/tada.js";
import { authHeaders, currentAccessToken, graphqlUrl, hasSession, refreshAccessToken } from "$lib/tokens.js";

const AUTH_ERROR = /authentication required|invalid token|token expired|unauthenticated/i;
const UNREACHABLE = "NoFlex could not reach the server. Check your connection and try again.";

/** An operation from `graphql/documents.ts`, which carries its result's and variables' types. */
export type Document = TypedDocumentNode<any, any>;
/** Variables, which an operation that takes none needn't be given. */
type Args<D extends Document, Rest extends unknown[] = []> = {} extends VariablesOf<D> ? [variables?: VariablesOf<D>, ...Rest] : [variables: VariablesOf<D>, ...Rest];

interface GqlError { message: string; extensions?: Record<string, unknown> }

/**
 * urql's `fetch`: to wherever the server is now, as the active viewer. A refusal of
 * their token refreshes it once and tries again; anything else that fails throws
 * the message a viewer is shown.
 */
const sender = (refreshAllowed: boolean) => async function send(_url: RequestInfo | URL, init: RequestInit = {}): Promise<Response> {
  const sentAccess = currentAccessToken();
  const retry = async () => {
    await refreshAccessToken(sentAccess);
    return sender(false)(_url, init);
  };
  let response: Response;
  try {
    response = await fetch(graphqlUrl(), { ...init, headers: { ...(init.headers as Record<string, string>), ...authHeaders() } });
  } catch {
    throw new Error(UNREACHABLE);
  }
  if (!response.ok) {
    if (refreshAllowed && hasSession() && (response.status === 401 || response.status === 403)) return retry();
    if ([502, 503, 504].indexOf(response.status) >= 0) throw new Error("NoFlex could not reach the server. Check that it is running, then try again.");
    const message = `The server returned ${response.status}.`;
    throw response.status < 500 ? new ApiError(message) : new Error(message);
  }
  let body: string;
  try { body = await response.text(); } catch { throw new Error(UNREACHABLE); }
  if (refreshAllowed && hasSession() && body.indexOf('"errors"') >= 0 && refusedToken(body)) return retry();
  // Read once to look for a refused token, so urql gets the body afresh.
  return new Response(body, { status: response.status, statusText: response.statusText, headers: { "Content-Type": response.headers.get("Content-Type") ?? "application/json" } });
};

function refusedToken(body: string): boolean {
  try {
    const errors: GqlError[] | undefined = JSON.parse(body).errors;
    return !!errors?.some((error) => AUTH_ERROR.test(error.message));
  } catch {
    return false;
  }
}

const refreshing = sender(true);
const once = sender(false);

function makeClient(): Client {
  return new Client({
    // `send` asks tokens.ts at the time: the server can change under a client.
    url: graphqlUrl(),
    fetch: refreshing,
    // The server's plain JSON, POSTed, as every other client asks.
    fetchOptions: { headers: { accept: "application/json" } },
    preferGetMethod: false,
    exchanges: [normalizedCache(), fetchExchange],
  });
}

// ---- one client per viewer ----------------------------------------------------

// A new viewer gets a new client and an empty cache, so an answer still on its way
// for the last one lands in a cache nobody reads.
let current: Client | null = null;
const [epoch, setEpoch] = createSignal(0);

// Made on first use: nothing may run at import, and the server isn't known until then.
const client = (): Client => (current ??= makeClient());

export function resetCache(): void {
  current = null;
  setEpoch((value) => value + 1);
}
/** Changes with the viewer: something put together from answers asked for before then belongs to the last one. */
export const cacheEpoch = (): number => epoch();

// ---- errors -------------------------------------------------------------------

/** What a failed operation throws: `ApiError` when refused, `Error` when unreachable. */
function thrown(error: CombinedError): Error {
  const network = error.networkError;
  if (network) return network instanceof SyntaxError ? new Error("The server returned an unreadable response.") : network;
  const errors = error.graphQLErrors;
  return new ApiError(
    errors.map((item) => item.message).join("; "),
    errors.flatMap((item) => (typeof item.extensions?.code === "string" ? [item.extensions.code] : [])),
    (errors[0]?.extensions ?? {}) as Record<string, unknown>,
  );
}

function operation(document: Document): { mutation: boolean; name: string } {
  const definition = createRequest(document, {}).query.definitions.find((item) => item.kind === "OperationDefinition");
  return { mutation: definition?.kind === "OperationDefinition" && definition.operation === "mutation", name: (definition?.kind === "OperationDefinition" && definition.name?.value) || "" };
}

/** A query's policy, from the one table of them (`graphql/policies.ts`). */
const policyOf = (document: Document): RequestPolicy => (POLICIES as Record<string, RequestPolicy>)[operation(document).name] ?? "network-only";

/**
 * The first answer with something to say: the cache's, when the policy allows one, or
 * the server's. A refresh behind a cached answer runs on, into the cache.
 */
function answer(source: OperationResultSource<OperationResult>): Promise<OperationResult> {
  return new Promise((resolve) => {
    let answered = false;
    let done = false;
    let stop: (() => void) | null = null;
    ({ unsubscribe: stop } = source.subscribe((result) => {
      if (!answered && (result.data || result.error || !result.stale)) { answered = true; resolve(result); }
      if (!result.stale && !result.hasNext) { done = true; stop?.(); }
    }));
    if (done) stop();
  });
}

// ---- operations ---------------------------------------------------------------

interface RequestOptions {
  /** Signing in, or asking about sessions this TV holds: a refused token isn't the active one's to refresh. */
  noRefresh?: boolean;
  /** Only `lookup`, and a page refreshing what it shows: everything else follows the table. */
  policy?: RequestPolicy;
}

/** Send one operation and return its data. Errors throw: `ApiError` when refused, `Error` when unreachable. */
export async function request<D extends Document>(document: D, ...[variables, options]: Args<D, [options?: RequestOptions]>): Promise<ResultOf<D>> {
  const context: Partial<OperationContext> = options?.noRefresh ? { fetch: once } : {};
  const result = operation(document).mutation
    ? await client().mutation(document, variables ?? {}, context).toPromise()
    : await answer(client().query(document, variables ?? {}, { ...context, requestPolicy: options?.policy ?? policyOf(document) }));
  if (result.error) throw thrown(result.error);
  if (!result.data) throw new Error("The server returned an empty response.");
  return result.data;
}

/** Read what playing a title or a card's menu needs of it: from the cache when it's there (`LOOKUPS`). */
export function lookup<D extends Document>(document: D, ...[variables]: Args<D>): Promise<ResultOf<D>> {
  const name = operation(document).name;
  if (LOOKUPS.indexOf(name as (typeof LOOKUPS)[number]) < 0) throw new Error(`${name} isn't read as a lookup; add it to LOOKUPS`);
  return request<Document>(document, variables ?? {}, { policy: "cache-first" });
}

/** Fetch into the cache ahead of need, on intent: a card holding focus, say. Failures are the page's to report. */
export function preload<D extends Document>(document: D, ...[variables]: Args<D>): void {
  void client().query(document, variables ?? {}, { requestPolicy: "cache-first" }).toPromise();
}

export interface Query<Data> {
  data: Accessor<Data | undefined>;
  error: Accessor<string>;
  fetching: Accessor<boolean>;
  refetch: () => Promise<void>;
}

/**
 * What a page draws, as its document's policy has it: with `cache-and-network`, from the
 * cache at once, then from the network; and again whenever the cache learns something
 * about what it shows. A failure keeps what's on
 * screen and reports alongside it. `variables` returning null holds the query until
 * they're known, with nothing to show.
 */
export function createQuery<D extends Document>(document: D, variables: () => VariablesOf<D> | null = () => ({}) as VariablesOf<D>): Query<ResultOf<D>> {
  const [data, setData] = createSignal<ResultOf<D> | undefined>(undefined);
  const [error, setError] = createSignal("");
  const [fetching, setFetching] = createSignal(true);
  const policy = policyOf(document);
  let stop = () => {};
  onCleanup(() => stop());

  createEffect((previous: string | null | undefined) => {
    const viewer = epoch();
    const input = variables();
    // Nothing to ask any more is nothing to show: a page reused for another title (the
    // router keeps `/works/:id` mounted) would otherwise show the last one's answer.
    if (!input) {
      if (previous) { stop(); stop = () => {}; setData(() => undefined); setFetching(false); }
      return null;
    }
    const key = `${viewer}:${JSON.stringify(input)}`;
    if (key === previous) return key;
    stop();
    // Cleared first: what the cache has arrives synchronously as the subscription starts.
    setData(() => undefined);
    setFetching(true);
    ({ unsubscribe: stop } = client().query(document, input, { requestPolicy: policy }).subscribe((result) => {
      if (result.data) setData(() => result.data);
      if (result.error) setError(thrown(result.error).message);
      else if (!result.stale) setError("");
      setFetching(!!result.stale);
    }));
    return key;
  });

  return {
    data,
    error,
    fetching,
    // The running subscription hears the answer too, as both share the operation.
    refetch: async () => {
      const input = variables();
      if (!input) return;
      setFetching(true);
      const result = await client().query(document, input, { requestPolicy: "network-only" }).toPromise();
      if (result.error) setError(thrown(result.error).message);
      setFetching(false);
    },
  };
}
