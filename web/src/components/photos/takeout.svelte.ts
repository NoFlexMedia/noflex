// SPDX-License-Identifier: AGPL-3.0-only
//
// Sending a Google Takeout's archives to the server, which imports them
// once the last is whole. Each archive goes up as one `PUT`, carrying on
// from `HEAD`'s `Upload-Offset` after a drop, as photo uploads do. It
// lives outside any component, so closing the sheet doesn't stop it.

import { BeginTakeoutImportStore, PhotoImportsStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { mediaUrl } from "$lib/tokens.js";

export interface ArchiveProgress { name: string; size: number; sent: number; done: boolean }

class TakeoutSender {
  /** The archives of the import being sent, and how far each has got. */
  archives = $state<ArchiveProgress[]>([]);
  sending = $state(false);
  error = $state("");
  imports = $state<any[]>([]);
  #xhr: XMLHttpRequest | null = null;
  #cancelled = false;

  async refresh(): Promise<void> {
    const data = await request(new PhotoImportsStore());
    this.imports = data.photoImports;
  }

  /** Whether anything is under way: sending, or importing on the server. */
  get active(): boolean {
    return this.sending || this.imports.some((i) => ["RECEIVING", "QUEUED", "RUNNING"].includes(i.state));
  }

  async send(files: File[]): Promise<void> {
    if (this.sending || !files.length) return;
    this.error = "";
    this.#cancelled = false;
    this.sending = true;
    this.archives = files.map((file) => ({ name: file.name, size: file.size, sent: 0, done: false }));
    try {
      const data = await request(new BeginTakeoutImportStore(), {
        archives: files.map((file) => ({ fileName: file.name, sizeBytes: file.size })),
      });
      const urls: string[] = data.beginTakeoutImport.uploadUrls;
      await this.refresh();
      for (const [index, file] of files.entries()) {
        await this.#sendOne(file, mediaUrl(urls[index]!), this.archives[index]!);
        if (this.#cancelled) return;
      }
    } catch (cause) {
      if (!this.#cancelled) this.error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      this.sending = false;
      this.#xhr = null;
      void this.refresh().catch(() => {});
    }
  }

  /** Stop sending; the import itself is cancelled on the server. */
  stop(): void {
    this.#cancelled = true;
    this.#xhr?.abort();
  }

  async #sendOne(file: File, url: string, progress: ArchiveProgress): Promise<void> {
    let offset = 0;
    for (let attempt = 0; ; attempt++) {
      const status = await this.#put(file, url, offset, progress);
      if (status === 201) {
        progress.sent = file.size;
        progress.done = true;
        return;
      }
      if (this.#cancelled) return;
      if (attempt >= 5 || ![0, 202, 409].includes(status)) throw new Error(`The server refused ${file.name} (${status}).`);
      const head = await fetch(url, { method: "HEAD", cache: "no-store" });
      if (!head.ok) throw new Error(`The server lost ${file.name} (${head.status}).`);
      offset = Number(head.headers.get("Upload-Offset") ?? 0);
    }
  }

  #put(file: File, url: string, offset: number, progress: ArchiveProgress): Promise<number> {
    return new Promise((resolve) => {
      const xhr = new XMLHttpRequest();
      this.#xhr = xhr;
      xhr.open("PUT", url);
      xhr.setRequestHeader("Content-Type", "application/zip");
      if (offset > 0) xhr.setRequestHeader("Content-Range", `bytes ${offset}-*/${file.size}`);
      xhr.upload.onprogress = (event) => { progress.sent = offset + event.loaded; };
      xhr.onload = () => resolve(xhr.status);
      xhr.onerror = () => resolve(0);
      xhr.onabort = () => resolve(0);
      xhr.send(offset > 0 ? file.slice(offset) : file);
    });
  }
}

export const takeout = new TakeoutSender();
