// SPDX-License-Identifier: AGPL-3.0-only

import { MyListeningStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";
import { LISTENING_PERIODS, type ListeningPeriod } from "$music/stats";

const store = new MyListeningStore();

export async function load(event) {
  const asked = event.url.searchParams.get("period");
  const period: ListeningPeriod = LISTENING_PERIODS.find((each) => each.value === asked)?.value ?? "LAST_30_DAYS";
  // The server's days start at the viewer's midnight.
  return { period, listening: await routeQuery(event, store, { period, offset: -new Date().getTimezoneOffset() }) };
}
