// SPDX-License-Identifier: AGPL-3.0-only

import { cache, ScanProgressStore, StartScanStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { attempt, poll } from "$lib/ui.svelte.js";

export interface ScanStatus {
  state: "IDLE" | "RUNNING" | "COMPLETED" | "FAILED";
  startedAt: string | null;
  finishedAt: string | null;
  error: string | null;
  summary: { added: number; updated: number; removed: number; errored: number } | null;
}

const progress = new ScanProgressStore();
const start = new StartScanStore();

/**
 * Libraries' scans as one view follows them. `onfinish` hears each scan that
 * ends while followed, after the work lists have been marked stale.
 */
export class ScanWatch {
  byLibrary = $state<Record<string, ScanStatus>>({});
  running = $derived(Object.keys(this.byLibrary).filter((id) => this.byLibrary[id]?.state === "RUNNING"));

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

  /** Re-reads running scans every `ms` until the returned disposer runs. */
  follow(ms = 2500): () => void {
    return poll(() => { for (const id of this.running) this.read(id); }, ms);
  }

  private record(libraryId: string, next: ScanStatus, started = false): void {
    const wasRunning = started || this.byLibrary[libraryId]?.state === "RUNNING";
    this.byLibrary[libraryId] = next;
    if (wasRunning && next.state !== "RUNNING") {
      // A scan changes what every work list holds.
      cache.markStale();
      this.onfinish(libraryId, next);
    }
  }
}
