// SPDX-License-Identifier: AGPL-3.0-only
//
// A timeline of photos: every month with its count up front, each month's
// photos read when it nears the screen. The viewer's own by default, or any
// scope `photoTimeline` takes (a view of their library, an album, a partner).

import { PhotoLibraryEventsStore, PhotoMonthStore, PhotoTimelineStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { followSubscription, isLiveConnected } from "$lib/live.js";

export interface PhotoTile {
  workId: string;
  ownerId: string;
  media: "STILL" | "VIDEO";
  takenAt: string;
  takenOffsetMinutes: number | null;
  takenMonth: string;
  aspectRatio: number | null;
  thumbhash: string | null;
  thumbUrl: string | null;
  hasMotion: boolean;
  favorite: boolean;
  archived: boolean;
  trashedAt: string | null;
  isAnimated: boolean;
  isPanorama: boolean;
  edit: { state: "PENDING" | "READY" | "FAILED" } | null;
}

/** What `photoTimeline` and `photoMonth` take as `scope`; null is the timeline. */
export type PhotoScope = { view: "TIMELINE" | "FAVORITES" | "ARCHIVE" | "TRASH" } | { album: string } | { partner: string } | null;

export interface Month { month: string; count: number; assets: PhotoTile[] | null; loading: boolean; error: string }

/** How long until pictures still being made are asked after again. */
const PENDING_RETRY_MS = 2500;
const PENDING_RETRIES = 12;

export class Timeline {
  readonly scope: PhotoScope;
  months = $state<Month[]>([]);
  loaded = $state(false);
  #byMonth = new Map<string, Month>();
  #retries = new Map<string, number>();
  #timers = new Set<ReturnType<typeof setTimeout>>();

  constructor(scope: PhotoScope = null) {
    this.scope = scope;
  }

  /** Every loaded photo, newest first, for stepping through in the viewer. */
  get assets(): PhotoTile[] {
    return this.months.flatMap((month) => month.assets ?? []);
  }

  /** Lay the months out; ones already read keep their photos unless their count moved. */
  setMonths(rows: readonly { month: string; count: number }[]): void {
    const stale: string[] = [];
    this.months = rows.map(({ month, count }) => {
      const known = this.#byMonth.get(month);
      if (known && known.count === count) return known;
      if (known?.assets) stale.push(month);
      return { month, count, assets: known?.assets ?? null, loading: false, error: "" };
    });
    // The state's own proxies, so a month kept across refreshes stays live.
    this.#byMonth = new Map(this.months.map((month) => [month.month, month]));
    this.loaded = true;
    for (const month of stale) void this.load(month, true);
  }

  async refresh(): Promise<void> {
    const data = await request(new PhotoTimelineStore(), { scope: this.scope });
    this.setMonths(data.photoTimeline);
  }

  /** Read a month's photos, once unless `again`. */
  async load(key: string, again = false): Promise<void> {
    const month = this.#find(key);
    if (!month || month.loading || (month.assets && !again)) return;
    month.loading = true;
    try {
      const data = await request(new PhotoMonthStore(), { month: key, scope: this.scope });
      const fresh = this.#find(key);
      if (!fresh) return;
      fresh.assets = data.photoMonth;
      fresh.error = "";
      this.#followPending(key, data.photoMonth);
    } catch (cause) {
      const fresh = this.#find(key);
      if (fresh) fresh.error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      const fresh = this.#find(key);
      if (fresh) fresh.loading = false;
    }
  }

  /**
   * Follow pushed background derivations and edit renders for loaded months;
   * polling in `#followPending` only runs while the WebSocket is disconnected.
   */
  followLive(): () => void {
    const events = new PhotoLibraryEventsStore();
    return followSubscription(
      events,
      (data) => {
        const update = data?.photoLibraryEvents;
        if (!update) return;
        const loadedMonth = update.month
          ? this.#find(update.month)
          : this.months.find((m) => m.assets?.some((a) => a.workId === update.workId));
        if (loadedMonth?.assets) this.reload(loadedMonth.month);
      },
      () => {
        for (const month of this.months) {
          if (month.assets?.some((asset) => asset.media === "STILL" && (!asset.thumbUrl || asset.edit?.state === "PENDING"))) {
            void this.load(month.month, true);
          }
        }
      },
      PENDING_RETRY_MS,
    );
  }

  /**
   * Pictures are made just after an upload lands; when the live socket is down,
   * ask again shortly for months with pending tiles.
   */
  #followPending(key: string, assets: readonly PhotoTile[]): void {
    const pending = assets.some((asset) => asset.media === "STILL" && (!asset.thumbUrl || asset.edit?.state === "PENDING"));
    if (!pending) {
      this.#retries.delete(key);
      return;
    }
    if (isLiveConnected()) return;
    const tries = this.#retries.get(key) ?? 0;
    if (tries >= PENDING_RETRIES) return;
    this.#retries.set(key, tries + 1);
    const timer = setTimeout(() => {
      this.#timers.delete(timer);
      void this.load(key, true);
    }, PENDING_RETRY_MS);
    this.#timers.add(timer);
  }

  /**
   * Show what a change left of `changed`: each one that `keep` says still
   * belongs here takes its new state, the rest leave, and the months follow.
   */
  apply(changed: readonly PhotoTile[], keep: (tile: PhotoTile) => boolean): void {
    const byId = new Map(changed.map((tile) => [tile.workId, tile]));
    for (const month of this.months) {
      if (!month.assets?.some((asset) => byId.has(asset.workId))) continue;
      const before = month.assets.length;
      month.assets = month.assets.flatMap((asset) => {
        const next = byId.get(asset.workId);
        if (!next) return [asset];
        return keep(next) && next.takenMonth === month.month ? [next] : [];
      });
      month.count -= before - month.assets.length;
    }
    this.months = this.months.filter((month) => month.count > 0);
    this.#byMonth = new Map(this.months.map((month) => [month.month, month]));
  }

  /** Take photos out by id, as when they've been deleted or left a scope. */
  drop(ids: Iterable<string>): void {
    const gone = new Set(ids);
    for (const month of this.months) {
      if (!month.assets) continue;
      const before = month.assets.length;
      month.assets = month.assets.filter((asset) => !gone.has(asset.workId));
      month.count -= before - month.assets.length;
    }
    this.months = this.months.filter((month) => month.count > 0);
    this.#byMonth = new Map(this.months.map((month) => [month.month, month]));
  }

  /** Read a month's photos again, following any edit being made in it. */
  reload(key: string): void {
    this.#retries.delete(key);
    void this.load(key, true);
  }

  #find(key: string): Month | undefined {
    return this.months.find((month) => month.month === key);
  }

  dispose(): void {
    for (const timer of this.#timers) clearTimeout(timer);
    this.#timers.clear();
  }
}
