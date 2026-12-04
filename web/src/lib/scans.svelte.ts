// SPDX-License-Identifier: AGPL-3.0-only
//
// Libraries' scans as a view follows them. While one runs, the server pushes
// every library's scan as it changes (`scannerStatus`), so a scan's end shows
// at once and following many libraries costs one subscription, not a poll each.

import { untrack } from "svelte";
import { CancelLibraryScanStore, cache, LibraryScansStore, LibraryScansUpdatesStore, ScanProgressStore, StartScanStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { LiveQuery } from "$lib/liveQuery.svelte.js";
import { attempt } from "$lib/ui.svelte.js";

export interface ScanStatus {
  state: "IDLE" | "RUNNING" | "COMPLETED" | "CANCELLED" | "FAILED";
  startedAt: string | null;
  finishedAt: string | null;
  error: string | null;
  summary: { added: number; updated: number; removed: number; errored: number } | null;
}

const progress = new ScanProgressStore();
const start = new StartScanStore();
const stop = new CancelLibraryScanStore();

/**
 * Libraries' scans as one view follows them. `onfinish` hears each scan that
 * ends while followed, after the work lists have been marked stale.
 */
export class ScanWatch {
  byLibrary = $state<Record<string, ScanStatus>>({});
  running = $derived(Object.keys(this.byLibrary).filter((id) => this.byLibrary[id]?.state === "RUNNING"));
  /** Works the running scans have added so far, while followed. */
  found = $state(0);

  private onfinish: (libraryId: string, scan: ScanStatus) => void;

  constructor(onfinish: (libraryId: string, scan: ScanStatus) => void) {
    this.onfinish = onfinish;
  }

  async read(libraryId: string): Promise<void> {
    try {
      this.record(libraryId, (await request(progress, { id: libraryId })).libraryScanStatus);
    } catch { /* the next read catches up */ }
  }

  /** Starts a scan; a failure to start is toasted. */
  async start(libraryId: string): Promise<void> {
    const result = await attempt(() => start.mutate({ id: libraryId }));
    // A small library can be done by the time the mutation answers.
    if (result?.data) this.record(libraryId, result.data.triggerLibraryScan as ScanStatus, true);
  }

  /** Cancels a running scan; a failure is toasted. It answers once the file in hand is done. */
  async cancel(libraryId: string): Promise<void> {
    const result = await attempt(() => stop.mutate({ id: libraryId }));
    if (result?.data) this.record(libraryId, result.data.cancelLibraryScan as ScanStatus);
  }

  /**
   * Follow every library's scan until the returned disposer runs; `pollMs`
   * paces the fallback while the server can't push.
   */
  follow(pollMs = 2500): () => void {
    const live = new LiveQuery(new LibraryScansStore(), [new LibraryScansUpdatesStore()], pollMs);
    const stopLive = live.start();
    const stopApply = $effect.root(() => {
      $effect(() => {
        const rows = live.data?.scannerStatus;
        if (!rows) return;
        untrack(() => { for (const row of rows) this.record(row.library.id, row.scan as ScanStatus); });
        this.found = rows.reduce((sum, row) => sum + (row.activeScan?.added ?? 0), 0);
      });
    });
    return () => { stopApply(); stopLive(); };
  }

  private record(libraryId: string, next: ScanStatus, started = false): void {
    const previous = this.byLibrary[libraryId];
    if (previous && (same(previous, next) || older(next, previous))) return;
    const wasRunning = started || previous?.state === "RUNNING";
    this.byLibrary[libraryId] = next;
    if (wasRunning && next.state !== "RUNNING") {
      // A scan changes what every work list holds.
      cache.markStale();
      this.onfinish(libraryId, next);
    }
  }
}

// Pushes carry every library, most of them unchanged.
const same = (a: ScanStatus, b: ScanStatus) => a.state === b.state && a.startedAt === b.startedAt && a.finishedAt === b.finishedAt;
// Read before the scan `than` started, so it would end that scan with the last one's result.
const older = (next: ScanStatus, than: ScanStatus) => !!next.startedAt && !!than.startedAt && Date.parse(next.startedAt) < Date.parse(than.startedAt);
