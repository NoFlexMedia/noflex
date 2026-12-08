// SPDX-License-Identifier: AGPL-3.0-only

import { BookSeriesStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  return { series: await routeQuery(event, new BookSeriesStore(), { id: event.params.id }) };
}
