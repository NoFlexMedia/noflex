// SPDX-License-Identifier: AGPL-3.0-only
//
// The server's play queue, as the player follows it. The server owns a
// listener's queues (any of their devices can pick one up or steer it, and
// radios and the guest DJ fill them as positions are reported), so the player
// changes its copy only through mutations and the subscription's pushes.

import type { Document } from "$lib/graphql/document.js";
import {
  PLAY_QUEUE_ADD, PLAY_QUEUE_CLEAR_UPCOMING, PLAY_QUEUE_MOVE, PLAY_QUEUE_POSITION, PLAY_QUEUE_REMOVE,
  PLAY_QUEUE_SET_AUTOPLAY, PLAY_QUEUE_SET_DJ, PLAY_QUEUE_SET_REPEAT, PLAY_QUEUE_SET_SHUFFLE, PLAY_QUEUE_UPDATES,
} from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import { subscribe } from "$lib/live.js";
import type { GuestDj, MusicSource, QueueItem, QueueSnapshot, RepeatMode } from "./types.js";

/** `PlayQueueFields` as the player keeps it. */
export function snapshotOf(queue: any): QueueSnapshot {
  const items: QueueItem[] = [...(queue.items ?? [])]
    .sort((a: any, b: any) => a.index - b.index)
    .map((item: any) => ({ itemId: item.itemId, index: item.index, origin: item.origin, hidden: !!item.hidden, track: item.track ?? null }));
  return {
    info: {
      id: queue.id,
      title: queue.title,
      shuffle: !!queue.shuffle,
      repeat: queue.repeat ?? "OFF",
      autoplay: !!queue.autoplay,
      radio: !!queue.radio,
      dj: queue.dj ?? null,
      version: queue.version ?? 0,
      length: queue.length ?? items.length,
    },
    items,
    currentItemId: queue.currentItemId ?? null,
    positionMs: queue.positionMs ?? 0,
  };
}

export class ServerQueue {
  readonly id: string;
  #version: number;

  constructor(snapshot: QueueSnapshot) {
    this.id = snapshot.info.id;
    this.#version = snapshot.info.version;
  }

  async #change(document: Document, variables: Record<string, unknown>, field: string): Promise<QueueSnapshot> {
    const data: any = await request(document as never, { id: this.id, ...variables } as never);
    const snapshot = snapshotOf(data[field]);
    this.#version = snapshot.info.version;
    return snapshot;
  }

  add(source: MusicSource, placement: "NEXT" | "LAST") { return this.#change(PLAY_QUEUE_ADD, { source, placement }, "playQueueAdd"); }
  remove(itemIds: number[]) { return this.#change(PLAY_QUEUE_REMOVE, { items: itemIds }, "playQueueRemove"); }
  move(itemId: number, afterItemId: number | null) { return this.#change(PLAY_QUEUE_MOVE, { item: itemId, after: afterItemId }, "playQueueMove"); }
  clearUpcoming() { return this.#change(PLAY_QUEUE_CLEAR_UPCOMING, {}, "playQueueClearUpcoming"); }
  setShuffle(on: boolean) { return this.#change(PLAY_QUEUE_SET_SHUFFLE, { shuffle: on }, "playQueueSetShuffle"); }
  setRepeat(mode: RepeatMode) { return this.#change(PLAY_QUEUE_SET_REPEAT, { repeat: mode }, "playQueueSetRepeat"); }
  setAutoplay(on: boolean) { return this.#change(PLAY_QUEUE_SET_AUTOPLAY, { autoplay: on }, "playQueueSetAutoplay"); }
  setDj(dj: GuestDj | null) { return this.#change(PLAY_QUEUE_SET_DJ, { dj }, "playQueueSetDj"); }

  /** Where the player is; best effort. This is what refills radios and autoplay and lets the guest DJ pick. */
  position(itemId: number, positionMs: number): void {
    request(PLAY_QUEUE_POSITION, { id: this.id, item: itemId, position: Math.max(0, Math.round(positionMs)) }).catch(() => {});
  }

  /** Hear every change, from any device. Returns the disposer. */
  follow(onChange: (snapshot: QueueSnapshot) => void): () => void {
    return subscribe(PLAY_QUEUE_UPDATES, { id: this.id }, (data) => {
      if (!data.playQueue) return;
      const snapshot = snapshotOf(data.playQueue);
      // A push older than a change this TV already has is stale.
      if (snapshot.info.version < this.#version) return;
      this.#version = snapshot.info.version;
      onChange(snapshot);
    });
  }
}
