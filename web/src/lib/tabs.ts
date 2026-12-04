// SPDX-License-Identifier: AGPL-3.0-only
//
// A tab opened while another is signed in starts signed in as that tab's
// person. Tokens never cross tabs: two tabs spending one refresh token would
// look like replay to the server, which revokes the session for both. So the
// new tab gets a session of its own the way a TV does, with a device code an
// open tab approves.

type Message =
  | { kind: "ask"; from: string }
  | { kind: "here"; to: string; from: string; activeAt: number }
  | { kind: "approve"; to: string; from: string; code: string }
  | { kind: "approved"; to: string; ok: boolean };

/** How long a new tab listens for open ones: they answer within a task or two. */
const ASK_MS = 250;
/** Approving is one request from the open tab. */
const APPROVE_MS = 8000;

const me = typeof crypto !== "undefined" && "randomUUID" in crypto ? crypto.randomUUID() : String(Math.random());
const channel = typeof BroadcastChannel !== "undefined" ? new BroadcastChannel("noflex.session") : null;
const listeners = new Set<(message: Message) => void>();
channel?.addEventListener("message", (event: MessageEvent<Message>) => {
  if ("to" in event.data && event.data.to !== me) return;
  for (const listener of listeners) listener(event.data);
});

// The tab the viewer used last is the one a new tab came from: a link opened
// in the background leaves it focused, a typed address left it a moment ago.
let activeAt = Date.now();
if (typeof window !== "undefined") {
  const touch = () => { activeAt = Date.now(); };
  addEventListener("focus", touch);
  addEventListener("blur", touch);
}

function listen(listener: (message: Message) => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/**
 * Answer new tabs while `signedIn()` says this one can, approving their codes
 * with `approve` (the viewer's own `authorizeDeviceCode`).
 */
export function answerTabs(signedIn: () => boolean, approve: (code: string) => Promise<boolean>): void {
  listen((message) => {
    if (!signedIn()) return;
    if (message.kind === "ask") {
      channel?.postMessage({ kind: "here", to: message.from, from: me, activeAt: document.hasFocus() ? Date.now() : activeAt } satisfies Message);
    } else if (message.kind === "approve") {
      approve(message.code).catch(() => false).then((ok) => channel?.postMessage({ kind: "approved", to: message.from, ok } satisfies Message));
    }
  });
}

/** The signed-in tab used most recently, or null when none answers. */
export function findSignedInTab(): Promise<string | null> {
  if (!channel) return Promise.resolve(null);
  return new Promise((resolve) => {
    let best: { tab: string; activeAt: number } | null = null;
    const stop = listen((message) => {
      if (message.kind === "here" && (!best || message.activeAt > best.activeAt)) best = { tab: message.from, activeAt: message.activeAt };
    });
    channel.postMessage({ kind: "ask", from: me } satisfies Message);
    setTimeout(() => { stop(); resolve(best?.tab ?? null); }, ASK_MS);
  });
}

/** Have `tab` approve `code` for this one. */
export function askApproval(tab: string, code: string): Promise<boolean> {
  if (!channel) return Promise.resolve(false);
  return new Promise((resolve) => {
    const timer = setTimeout(() => { stop(); resolve(false); }, APPROVE_MS);
    const stop = listen((message) => {
      if (message.kind !== "approved") return;
      clearTimeout(timer);
      stop();
      resolve(message.ok);
    });
    channel.postMessage({ kind: "approve", to: tab, from: me, code } satisfies Message);
  });
}
