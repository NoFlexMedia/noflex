// SPDX-License-Identifier: AGPL-3.0-only

// How hls.js reads the server's sessions, for every player that opens one.

import type { HlsConfig, RetryConfig } from "hls.js";
import { measured } from "$lib/playback.svelte.js";

const retry = { maxNumRetry: 8, retryDelayMs: 500, maxRetryDelayMs: 3000, shouldRetry: (config: RetryConfig | null | undefined, count: number) => count < (config?.maxNumRetry ?? 0) };
const policy = { default: { maxTimeToFirstByteMs: 15_000, maxLoadTimeMs: 30_000, timeoutRetry: retry, errorRetry: retry } };
// The server encodes a segment when it's asked for, and holds the request for up to 45 s.
const fragments = { default: { maxTimeToFirstByteMs: 50_000, maxLoadTimeMs: 120_000, timeoutRetry: retry, errorRetry: retry } };

/**
 * hls.js options for a session, starting at `startPosition` seconds of its
 * playlist; a live stream joins at its edge instead.
 */
export function hlsOptions(startPosition?: number): Partial<HlsConfig> {
  return {
    enableWorker: false, backBufferLength: 60, maxBufferLength: 30,
    manifestLoadPolicy: policy, playlistLoadPolicy: policy, fragLoadPolicy: fragments,
    // A ladder starts as high as the last stream held, or at the top: Auto tries the best first.
    abrEwmaDefaultEstimate: measured.bandwidthBps ?? 50_000_000,
    ...(startPosition == null ? {} : { startPosition }),
  };
}
