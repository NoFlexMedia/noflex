# Player

`components/player/` is the playback transport: `Player.tsx` over a `VideoPlayer` (`lib/player/types.ts`), implemented by `lib/player/html.ts` on the web hosts, `lib/player/exoplayer.ts` on Android and `hosts/nativescript/app/avplayer.ts` on Apple's. Timing rules are `web/src/components/Player.svelte`'s; what every client's player agrees on is in `$player`.

## Quality and sessions

- **Settings split on who they belong to.** The viewer's `playbackPreferences` follow them to every client (`savePlaybackPrefs` sends only the fields it changes); `lib/settings.ts` is this TV's. Streaming quality in Settings is the viewer's starting point and ceiling; the player's Quality is this TV's pick (`settings.quality`), as on the web.
- **Auto asks for `adaptive` sessions** and feeds `AutoQuality` (`$quality`) the engine's `waiting`, `seeking` and `playing`: Auto moves between the original and the ladder, and the engine adapts along it.
- **A video encode's playlist is the whole title** (on demand, see [`noflex-transcoder`](../../../../backend/crates/noflex-transcoder/AGENTS.md#on-demand-transcoding)): `startPositionMs` is `0`, the engine starts at the resume point itself (`VideoSource.startSeconds`), and every seek is native. Only a linear transcode (copied video) opens a new session for a seek past what it has produced (`TRANSCODE_REACH`).
- **Streams take the local route when there is one** (`findLocalRoute`): only `playbackUrl` uses it; GraphQL, images and credentials stay on the origin.
- The two smart transcode marks (for every device, for this TV) are independent; `preparedVersions` outlive their marks.

## Engines

- **HDR is reported only where `matchMedia("(dynamic-range: high)")` says so**, or in desktop Chromium, which tone-maps it itself (see [`lib/AGENTS.md`](../../../../lib/AGENTS.md)). Tizen and older webOS don't implement the query, so those TVs get tone-mapped SDR.
- **An engine must wait for a segment the server is still encoding**, as the server holds that request up to 45 s.

Every engine moves along a ladder by itself; what Auto gets from each differs:

| Engine                           | Start                                           | Waits for a segment        | Step and estimate                     | Auto                                               |
| -------------------------------- | ----------------------------------------------- | -------------------------- | ------------------------------------- | -------------------------------------------------- |
| hls.js (wherever there's MSE)    | `startPosition`                                 | 50 s, set                  | `LEVEL_SWITCHED`, `bandwidthEstimate` | Leaves the original and comes back                 |
| native HLS in `<video>` (no MSE) | seek on `loadedmetadata`, after the first fetch | the engine's, not settable | none                                  | Leaves the original, never comes back: no estimate |
| ExoPlayer (Android)              | `startSeconds` handed to the player             | 60 s read, ~80 s retrying  | `level` events, bandwidth meter       | Leaves and comes back                              |
| AVPlayer                         | seek once ready, holding play                   | the engine's, not settable | access log, polled                    | Leaves and comes back                              |
