// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoSearchStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  const query = event.url.searchParams.get("q")?.trim() ?? "";
  return { query, results: query ? await routeQuery(event, new PhotoSearchStore(), { query }) : null };
}
