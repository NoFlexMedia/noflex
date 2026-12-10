// SPDX-License-Identifier: AGPL-3.0-only
//
// The queue the player works through. The server owns a listener's queues
// (any of their devices can pick one up or steer it, radios and the guest DJ
// fill it as positions are reported), so the player follows the server's copy
// and changes it only through mutations. A local queue does the same in
// memory, for a list of tracks the server isn't asked about.

import {
  PlayQueueAddStore,
  PlayQueueClearUpcomingStore,
  PlayQueueMoveStore,
  PlayQueuePositionStore,
  PlayQueueRemoveStore,
  PlayQueueSetAutoplayStore,
  PlayQueueSetDjStore,
  PlayQueueSetRepeatStore,
  PlayQueueSetShuffleStore,
  PlayQueueUpdatesStore,
} from "$houdini";
import { request } from "$lib/graphql.js";
import type { GuestDj, MusicSource, QueueInfo, QueueItem, RepeatMode } from "$lib/music/player.svelte.js";

export { following, preceding } from "$music/order";

export interface QueueSnapshot {
  info: QueueInfo;
  /** In play order. */
  items: QueueItem[];
  currentItemId: number | null;
  positionMs: number;
}

export interface QueueBackend {
  readonly id: string | null;
  add(source: MusicSource, placement: "NEXT" | "LAST"): Promise<QueueSnapshot>;
  remove(itemIds: number[]): Promise<QueueSnapshot>;
  move(itemId: number, afterItemId: number | null): Promise<QueueSnapshot>;
  clearUpcoming(): Promise<QueueSnapshot>;
  setShuffle(on: boolean): Promise<QueueSnapshot>;
  setRepeat(mode: RepeatMode): Promise<QueueSnapshot>;
  setAutoplay(on: boolean): Promise<QueueSnapshot>;
  setDj(dj: GuestDj | null): Promise<QueueSnapshot>;
  /** Where the player is; best effort. */
  position(itemId: number, positionMs: number): void;
  /** Hear every change, from any device. Returns the disposer. */
  follow(onChange: (snapshot: QueueSnapshot) => void): () => void;
}

/** `PlayQueueFields` as the player keeps it. */
export function snapshotOf(queue: any): QueueSnapshot {
  const items: QueueItem[] = [...(queue.items ?? [])]
    .sort((a: any, b: any) => a.index - b.index)
    .map((item: any) => ({ itemId: item.itemId, index: item.index, origin: item.origin, hidden: !!item.hidden, track: item.track }));
  return {
    info: {
      id: queue.id,
      title: queue.title,
      source: queue.source,
      shuffle: queue.shuffle,
      repeat: queue.repeat,
      autoplay: queue.autoplay,
      radio: queue.radio,
      dj: queue.dj ?? null,
      version: queue.version,
      length: queue.length,
    },
    items,
    currentItemId: queue.currentItemId ?? null,
    positionMs: queue.positionMs ?? 0,
  };
}

export class ServerQueue implements QueueBackend {
  readonly id: string;
  #version: number;

  constructor(snapshot: QueueSnapshot) {
    this.id = snapshot.info.id!;
    this.#version = snapshot.info.version;
  }

