// SPDX-License-Identifier: AGPL-3.0-only

import { AdminStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

// The guide reads what Administration does: libraries, users and plugins.
export async function load(event) {
  return { admin: await routeQuery(event, new AdminStore()) };
}
