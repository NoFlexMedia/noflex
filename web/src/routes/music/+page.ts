// SPDX-License-Identifier: AGPL-3.0-only

import { MusicHomeStore, MyPlayQueuesStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  const [home, queues] = await Promise.all([routeQuery(event, new MusicHomeStore()), routeQuery(event, new MyPlayQueuesStore())]);
  return { home, queues };
}
