// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos that come as a list rather than a scope `photoTimeline` takes (a
// person's, a place's, those under a dot on the map), laid out as a
// timeline: grouped into months, so they're drawn, picked and acted on as
// the timeline's are.

import { Timeline, type Month, type PhotoTile } from "./timeline.svelte.js";

/** Reads the photos from `offset` on, newest first; fewer than asked ends the list. */
export type PageReader = (offset: number, first: number) => Promise<PhotoTile[]>;

export class ListTimeline extends Timeline {
  readonly #read: PageReader;
  readonly #page: number;
  /** Whether there's more to read past what's shown. */
  more = $state(false);
  loadingMore = $state(false);

  constructor(read: PageReader, page = 300) {
    super(null);
    this.#read = read;
    this.#page = page;
  }

  /** Read the list again from the start, as much of it as was showing. */
  override async refresh(): Promise<void> {
    const want = Math.max(this.#page, this.assets.length);
    const assets = await this.#read(0, want);
    this.#show(assets);
    this.more = assets.length >= want;
  }

  /** Show `assets` read elsewhere (with the page, say) as the list so far. */
  seed(assets: readonly PhotoTile[], more: boolean): void {
    this.#show(assets);
    this.more = more;
  }

  /** Read the next page and add it on. */
  async loadMore(): Promise<void> {
    if (this.loadingMore || !this.more) return;
    this.loadingMore = true;
    try {
      const page = await this.#read(this.assets.length, this.#page);
      const known = new Set(this.assets.map((asset) => asset.workId));
      this.#show([...this.assets, ...page.filter((asset) => !known.has(asset.workId))]);
      this.more = page.length >= this.#page;
    } finally {
      this.loadingMore = false;
    }
  }

  /** Every month is read with the list. */
  override async load(): Promise<void> {}

  /** An edited photo's picture comes after the save; read the list again. */
  override reload(): void {
    void this.refresh().catch(() => {});
  }

  #show(assets: readonly PhotoTile[]): void {
    const months = new Map<string, Month>();
    for (const asset of assets) {
      const month = months.get(asset.takenMonth);
      if (month) {
        month.assets!.push(asset);
        month.count += 1;
      } else {
        months.set(asset.takenMonth, { month: asset.takenMonth, count: 1, assets: [asset], loading: false, error: "" });
      }
    }
    this.months = [...months.values()].sort((a, b) => b.month.localeCompare(a.month));
    this.loaded = true;
  }
}
