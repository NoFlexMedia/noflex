// SPDX-License-Identifier: AGPL-3.0-only

import { activateServer, ensureLinkedServers } from "$lib/servers.svelte.js";
import { hasSession } from "$lib/tokens.js";

export async function load(event) {
  // A linked server's book reads from that server, as its title page does.
  const server = event.url.searchParams.get("server");
  if (server && hasSession()) {
    await ensureLinkedServers();
    activateServer(server);
  }
  return { workId: event.params.id, fileId: event.url.searchParams.get("file"), restart: event.url.searchParams.has("restart") };
}
