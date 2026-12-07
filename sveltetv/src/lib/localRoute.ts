// SPDX-License-Identifier: AGPL-3.0-only
//
// The home server the short way, when this TV is on its network: a consumer
// router takes a stream out to its public address and back far slower than it
// switches one across the room.

const PROBE = JSON.stringify({ query: "{ serverInfo { id } }" });
const TIMEOUT_MS = 2000;

/**
 * The first of `urls` (`serverInfo.localUrls`), in the server's order, that answers
 * with the server's `id`; null when none does. A page served over HTTPS can't fetch
 * plain HTTP, so it doesn't try.
 */
export async function findLocalRoute(id: string | null | undefined, urls: readonly string[], secure = typeof location !== "undefined" && location.protocol === "https:"): Promise<string | null> {
  if (!id) return null;
  const candidates = urls.filter((url) => !secure || /^https:/i.test(url));
  const answers = await Promise.all(candidates.map((url) => answersAs(url, id)));
  const index = answers.indexOf(true);
  return index < 0 ? null : candidates[index]!;
}

async function answersAs(url: string, id: string): Promise<boolean> {
  // Older TVs have no AbortController: an answer after the timeout is ignored.
  const timeout = new Promise<null>((resolve) => setTimeout(() => resolve(null), TIMEOUT_MS));
  const answer = fetch(`${url}/graphql`, { method: "POST", headers: { "Content-Type": "application/json" }, body: PROBE })
    .then((response) => (response.ok ? response.json() : null))
    .catch(() => null);
  const body = (await Promise.race([answer, timeout])) as { data?: { serverInfo?: { id?: string } } } | null;
  return body?.data?.serverInfo?.id === id;
}
