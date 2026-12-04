# Cast

`cast/` holds the Google Cast receiver. A sender (the web's `web/src/lib/cast.svelte.ts`, the app's `flutter/lib/features/cast/`) starts a session on a Cast device and loads a stream; the receiver plays it with the NoFlex look. None of it has run on a real Cast device: the framework's playback, Shaka, the touch and D-pad paths, and the sender's session events follow Google's documented API only.

## Receiver

`cast/receiver/v<N>/` is a static app: `index.html`, `receiver.js`, `receiver.css`, and `codecs.js`, which the site build bundles from `lib/ts/codecSupport.ts` (`site/scripts/cast-receiver.js`). It loads Google's receiver framework from Google, as every receiver must.

- **Versioned by directory.** The Cast Developer Console points at one `v<N>/` URL. A change a published sender can't tolerate gets a new directory; `customData.protocol` in the load request names the dialect, and an older receiver plays what it understands.
- **Hosted over HTTPS by the website** (Cast requires it for a published receiver): `site/` copies `cast/receiver/` as is, so `v1` is `https://noflex.dev/cast/receiver/v1/`. For development the Console accepts an `http://` LAN address for an unpublished app with registered test devices: serve `site/build/cast/receiver/` after `just site build`, since the source directory lacks `codecs.js`.
- `node --check cast/receiver/v1/receiver.js` is the only check that runs without a device.
- **Our own player, not `cast-media-player`.** The framework plays into a plain `<video class="castMediaElement">` and `receiver.js` draws over it: idle screen, artwork while loading, title, quality chips and timeline when paused or seeking, a spinner only after 400 ms, and stream info. `uiConfig.touchScreenOptimizedApp` is what Google requires without `cast-media-player`; smart displays get our buttons (`body.touchscreen`), and a TV that passes its D-pad gets Enter, ←/→, and ↑ for stream info.
- `receiver.css` ports `web/src/app.css`'s tokens by hand, in `vh`, so a 1080p TV, a 720p Chromecast, and a Nest Hub share one layout. Icons are inline Phosphor paths.
- **The load request says how it's playing**: `customData` carries `offsetMs` (a linear transcode's zero), `durationMs`, `backdrop`, and `stream` (route, plan, reasons, source and target, encoder, quality) for the chips and the stream info panel. The panel opens from the sender (`{type: "stats"}`) or the D-pad.
- **It reports health; it decides nothing.** `{type: "health", kind}` goes out on load, on every buffering change, on a ladder switch, and every 5 s while playing, with Shaka's bandwidth estimate and the stream's size, rate, and dropped frames. The sender's Auto quality acts on it.
- **HLS goes through Shaka** (`useShakaForHls`) for adaptive bitrate across a ladder and its bandwidth estimate; `shakaConfig` waits 50 s for a segment the server is still encoding.
- **It probes its own device.** Asked `{type: "capabilities"}` on `urn:x-cast:dev.noflex.cast`, it runs the web client's walk (`probeElsewhere`) with each `MediaQuestion` put to `canDisplayType` and answers with the whole `ClientCapabilities` (about 500 questions, one message).
- Google's Default Media Receiver can't be probed, so `castCapabilities` goes by model name (Google's device table) and falls back to H.264 level 4.1.

### Progress

- The sender resolves the title, opens the playback session, and resumes from the viewer's place. `customData.progress` gives the receiver the originating server's GraphQL URL and a six-hour `progressToken` bound to that playback and its unlocked login, never an account's access or refresh token.
- The receiver reports source time through `reportPlaybackProgress` every 15 s and on playback changes; a final `STOPPED` also attempts session cleanup.
- **The sender stays the fallback.** A successful receiver report lets connected senders stand down for 30 s; a failed or stale one leaves them reporting. Reports can overlap: delivery is not exactly-once.
- An HTTPS receiver reporting to a plain-HTTP server can be blocked by mixed-content or local-network policy, and an HTTPS server still needs a trusted certificate and CORS. Failure never interrupts playback: one quiet notice asks the viewer to keep a sender open. With neither path, the title plays on unsaved, and receiver shutdown can lose the final report.

## Senders

`web/src/lib/cast.svelte.ts` is the browser's side, for Chrome with the server's `cast_sdk` on (`docs/CONFIGURATION.md`), since the page's policy must admit Google's sender script.

- **A Cast session is one more device in the Play-on list and now-playing bar** (`connect.external`, with a `Route` to steer it). Google's own button (`CastButton`, the SDK's `google-cast-launcher`) starts and ends sessions, as Cast's guidelines require, and never goes inside our menu.
- The receiver app id is `VITE_CAST_APP_ID` at build time, defaulting to Google's Default Media Receiver (`CC1AD845`), which plays the stream without our look.
- **A sender reports every 15 s** unless the receiver recently confirmed a report. It remains the fallback for older or unreachable receivers and ends the server session when the title stops or the Cast session ends.
- **The device holds what a sender needs to resume**: `customData.sender` (viewer's user id, linked server id, server session, file, edition, quality, ladder), which the device returns with every media status. A sender joining a session playing for its own viewer adopts it and reports from the device's position, covering a reloaded page, a relaunched app, or one sender taking over from another. The receiver ignores `sender`; its `progress` grant is only for reporting.
- **A dropped connection doesn't end a title**: the device plays on, so the server session is kept. A title ends when the device says so: idle, our app gone, or another app on screen.
- **Report the device's last position, never a reset.** An idle or lost device reads `currentTime` 0, and `reportProgress` stores whatever it's given, so reporting it would wipe the viewer's place.
- It requests playback with the receiver's probed profile (cached per device for the page, `castProfile.ts`), waits for a transcode's playlist before loading, and refuses `localhost`, which a Cast device can't reach.
- **Quality is this browser's choice** (`qualityChoice`), changeable for the device from the now-playing bar's settings, which also toggle stream info on the TV. Auto runs `AutoQuality` (`$quality`) on the receiver's health reports: stalls on the original reload at the same position on the ladder, and Shaka adapts from there.
- An on-demand transcode's playlist is the whole title, so the load request's `currentTime` is the resume point minus the stream's offset, as for a file.
- `flutter/lib/features/cast/` speaks CASTV2 itself, since Google's sender SDK is closed source and mobile-only (details in `flutter/AGENTS.md`). It sends the same `LOAD`, `customData`, `capabilities`, `stats`, and `notice`, so the receiver can't tell the senders apart.
