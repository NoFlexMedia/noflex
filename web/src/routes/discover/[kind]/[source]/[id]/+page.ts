// SPDX-License-Identifier: AGPL-3.0-only

import { DiscoverTitleStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

// `/discover/{kind}/{namespace}/{value}`: one opaque id, as `titleHref`
// writes it. SvelteKit hands params over decoded already, an encoded slash
// included, so decoding again would break a value holding `%`.
export async function load(event) {
  const kind = event.params.kind === "series" ? "SERIES" : "MOVIE";
  const ids = [{ namespace: event.params.source, value: event.params.id }];
  return { kind, ids, title: await routeQuery(event, new DiscoverTitleStore(), { kind, ids }) };
}
