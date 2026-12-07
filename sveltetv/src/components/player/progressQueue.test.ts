// SPDX-License-Identifier: AGPL-3.0-only

import { expect, it, vi } from "vitest";
import { progressQueue } from "./progressQueue.js";

function delayedReply() {
  let resolve!: (state: string) => void;
  const promise = new Promise<string>((done) => { resolve = done; });
  return { promise, resolve };
}

it("reports STOPPED after the pending heartbeat", async () => {
  const enqueue = progressQueue(() => true);
  const heartbeat = delayedReply();
  const applied: string[] = [];
  const stopped = vi.fn(async () => "STOPPED");
  void enqueue(() => heartbeat.promise, (state) => applied.push(state));
  const pending = enqueue(stopped, (state) => applied.push(state));
  await Promise.resolve();
  expect(stopped).not.toHaveBeenCalled();
  heartbeat.resolve("PLAYING");
  await pending;
  expect(applied).toEqual(["PLAYING", "STOPPED"]);
});

it("ignores an old viewer's reply and does not send their queued STOPPED as the next viewer", async () => {
  let current = true;
  const enqueue = progressQueue(() => current);
  const heartbeat = delayedReply();
  const send = vi.fn(() => heartbeat.promise);
  const apply = vi.fn();
  const stopped = vi.fn(async () => "STOPPED");
  void enqueue(send, apply);
  const pending = enqueue(stopped, apply);
  await Promise.resolve();
  expect(send).toHaveBeenCalledOnce();
  current = false;
  heartbeat.resolve("PLAYING");
  await pending;
  expect(stopped).not.toHaveBeenCalled();
  expect(apply).not.toHaveBeenCalled();
});
