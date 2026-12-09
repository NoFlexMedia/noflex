// SPDX-License-Identifier: AGPL-3.0-only

import adapter from "@sveltejs/adapter-static";

export default {
  kit: {
    adapter: adapter({ fallback: "index.html", strict: true }),
    // Registered only while music is kept here ($lib/music/offline/shell.ts).
    serviceWorker: { register: false },
    // Every page links the app's files from the root, as the fallback the server
    // answers each route with does, so the shell the worker keeps opens anywhere.
    paths: { relative: false },
    alias: { $codecs: "../lib/ts/codecSupport.ts", $devices: "../lib/ts/device.ts", $quality: "../lib/ts/quality.ts", $segments: "../lib/ts/segments.ts", $format: "../lib/ts/format.ts", $tracks: "../lib/ts/tracks.ts", $player: "../lib/ts/player.ts", $refresh: "../lib/ts/refresh.ts", $motion: "../lib/ts/motion.ts", $status: "../lib/ts/status.ts", $listening: "../lib/ts/listening.ts", $music: "../lib/ts/music", $components: "src/components", $houdini: ".houdini", "$houdini/*": ".houdini/*" },
    csp: {
      mode: "hash",
      directives: {
        "base-uri": ["none"],
        "form-action": ["self"],
        "frame-ancestors": ["none"],
        "object-src": ["none"],
        "script-src": ["self"],
        "style-src": ["self"],
      },
    },
  },
};
