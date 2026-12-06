// SPDX-License-Identifier: AGPL-3.0-only
//
// Sending photos and videos from this browser to the viewer's library.
//
// Each file is hashed off the main thread, the library is asked which of
// those it already has, and the rest go up a few at a time: begin, then one
// `PUT` of the whole file to the signed URL. A `PUT` cut short carries on
// from where `HEAD` says the server stopped.

import { BeginPhotoUploadStore, PhotoChecksumsPresentStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { ApiError } from "$refresh";
import { mediaUrl } from "$lib/tokens.js";
import { addToAlbum } from "./actions.js";

export type UploadStatus = "hashing" | "waiting" | "sending" | "done" | "skipped" | "failed";

export interface UploadItem {
  id: number;
  file: File;
  status: UploadStatus;
  /** Bytes the server has. */
  sent: number;
  error: string;
  sha256: string;
  /** Bound for the Locked Folder. */
  locked: boolean;
  /** Bringing back the original of a photo the library keeps only as its optimized copy. */
  restores: boolean;
  /** The album it goes into once it's in the library, fixed when it was queued. */
  albumId: string | null;
  /** The photo it is in the library, once it's there. */
  workId: string | null;
  /** Why it couldn't go into its album, though it's in the library. */
  albumError: string;
}

/** What the queue tells the pages following it. */
export type UploadEvent =
  | { kind: "landed"; workId: string | null; locked: boolean }
  | { kind: "added"; albumId: string };

/** What the server reads, by extension (`noflex-photos`' `formats`). */
const EXTENSIONS = new Set([
  "jpg", "jpeg", "jpe", "heic", "heif", "hif", "avif", "png", "webp", "gif", "jxl", "tif", "tiff", "dng",
  "arw", "cr2", "cr3", "nef", "nrw", "orf", "raf", "rw2", "pef", "srw",
  "mp4", "m4v", "mov", "qt", "3gp", "3gpp", "mkv", "webm", "avi", "mts", "m2ts",
]);
/** Picker filter; `accept` can't name RAW formats by MIME type. */
export const ACCEPT = ["image/*", "video/*", ...[...EXTENSIONS].map((ext) => `.${ext}`)].join(",");

const extension = (name: string) => name.slice(name.lastIndexOf(".") + 1).toLowerCase();
export const readable = (file: File) => EXTENSIONS.has(extension(file.name));

const SENDING_AT_ONCE = 3;
const CHECK_BATCH = 500;
const QUOTA = "PHOTO_QUOTA_EXCEEDED";
/** How long the album additions of a burst of uploads wait to go as one. */
const ALBUM_BATCH_MS = 700;

class Uploads {
  items = $state<UploadItem[]>([]);
  /** Why sending stopped, when it did for everything (the quota). */
  halted = $state("");
  #listeners = new Set<(event: UploadEvent) => void>();
  #albumQueue = new Map<string, UploadItem[]>();
  #albumTimer: ReturnType<typeof setTimeout> | undefined;

  #nextId = 1;
  #worker: Worker | null = null;
  #hashing = new Map<number, (result: { sha256?: string; error?: string }) => void>();
  #hashQueue: UploadItem[] = [];
  #hashBusy = false;
  #checkQueue: UploadItem[] = [];
  #sending = 0;
  #inFlight = new Map<number, XMLHttpRequest>();

  get busy(): boolean {
    return this.items.some((item) => item.status === "hashing" || item.status === "waiting" || item.status === "sending");
  }

  get summary() {
    let done = 0, restored = 0, skipped = 0, failed = 0, total = 0, bytes = 0, sentBytes = 0;
    for (const item of this.items) {
      total++;
      if (item.status === "done" && item.restores) restored++;
      if (item.status === "done") done++;
      else if (item.status === "skipped") skipped++;
      else if (item.status === "failed") failed++;
      if (item.status !== "skipped" && item.status !== "failed") {
        bytes += item.file.size;
        sentBytes += item.status === "done" ? item.file.size : item.sent;
      }
    }
    return { done, restored, skipped, failed, total, bytes, sentBytes };
  }

  /**
   * Hear of each file the library gains and each album that gains what was
   * sent into it; returns the way to stop. The queue outlives the page that
   * started it, so a page only ever hears, never decides where a file goes.
   */
  listen(listener: (event: UploadEvent) => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  #emit(event: UploadEvent): void {
    for (const listener of this.#listeners) listener(event);
  }

  /**
   * Queue `files`, returning how many of them aren't photos or videos and
   * were left out. `locked` sends them to the Locked Folder, which must be
   * unlocked until they've gone; `albumId` adds them to that album once
   * they're in the library, wherever the viewer is by then.
   */
  add(files: Iterable<File>, { locked = false, albumId = null as string | null } = {}): number {
    let ignored = 0;
    const added: UploadItem[] = [];
    for (const file of files) {
      if (!readable(file) || file.size === 0) {
        ignored++;
        continue;
      }
      added.push({ id: this.#nextId++, file, status: "hashing", sent: 0, error: "", sha256: "", locked, restores: false, albumId: locked ? null : albumId, workId: null, albumError: "" });
    }
    if (!added.length) return ignored;
    this.halted = "";
    this.items.push(...added);
    // The state's proxies, so progress written later shows.
    const live = this.items.slice(-added.length);
    this.#hashQueue.push(...live);
    void this.#hashNext();
    return ignored;
  }

  /** Stop everything not yet sent; what's half sent resumes if added again. */
  cancel(): void {
    for (const request of this.#inFlight.values()) request.abort();
    this.#hashQueue = [];
    this.#checkQueue = [];
    for (const item of this.items) {
      if (item.status === "hashing" || item.status === "waiting" || item.status === "sending") {
        item.status = "failed";
        item.error = "Cancelled";
      }
    }
  }

  /** Forget the finished ones. */
  clear(): void {
    this.items = this.items.filter((item) => item.status === "hashing" || item.status === "waiting" || item.status === "sending");
    if (!this.items.length) this.halted = "";
  }

  /** Send the failed ones again, and add again what didn't go into its album. */
  retry(): void {
    this.halted = "";
    for (const item of this.items) {
      if (item.albumError) {
        item.albumError = "";
        this.#addToAlbum(item);
        continue;
      }
      if (item.status !== "failed") continue;
      item.error = "";
      if (item.sha256) {
        item.status = "waiting";
      } else {
        item.status = "hashing";
        this.#hashQueue.push(item);
      }
    }
    void this.#hashNext();
    this.#pump();
  }

  #hash(item: UploadItem): Promise<{ sha256?: string; error?: string }> {
    if (!this.#worker) {
      this.#worker = new Worker(new URL("./hash.worker.ts", import.meta.url), { type: "module" });
      this.#worker.onmessage = (event: MessageEvent<{ id: number; sha256?: string; error?: string }>) => {
        this.#hashing.get(event.data.id)?.(event.data);
        this.#hashing.delete(event.data.id);
      };
    }
    return new Promise((resolve) => {
      this.#hashing.set(item.id, resolve);
      this.#worker!.postMessage({ id: item.id, file: item.file });
    });
  }

  async #hashNext(): Promise<void> {
    if (this.#hashBusy) return;
    this.#hashBusy = true;
    try {
      while (this.#hashQueue.length) {
        const item = this.#hashQueue.shift()!;
        if (item.status !== "hashing") continue;
        const result = await this.#hash(item);
        if (item.status !== "hashing") continue;
        if (!result.sha256) {
          this.#fail(item, `Couldn’t read the file: ${result.error ?? "unknown error"}`);
          continue;
        }
        item.sha256 = result.sha256;
        this.#checkQueue.push(item);
        // Ask in batches, but don't hold the first files back behind a big folder.
        if (this.#checkQueue.length >= CHECK_BATCH || !this.#hashQueue.length || this.#sending < SENDING_AT_ONCE) await this.#check();
      }
      await this.#check();
    } finally {
      this.#hashBusy = false;
    }
  }

  /**
   * Leave out what the library already has where each is going, then send
   * the rest. A photo kept only as its optimized copy is sent, to bring its
   * original back, and one out in the library sent to the Locked Folder is
   * begun, which moves it in.
   */
  async #check(): Promise<void> {
    if (!this.#checkQueue.length) return;
    const batch = this.#checkQueue.splice(0, CHECK_BATCH);
    const where = ({ locked, sha256 }: { locked: boolean; sha256: string }) => `${locked ? "locked" : "library"}:${sha256}`;
    const present = new Set<string>();
    try {
      for (const locked of [false, true]) {
        const checksums = [...new Set(batch.filter((item) => item.locked === locked).map((item) => item.sha256))];
        if (!checksums.length) continue;
        const data = await request(new PhotoChecksumsPresentStore(), { checksums, locked });
        for (const sha256 of data.photoChecksumsPresent) present.add(where({ locked, sha256 }));
      }
    } catch {
      // Beginning each one finds the ones it has anyway.
    }
    // The same file twice in one go to the same place goes up once.
    const queued = new Set(this.items.filter((item) => item.sha256 && ["waiting", "sending", "done"].includes(item.status)).map(where));
    for (const item of batch) {
      if (item.status !== "hashing") continue;
      // One bound for an album is begun anyway: the library's copy, which
      // beginning names, joins the album.
      item.status = (present.has(where(item)) && !item.albumId) || queued.has(where(item)) ? "skipped" : "waiting";
      queued.add(where(item));
    }
    this.#pump();
  }

  #pump(): void {
    if (this.halted) return;
    while (this.#sending < SENDING_AT_ONCE) {
      const next = this.items.find((item) => item.status === "waiting");
      if (!next) return;
      next.status = "sending";
      this.#sending++;
      void this.#send(next).finally(() => {
        this.#sending--;
        this.#pump();
      });
    }
  }

  async #send(item: UploadItem): Promise<void> {
    let start;
    try {
      const data = await request(new BeginPhotoUploadStore(), {
        input: { fileName: item.file.name, sizeBytes: item.file.size, sha256: item.sha256, locked: item.locked },
      });
      start = data.beginPhotoUpload;
    } catch (cause) {
      if (cause instanceof ApiError && cause.codes.includes(QUOTA)) {
        this.halted = cause.message;
        item.status = "waiting";
        return;
      }
      this.#fail(item, cause instanceof Error ? cause.message : String(cause));
      return;
    }
    if (item.status !== "sending") return;
    if (start.status === "EXISTING" || !start.url) {
      item.status = "skipped";
      // Already in the library, so it only has to join the album.
      item.workId = start.existing?.workId ?? null;
      this.#addToAlbum(item);
      return;
    }
    item.restores = start.status === "RESTORE";
    const url = mediaUrl(start.url);
    try {
      let offset = start.status === "RESUME" ? await this.#offset(url) : 0;
      // A connection that drops mid-file picks up where the server stopped, a few times over.
      for (let attempt = 0; ; attempt++) {
        const result = await this.#put(item, url, offset);
        if (result.done) {
          item.status = "done";
          item.sent = item.file.size;
          item.workId = result.workId;
          this.#emit({ kind: "landed", workId: result.workId, locked: item.locked });
          this.#addToAlbum(item);
          return;
        }
        if (attempt >= 4 || item.status !== "sending") throw new Error(result.error);
        offset = await this.#offset(url);
      }
    } catch (cause) {
      if (item.status === "sending") this.#fail(item, cause instanceof Error ? cause.message : String(cause));
    }
  }

  async #offset(url: string): Promise<number> {
    const response = await fetch(url, { method: "HEAD", cache: "no-store" });
    if (!response.ok) throw new Error(`The server lost this upload (${response.status}).`);
    return Number(response.headers.get("Upload-Offset") ?? 0);
  }

  /** One `PUT` from `offset`; `done` once the server has all of it. */
  #put(item: UploadItem, url: string, offset: number): Promise<{ done: boolean; workId: string | null; error: string }> {
    return new Promise((resolve) => {
      const xhr = new XMLHttpRequest();
      this.#inFlight.set(item.id, xhr);
      xhr.open("PUT", url);
      xhr.setRequestHeader("Content-Type", "application/octet-stream");
      if (offset > 0) xhr.setRequestHeader("Content-Range", `bytes ${offset}-*/${item.file.size}`);
      xhr.upload.onprogress = (event) => { item.sent = offset + event.loaded; };
      const finish = (result: { done: boolean; workId: string | null; error: string }) => {
        this.#inFlight.delete(item.id);
        resolve(result);
      };
      xhr.onload = () => {
        if (xhr.status === 201) {
          let workId = null;
          try { workId = JSON.parse(xhr.responseText).workId ?? null; } catch { /* landed regardless */ }
          finish({ done: true, workId, error: "" });
        } else if (xhr.status === 409 && /already has/.test(xhr.responseText)) {
          item.status = "skipped";
          finish({ done: false, workId: null, error: "" });
        } else if (xhr.status === 202 || xhr.status === 409) {
          finish({ done: false, workId: null, error: "The upload stopped short." });
        } else if (xhr.status === 415) {
          item.status = "failed";
          item.error = "Not a photo or video NoFlex reads.";
          finish({ done: false, workId: null, error: item.error });
        } else {
          item.status = "failed";
          item.error = xhr.responseText || `The server refused it (${xhr.status}).`;
          finish({ done: false, workId: null, error: item.error });
        }
      };
      xhr.onerror = () => finish({ done: false, workId: null, error: "The connection dropped." });
      xhr.onabort = () => finish({ done: false, workId: null, error: "Cancelled" });
      xhr.send(offset > 0 ? item.file.slice(offset) : item.file);
    });
  }

  /** Add `item` to the album it was sent into, with the others landing about now. */
  #addToAlbum(item: UploadItem): void {
    if (!item.albumId || !item.workId) return;
    const queued = this.#albumQueue.get(item.albumId) ?? [];
    queued.push(item);
    this.#albumQueue.set(item.albumId, queued);
    clearTimeout(this.#albumTimer);
    this.#albumTimer = setTimeout(() => void this.#flushAlbums(), ALBUM_BATCH_MS);
  }

  async #flushAlbums(): Promise<void> {
    const batches = [...this.#albumQueue];
    this.#albumQueue.clear();
    for (const [albumId, items] of batches) {
      try {
        await addToAlbum(albumId, [...new Set(items.map((item) => item.workId!))]);
        this.#emit({ kind: "added", albumId });
      } catch (cause) {
        const message = cause instanceof Error ? cause.message : String(cause);
        for (const item of items) item.albumError = message;
      }
    }
  }

  #fail(item: UploadItem, error: string): void {
    item.status = "failed";
    item.error = error;
  }
}

export const uploads = new Uploads();

/** Every file under a dropped folder, read through the entries API. */
export async function filesFromDrop(transfer: DataTransfer): Promise<File[]> {
  const entries = [...transfer.items].flatMap((item) => {
    const entry = item.kind === "file" ? item.webkitGetAsEntry?.() : null;
    return entry ? [entry] : [];
  });
  if (!entries.length) return [...transfer.files];
  const files: File[] = [];
  const walk = async (entry: FileSystemEntry): Promise<void> => {
    if (entry.isFile) {
      files.push(await new Promise<File>((resolve, reject) => (entry as FileSystemFileEntry).file(resolve, reject)));
    } else if (entry.isDirectory) {
      const reader = (entry as FileSystemDirectoryEntry).createReader();
      // `readEntries` hands them over a page at a time until it hands over none.
      for (;;) {
        const page = await new Promise<FileSystemEntry[]>((resolve, reject) => reader.readEntries(resolve, reject));
        if (!page.length) break;
        for (const child of page) await walk(child);
      }
    }
  };
  for (const entry of entries) await walk(entry);
  return files;
}
