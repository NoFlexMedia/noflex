// SPDX-License-Identifier: AGPL-3.0-only
//
// A query the server keeps current. Its subscriptions, which share the
// query's root fields, push each change over the shared socket, so nothing
// polls while that's up. While it's down (a proxy without upgrade, a restart)
// the query is polled instead, which is also how a view tells the server has
// stopped answering.

import type { DocumentArtifact } from "houdini/runtime";
import { untrack } from "svelte";
import { request } from "$lib/graphql.js";
import { onLiveState } from "$lib/live.js";
import { poll } from "$lib/ui.svelte.js";

/** How long the socket may be down before polling takes over; a reconnect usually takes less. */
const GRACE_MS = 3000;

interface Query<Data> {
  artifact: DocumentArtifact;
  fetch(...args: never[]): Promise<{ data: Data | null }>;
}

interface Pushed {
  subscribe(run: (result: { data: Record<string, unknown> | null; errors?: unknown[] | null }) => void): () => void;
  // Each store types its own variables, and one without any takes none.
  listen(variables?: any): unknown;
  unlisten(): unknown;
}

export class LiveQuery<Data extends Record<string, unknown>> {
  data = $state.raw<Data | null>(null);
  /** Why the last poll failed, while polling. */
  error = $state("");
  #query: Query<Data>;
  #pushed: Pushed[];
  #pollMs: number;
  /** Bumped by every push, so a poll answered after one doesn't replace it. */
  #version = 0;
  #variables: Record<string, unknown> = {};
  /** Pushes held back until every subscription has answered once, so `data` never lacks one of the query's fields. */
  #held: Record<string, unknown> | null = null;

  /** `pushed` are subscription stores whose fields together are the query's; `pollMs` is the fallback's pace. */
  constructor(query: Query<Data>, pushed: Pushed[], pollMs: number) {
    this.#query = query;
    this.#pushed = pushed;
    this.#pollMs = pollMs;
  }

  /**
   * Follow the server until the returned disposer is called; call from an
   * `$effect`. Hidden tabs stop listening, and catch up when shown.
   * `variables` go to the query and to every subscription.
   */
  start(variables: Record<string, unknown> = {}): () => void {
    this.#variables = variables;
    // Untracked: stores and the socket's state call back synchronously, and
    // the caller's effect reading `data` there would restart on every push,
    // which listens again and is pushed again, without end.
    return untrack(() => this.#follow(variables));
  }

  #follow(variables: Record<string, unknown>): () => void {
    let polling: (() => void) | null = null;
    let grace: ReturnType<typeof setTimeout> | undefined;
    let listening = false;
    // A subscription the server refused won't come back by itself.
    let refused = false;
    const answered = new Set<Pushed>();
    this.#held = null;
    const fallBack = () => {
      polling ??= poll(() => void this.refresh(), this.#pollMs);
      if (!document.hidden) void this.refresh();
    };
    const offs = this.#pushed.map((store) => store.subscribe((result) => {
      if (result.errors?.length) { refused = true; fallBack(); return; }
      if (!result.data) return;
      this.#version += 1;
      answered.add(store);
      const merged = { ...(this.data ?? this.#held), ...result.data };
      if (this.data || answered.size === this.#pushed.length) {
        this.data = merged as Data;
        this.#held = null;
      } else this.#held = merged;
      this.error = "";
    }));
    const listen = () => {
      const visible = !document.hidden;
      if (visible === listening) return;
      listening = visible;
      for (const store of this.#pushed) void (visible ? store.listen(variables) : store.unlisten());
    };
    listen();
    document.addEventListener("visibilitychange", listen);
    const offState = onLiveState((connected) => {
      clearTimeout(grace);
      if (connected && !refused) {
        polling?.();
        polling = null;
        return;
      }
      if (!connected) grace = setTimeout(fallBack, this.data ? GRACE_MS : 0);
    });
    return () => {
      clearTimeout(grace);
      offState();
      document.removeEventListener("visibilitychange", listen);
      for (const off of offs) off();
      if (listening) for (const store of this.#pushed) void store.unlisten();
      polling?.();
    };
  }

  /** Read the query now, as after a mutation that changes what it shows. */
  async refresh(): Promise<void> {
    const version = this.#version;
    const variables = this.#variables;
    try {
      const data = await request<Data>(this.#query, variables);
      if (variables !== this.#variables) return;
      // A push overtook it and is newer, but it still fills fields no push has brought yet.
      const overtaken = version !== this.#version;
      if (overtaken && this.data) return;
      this.data = (overtaken ? { ...data, ...this.#held } : { ...this.data, ...data }) as Data;
      this.#held = null;
      this.error = "";
    } catch (cause) {
      this.error = cause instanceof Error ? cause.message : String(cause);
    }
  }
}
