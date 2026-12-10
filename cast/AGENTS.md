# Cast

`cast/` holds the Google Cast receiver. A sender (the web's `web/src/lib/cast.svelte.ts`, the app's `flutter/lib/features/cast/`) starts a session on a Cast device and loads a stream; the receiver plays it with the NoFlex look. None of it has run on a real Cast device: it follows Google's documented API only.

## Receiver

`cast/receiver/v<N>/` is a static app: `index.html`, `receiver.js`, `receiver.css`, and `codecs.js`, which the site build bundles from `lib/ts/codecSupport.ts` (`site/scripts/cast-receiver.js`). It loads Google's receiver framework from Google, as every receiver must.

- **Versioned by directory.** The Cast Developer Console points at one `v<N>/` URL. A change a published sender can't tolerate gets a new directory; `customData.protocol` in the load request names the dialect.
- **Hosted over HTTPS by the site**, which copies `cast/receiver/` as is: `v1` is `https://noflex.dev/cast/receiver/v1/`. For development, register test devices and point the Console at an `http://` LAN address serving `site/build/cast/receiver/` after `just site build` (the source lacks `codecs.js`).
- `node --check cast/receiver/v1/receiver.js` is the only check that runs without a device.
- **Our own player, not `cast-media-player`**: the framework plays into a plain `<video>` and `receiver.js` draws over it.
- **The load request's `customData` carries what the receiver draws**: `offsetMs` (a linear transcode's zero), `durationMs`, `backdrop`, and `stream` for the chips and stream info.
- **It reports health; it decides nothing.** `{type: "health"}` messages carry Shaka's bandwidth estimate and buffering changes; the sender's Auto quality acts on them.
- **It probes its own device**: asked `{type: "capabilities"}` on `urn:x-cast:dev.noflex.cast`, it runs the web client's walk (`probeElsewhere`) and answers with the whole `ClientCapabilities`. Google's Default Media Receiver can't be asked, so senders go by model name (`castCapabilities`).

### Progress

- `customData.progress` gives the receiver the server's GraphQL URL and a six-hour `progressToken` bound to that playback, never an account's access or refresh token.
- **The sender stays the fallback.** A receiver report lets senders stand down for 30 s; a failed or stale one leaves them reporting. Reports can overlap, and failure never interrupts playback.

### Music

- **Music loads as a CAF queue** (`LOAD` with `queueData`), each item `MusicTrackMediaMetadata` (title, artist, albumName, the cover first in `images`) and its own `customData`: `music: true`, `progress` (that track's playback grant), `durationMs`, `stream`, `gainDb` and `peakDb` (the leveling the sender chose and the true peak after it), `eq` (the listener's equalizer), and `transition`, the server's sweet-fade plan into the item from the one named by its `after`.
- **The receiver adopts each item as it starts** (`adopt`, on `PLAYER_LOAD_COMPLETE`): a queue's next track arrives without a `LOAD`, so per-track state and progress reporting follow the item, not the load.
- **Music can go through Web Audio** (`buildGraph`): fades, leveling, the equalizer's preamp and ten bands, and the web's limiter, whose rules `receiver.js` copies from `lib/ts/music` (`eq.ts`, `output.ts`, `leveling.ts`, `fades.ts`). An element routed into Web Audio stays routed and loses Dolby passthrough, so the graph is built only once a track boosts or the equalizer shapes; until then the element's volume levels down and fades. The context must be running before the element is routed, or it would play nothing.
- **Music loads with `crossOrigin` set only where the page can read its server** (`readableFrom`): Web Audio hears silence from an element without it, and an element with it fails outright where CORS (`cross_origin` on the server) or mixed content stands in the way. Unreadable music plays by the element's volume alone.
- **A film after the graph gets a fresh element** (`freshElement`): CAF takes `setMediaElement` only while nothing is loaded, so the receiver tries as the film loads and keeps whichever element CAF filled (`settleElement`). While CAF keeps the routed one, the graph passes it straight out with every channel.
- **Items preload 20 s before the one before ends** (`QUEUE_PRELOAD_S`), so tracks run on near gapless. CAF starts an item only once the one before has gone, so a sweet fade never overlaps: the outgoing track fades on the plan and stops at `outgoingEndMs` (a jump, counted as played out), the incoming one starts at `incomingStartMs` and fades in. Fades follow the element's clock (`followFades`), and only a track reached by playing on fades in; a skip starts plainly.
- An `{type: "equalizer", eq}` message changes the equalizer while music plays; senders send it as the listener changes theirs.
- Both senders send music this way: the app's `cast_music.dart` and the web's `castQueue` in `cast.svelte.ts`, which has never run on a real device either.
- **Hidden tracks stay off the device** (`deviceWindow` and `toInsert` in `lib/ts/music/order.ts`, `castWindow` and `entriesToInsert` in the app's `cast_music.dart`): the window holds the current item, hidden or not, and after it only what moving on plays, so the receiver's own next and previous pass over them as the senders' players do. A hidden track picked in the queue is sent then, after the item playing, and jumped to.
- **The server's play queue stays the truth.** The sender loads a window of it, reports `playQueuePosition` as the device's current item changes, and inserts what the server adds (radio refills, autoplay, the guest DJ) with `QUEUE_INSERT`. The receiver never calls the server's queue API.

## Senders

`web/src/lib/cast.svelte.ts` is the browser's side, for Chrome with the server's `cast_sdk` on (`docs/CONFIGURATION.md`). `flutter/lib/features/cast/` speaks CASTV2 itself (see [its `AGENTS.md`](../flutter/lib/features/cast/AGENTS.md)) and sends the same messages, so the receiver can't tell the senders apart.

- **A Cast session is one more device in the Play-on list** (`connect.external`). Google's own button starts and ends sessions, as Cast's guidelines require, and never goes inside our menu.
- The receiver app id is `VITE_CAST_APP_ID` at build time, defaulting to Google's Default Media Receiver (`CC1AD845`), which plays without our look.
- **The device holds what a sender needs to resume** (`customData.sender`), returned with every media status, so a sender joining its own viewer's session adopts it. The receiver ignores `sender`.
- **A dropped connection doesn't end a title**: the device plays on. A title ends when the device says so: idle, our app gone, or another app on screen.
- **Report the device's last position, never a reset.** An idle or lost device reads `currentTime` 0, and `reportProgress` stores whatever it's given.
