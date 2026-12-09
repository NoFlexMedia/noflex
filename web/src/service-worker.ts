// SPDX-License-Identifier: AGPL-3.0-only
//
// Keeps the app's own files, so Music opens and plays what's downloaded while
// the server is away. It's registered only while music is kept in this
// browser (`$lib/music/offline/shell.ts`), and it owns nothing else:
//
// - This build's files are kept whole when it installs and served from there;
//   anything else (GraphQL, streams, art, downloads) never passes through it.
// - A page is asked of the server first and the kept shell answers only when
//   the server doesn't, so a server that's there always gives the newest app.
// - A new build's worker takes over at once and drops the last build's
//   files; kept music lives in caches it never touches.

/// <reference no-default-lib="true"/>
/// <reference lib="esnext" />
/// <reference lib="webworker" />
/// <reference types="@sveltejs/kit" />

import { build, files, version } from "$service-worker";

const sw = self as unknown as ServiceWorkerGlobalScope;

const SHELL = `noflex-shell-${version}`;
// The app's one page, as the server answers any of its routes; asked for by `/`, which every host of the build serves.
const PAGE = "/";
// The reader's PDF worker and the map's are large and useless without the server;
// the build's version is how a page finds out there's a newer one.
const SKIPPED = /\/(pdf\.worker|maplibre-gl-worker)[^/]*$|^\/_app\/version\.json$/;
const KEPT = new Set([...build, ...files].filter((path) => !SKIPPED.test(path)));
// Behind a proxy, a server that's down answers through it with one of these.
const GATEWAY = new Set([502, 503, 504]);
// A server this slow to send a page is as good as away; the kept shell opens and finds out.
const PAGE_WAIT_MS = 5000;

// The server's own routes, which a navigation may reach (a download link, a sign-in's return).
const SERVER = /^\/(graphql|stream|download|images|trickplay|auth|plugins|api|rest|health|healthz|attributions|avatars|optimized|artwork-candidates|title-art|_app)(\/|$)|^\/discover\/images\/|^\/photos\/(uploads|assets|downloads|imports|map|shared)(\/|$)/;

sw.addEventListener("install", (event) => {
  event.waitUntil((async () => {
    const cache = await caches.open(SHELL);
    await cache.addAll([...KEPT, PAGE]);
    await sw.skipWaiting();
  })());
});

sw.addEventListener("activate", (event) => {
  event.waitUntil((async () => {
    for (const name of await caches.keys()) {
      if (name.startsWith("noflex-shell-") && name !== SHELL) await caches.delete(name);
    }
    await sw.clients.claim();
  })());
});

sw.addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== sw.location.origin) return;
  if (KEPT.has(url.pathname)) event.respondWith(kept(request, url.pathname));
  else if (request.mode === "navigate" && !SERVER.test(url.pathname) && !url.pathname.split("/").pop()?.includes(".")) event.respondWith(page(request));
});

async function kept(request: Request, path: string): Promise<Response> {
  return (await (await caches.open(SHELL)).match(path)) ?? fetch(request);
}

async function page(request: Request): Promise<Response> {
  if (navigator.onLine !== false) {
    const answer = await Promise.race([
      fetch(request).catch(() => null),
      new Promise<null>((resolve) => setTimeout(() => resolve(null), PAGE_WAIT_MS)),
    ]);
    if (answer && !GATEWAY.has(answer.status)) return answer;
  }
  return (await (await caches.open(SHELL)).match(PAGE)) ?? Response.error();
}
