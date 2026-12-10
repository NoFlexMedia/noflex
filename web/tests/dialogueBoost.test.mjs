// SPDX-License-Identifier: AGPL-3.0-only

import { test } from "node:test";
import assert from "node:assert/strict";
import { compressorMakeupDb } from "../src/lib/dialogueBoost.ts";

// What Chrome 158's DynamicsCompressorNode adds to a signal far below its
// threshold, measured with an OfflineAudioContext.
const MEASURED = [
  [-24, 9, 3, 7.9061],
  [-1, 0, 20, 0.5699],
  [-24, 30, 12, 3.6604],
  [-50, 0, 2, 15.0],
];

test("the browser compressor's own makeup is known, so the boost's matches the server's", () => {
  for (const [threshold, knee, ratio, db] of MEASURED) {
    assert.ok(Math.abs(compressorMakeupDb(threshold, knee, ratio) - db) < 0.01, `${threshold} dB, knee ${knee}, ratio ${ratio}`);
  }
});