  async #change(store: { artifact: any }, variables: Record<string, unknown>, field: string): Promise<QueueSnapshot> {
    const data = await request(store, { id: this.id, ...variables });
    const snapshot = snapshotOf(data[field]);
    this.#version = snapshot.info.version;
    return snapshot;
  }

  add(source: MusicSource, placement: "NEXT" | "LAST") { return this.#change(new PlayQueueAddStore(), { source, placement }, "playQueueAdd"); }
  remove(itemIds: number[]) { return this.#change(new PlayQueueRemoveStore(), { items: itemIds }, "playQueueRemove"); }
  move(itemId: number, afterItemId: number | null) { return this.#change(new PlayQueueMoveStore(), { item: itemId, after: afterItemId }, "playQueueMove"); }
  clearUpcoming() { return this.#change(new PlayQueueClearUpcomingStore(), {}, "playQueueClearUpcoming"); }
  setShuffle(on: boolean) { return this.#change(new PlayQueueSetShuffleStore(), { shuffle: on }, "playQueueSetShuffle"); }
  setRepeat(mode: RepeatMode) { return this.#change(new PlayQueueSetRepeatStore(), { repeat: mode }, "playQueueSetRepeat"); }
  setAutoplay(on: boolean) { return this.#change(new PlayQueueSetAutoplayStore(), { autoplay: on }, "playQueueSetAutoplay"); }
  setDj(dj: GuestDj | null) { return this.#change(new PlayQueueSetDjStore(), { dj }, "playQueueSetDj"); }

  position(itemId: number, positionMs: number): void {
    request(new PlayQueuePositionStore(), { id: this.id, item: itemId, position: Math.max(0, Math.round(positionMs)) }).catch(() => {});
  }

  follow(onChange: (snapshot: QueueSnapshot) => void): () => void {
    const store = new PlayQueueUpdatesStore();
    const unsubscribe = store.subscribe((result) => {
      const queue = result.data?.playQueue;
      if (!queue) return;
      const snapshot = snapshotOf(queue);
      // A push older than a change this tab already has is stale.
      if (snapshot.info.version < this.#version) return;
      this.#version = snapshot.info.version;
      onChange(snapshot);
    });
    void store.listen({ id: this.id });
    return () => {
      unsubscribe();
      void store.unlisten();
    };
  }
}

/**
 * A queue held in memory: tracks given up front, shuffled and repeated here.
 * Only lists of tracks can be added, as nothing asks the server what an album
 * or a radio holds.
 */
export class LocalQueue implements QueueBackend {
  readonly id = null;
  #snapshot: QueueSnapshot;
  #next = 1;
  #listeners = new Set<(snapshot: QueueSnapshot) => void>();
  #original: QueueItem[] = [];

  constructor(title: string, tracks: any[], start = 0) {
    const items = tracks.map((track, index): QueueItem => ({ itemId: this.#next++, index, origin: "SOURCE", hidden: !!track?.userData?.hidden, track }));
    this.#original = items;
    this.#snapshot = {
      info: { id: null, title, source: null, shuffle: false, repeat: "OFF", autoplay: false, radio: false, dj: null, version: 0, length: items.length },
      items,
      currentItemId: items[start]?.itemId ?? null,
      positionMs: 0,
    };
  }

  get snapshot(): QueueSnapshot { return this.#snapshot; }

  #set(items: QueueItem[], info: Partial<QueueInfo> = {}): QueueSnapshot {
    const ordered = items.map((item, index) => ({ ...item, index }));
    this.#snapshot = { ...this.#snapshot, items: ordered, info: { ...this.#snapshot.info, ...info, version: this.#snapshot.info.version + 1, length: ordered.length } };
    for (const listener of this.#listeners) listener(this.#snapshot);
    return this.#snapshot;
  }

  #at(): number {
    return this.#snapshot.items.findIndex((item) => item.itemId === this.#snapshot.currentItemId);
  }

  /** Put tracks in, after the current one and what was added before them, or at the end. */
  addTracks(tracks: any[], placement: "NEXT" | "LAST"): QueueSnapshot {
    const items = [...this.#snapshot.items];
    const added = tracks.map((track): QueueItem => ({ itemId: this.#next++, index: 0, origin: "ADDED", hidden: !!track?.userData?.hidden, track }));
    let at = items.length;
    if (placement === "NEXT") {
      at = this.#at() + 1;
      while (items[at]?.origin === "ADDED") at++;
    }
    items.splice(at, 0, ...added);
    this.#original.push(...added);
    return this.#set(items);
  }

  async add(source: MusicSource, placement: "NEXT" | "LAST"): Promise<QueueSnapshot> {
    if (!("works" in source)) throw new Error("Only tracks can be added here.");
    const byId = new Map(this.#original.map((item) => [item.track?.id, item.track]));
    return this.addTracks(source.works.map((id) => byId.get(id) ?? { id }), placement);
  }

  /** Mark a track hidden or not where it's queued, without telling anyone: the engine has already. */
  markHidden(trackId: string, hidden: boolean): void {
    const mark = (item: QueueItem): QueueItem => (item.track?.id === trackId ? { ...item, hidden, track: { ...item.track, userData: { ...item.track.userData, hidden } } } : item);
    this.#original = this.#original.map(mark);
    this.#snapshot = { ...this.#snapshot, items: this.#snapshot.items.map(mark) };
  }

  async remove(itemIds: number[]) { return this.#set(this.#snapshot.items.filter((item) => !itemIds.includes(item.itemId) || item.itemId === this.#snapshot.currentItemId)); }

  async move(itemId: number, afterItemId: number | null) {
    const items = [...this.#snapshot.items];
    const from = items.findIndex((item) => item.itemId === itemId);
    if (from < 0) return this.#snapshot;
    const [moved] = items.splice(from, 1);
    const to = afterItemId == null ? 0 : items.findIndex((item) => item.itemId === afterItemId) + 1;
    items.splice(to, 0, moved!);
    return this.#set(items);
  }

  async clearUpcoming() { return this.#set(this.#snapshot.items.slice(0, this.#at() + 1)); }

  async setShuffle(on: boolean) {
    const at = this.#at();
    const played = this.#snapshot.items.slice(0, at + 1);
    const rest = on
      ? shuffled(this.#snapshot.items.slice(at + 1))
      : this.#original.filter((item) => !played.some((done) => done.itemId === item.itemId));
    return this.#set([...played, ...rest], { shuffle: on });
  }

  async setRepeat(mode: RepeatMode) { return this.#set(this.#snapshot.items, { repeat: mode }); }
  async setAutoplay(_on: boolean) { return this.#snapshot; }
  async setDj(_dj: GuestDj | null) { return this.#snapshot; }

  position(itemId: number, positionMs: number): void {
    this.#snapshot = { ...this.#snapshot, currentItemId: itemId, positionMs };
  }

  follow(onChange: (snapshot: QueueSnapshot) => void): () => void {
    this.#listeners.add(onChange);
    return () => this.#listeners.delete(onChange);
  }
}

function shuffled<T>(items: T[]): T[] {
  const out = [...items];
  for (let index = out.length - 1; index > 0; index--) {
    const other = Math.floor(Math.random() * (index + 1));
    [out[index], out[other]] = [out[other]!, out[index]!];
  }
  return out;
}
