// SPDX-License-Identifier: AGPL-3.0-only
//
// Hashes files off the main thread: `{ id, file }` in, `{ id, sha256 }` or
// `{ id, error }` out. WebCrypto for what fits comfortably in memory, the
// streaming hasher past that.

import { Sha256 } from "./sha256.js";

const WHOLE_LIMIT = 256 * 1024 * 1024;
const CHUNK = 8 * 1024 * 1024;

const hex = (buffer: ArrayBuffer) => Array.from(new Uint8Array(buffer), (byte) => byte.toString(16).padStart(2, "0")).join("");

async function hash(file: File): Promise<string> {
  if (file.size <= WHOLE_LIMIT) return hex(await crypto.subtle.digest("SHA-256", await file.arrayBuffer()));
  const hasher = new Sha256();
  for (let offset = 0; offset < file.size; offset += CHUNK) {
    hasher.update(new Uint8Array(await file.slice(offset, offset + CHUNK).arrayBuffer()));
  }
  return hasher.hex();
}

self.onmessage = async (event: MessageEvent<{ id: number; file: File }>) => {
  const { id, file } = event.data;
  try {
    postMessage({ id, sha256: await hash(file) });
  } catch (error) {
    postMessage({ id, error: error instanceof Error ? error.message : String(error) });
  }
};
