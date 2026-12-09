// SPDX-License-Identifier: AGPL-3.0-only
//
// The service worker (`src/service-worker.ts`) keeps the app's own files so
// Music opens with the server away. It's registered only while this browser
// keeps music for someone, so nobody else ever runs one, and goes with the
// last account's music. A dev server never registers it: Vite serves modules
// that change on every save, and a worker between them would break HMR.

import { dev } from "$app/environment";

const supported = (): boolean => typeof navigator !== "undefined" && "serviceWorker" in navigator;

export async function registerShell(): Promise<void> {
  if (dev || !supported()) return;
  try {
    // The worker script is always checked against the server, never the HTTP cache.
    await navigator.serviceWorker.register("/service-worker.js", { updateViaCache: "none" });
  } catch { /* Music still works online */ }
}

/** Let the worker go, and the app's files it kept, which nothing else reads. */
export async function unregisterShell(): Promise<void> {
  if (!supported()) return;
  try {
    for (const registration of await navigator.serviceWorker.getRegistrations()) await registration.unregister();
    for (const name of await caches.keys()) if (name.startsWith("noflex-shell-")) await caches.delete(name);
  } catch { /* nothing registered */ }
}

// One left from a build served at this address before stays out of the dev server's way.
if (dev && supported()) void unregisterShell();
