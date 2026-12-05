// SPDX-License-Identifier: AGPL-3.0-only
//
// Setting the TV up from a phone. While the TV is asking for its server or for someone to
// sign in, the host makes it findable on the network. The viewer's phone, signed in
// already, approves a device code for it and sends that with its server's address, so
// nobody types anything on the TV. The phone does the approving, so the TV hands out
// nothing; all a request can do is what typing on this screen could.

import { createEffect, createMemo, onCleanup } from "solid-js";
import { host, type SetUpRequest } from "$lib/host.js";
import { app, checkDeviceCode, connect } from "$lib/session.js";
import { normalizeOrigin, serverOrigin } from "$lib/tokens.js";
import { toast } from "$lib/ui.js";

let busy = false;

export async function receiveSetUp({ server, code, from }: SetUpRequest): Promise<string | null> {
  if (busy) return "The TV is already being set up.";
  busy = true;
  try {
    const origin = normalizeOrigin(server);
    if (origin !== serverOrigin()) {
      // Changing server would forget everyone signed in here, which isn't the phone's to do.
      if (app.profiles.length) return "This TV uses another server. Choose Change server on the TV first.";
      await connect(origin);
    }
    if (app.phase !== "auth") return "The TV can’t sign in to that server yet.";
    if (!(await checkDeviceCode(code))) return "The TV couldn’t sign in with that code. Try again.";
    if (from) toast(`Set up from ${from}`, "success");
    return null;
  } finally {
    busy = false;
  }
}

/** Findable only while a phone could help: choosing a server or signing in. */
export function startSetUpReceiver(): void {
  if (!host.awaitSetUp) return;
  // A memo, so going from the server to signing in mid-request doesn't restart the listener.
  const waiting = createMemo(() => app.phase === "connect" || app.phase === "auth");
  createEffect(() => {
    if (!waiting()) return;
    host.awaitSetUp!(receiveSetUp);
    onCleanup(() => host.awaitSetUp!(null));
  });
}
