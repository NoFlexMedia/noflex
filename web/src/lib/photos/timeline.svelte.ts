// SPDX-License-Identifier: AGPL-3.0-only
//
// The viewer's photo timeline: every month with its count up front, each
// month's photos read when it nears the screen.

import { PhotoMonthStore, PhotoTimelineStore } from "$houdini";
import { request } from "$lib/graphql.js";

export interface PhotoTile {
  workId: string;
  media: "STILL" | "VIDEO";
  takenAt: string;
  takenMonth: string;
  aspectRatio: number | null;
  thumbhash: string | null;
  thumbUrl: string | null;
  hasMotion: boolean;
  favorite: boolean;
}

export interface Month { month: string; count: number; assets: PhotoTile[] | null; loading: boolean; error: string }

/** How long until pictures still being made are asked after again. */
const PENDING_RETRY_MS = 2500;
const PENDING_RETRIES = 12;

export class Timeline {
  months = $state<Month[]>([]);
  loaded = $state(false);
  #byMonth = new Map<string, Month>();
  #retries = new Map<string, number>();
  #timers = new Set<ReturnType<typeof setTimeout>>();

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
    const data = await request(new PhotoTimelineStore());
    this.setMonths(data.photoTimeline);
  }

  /** Read a month's photos, once unless `again`. */
  async load(key: string, again = false): Promise<void> {
    const month = this.#find(key);
    if (!month || month.loading || (month.assets && !again)) return;
    month.loading = true;
    try {
      const data = await request(new PhotoMonthStore(), { month: key });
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
   * Pictures are made just after an upload lands, and nothing announces
   * them yet, so a month showing photos without them asks again shortly.
   */
  #followPending(key: string, assets: readonly PhotoTile[]): void {
    const pending = assets.some((asset) => asset.media === "STILL" && !asset.thumbUrl);
    if (!pending) {
      this.#retries.delete(key);
      return;
    }
    const tries = this.#retries.get(key) ?? 0;
    if (tries >= PENDING_RETRIES) return;
    this.#retries.set(key, tries + 1);
    const timer = setTimeout(() => {
      this.#timers.delete(timer);
      void this.load(key, true);
    }, PENDING_RETRY_MS);
    this.#timers.add(timer);
  }

  #find(key: string): Month | undefined {
    return this.months.find((month) => month.month === key);
  }

  dispose(): void {
    for (const timer of this.#timers) clearTimeout(timer);
    this.#timers.clear();
  }
}
