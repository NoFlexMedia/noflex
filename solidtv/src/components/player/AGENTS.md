# Player

`components/player/` is the playback transport: `Player.tsx` over a `VideoPlayer` (`lib/player/types.ts`), implemented by `lib/player/html.ts` on the web hosts and `hosts/nativescript/app/avplayer.ts` on Apple's. Timing rules are `web/src/components/Player.svelte`'s.

## Transport

- **Up and Down walk a stack:** the rail (focus on the player itself; Left and Right scrub), the buttons, the chapters. Up off the rail dismisses the overlay. Hiding it moves focus back to the player, or a key would act on buttons nobody can see.
- **Chapters are `chapterStops`:** the file's, or evenly spaced scenes where it has none but trickplay can show them. It comes from `$player`, as on the web.
- Skip intro and the up-next card float outside the overlay, and OK on the player takes them. The countdown starting takes focus off the controls, as its card says OK plays next.
- **Settings groups what isn't reached for mid-film**, as on the web: Quality and Speed (each its own `Sheet`, whose Back returns to Settings), the blurred background and Playback info. Sheets opened from one another pass `returnTo`, so focus ends on the Settings button rather than a row that's gone.
- **The blurred background is art drawn only in the bars** the picture leaves (`bars()`, from the engine's `stats()` size), and over the whole screen until the first frame: anything on the canvas covers the video. The blur is a 32×18 image stretched, as Lightning has no blur.
- Subtitles draw on the canvas (`lib/player/vtt.ts`) on every host: tvOS has no `<track>`, and AVPlayer takes no sidecar without a manifest rewrite. The server burns in image formats.
- Where they sit is `subtitleBottom` (`$player`) for this TV's `captionPlace`, measured from the picture's size (`frame()`), above the controls while they show and inside the action-safe area otherwise.

## Quality and sessions

- **Settings split on who they belong to.** The viewer's `playbackPreferences` follow them to every client; `savePlaybackPrefs` sends only the fields it changes. `lib/settings.ts` is this TV's room and remote.
- **Streaming quality** in Settings is the viewer's `playbackPreferences.quality`: where a TV that hasn't picked starts (`startingChoice`), or a ceiling the server holds on `maxHeight`. HDR off is this TV's, and clears `videoRanges` (`playableHere`).
- **Quality** in the player is this TV's choice, as on the web: where the viewer's preferences start until they pick, then kept in `settings.quality` (`encodeChoice`). A step is its `bitrateBps` as `maxBitrateBps`.
- **Auto asks for `adaptive` sessions** and feeds `AutoQuality` (`$quality`) the engine's `waiting`, `seeking` and `playing`. Stalls on the original reopen the session at the same place on the ladder, below the original's bitrate, and the engine adapts along it; a connection comfortably above the original long enough goes back. Thresholds are `AUTO` in `lib/ts/quality.ts`.
- `qualities` is kept from a title's first session: a later one, asked with a lower limit, offers less.
- **A video encode's playlist is the whole title** (on demand, see [`noflex-transcoder`](../../../../backend/crates/noflex-transcoder/AGENTS.md#on-demand-transcoding)), so its `startPositionMs` is `0`, the engine starts at the resume point itself (`VideoSource.startSeconds`), and every seek is native. Only a linear transcode (copied video) opens a new session for a seek past what it has produced (`TRANSCODE_REACH`).
- **Streams take the local route when there is one** (`findLocalRoute`, after bootstrap): the first of `serverInfo.localUrls` that answers `serverInfo { id }` as the home server. Only `playbackUrl` uses it; GraphQL, images and credentials stay on the origin. A page served over HTTPS skips plain-HTTP routes, which it couldn't fetch.
- **Smart transcode marks** (`Title`, Settings) are the hard signal: "Mark for smart transcoding" is for every device with it on, "Smart transcode for this TV" for this one whatever its setting, and the two are independent. OK on a row in Settings offers Go to this title or Unmark, never unmarks outright. **Ready to play** beneath it is `preparedVersions`, which outlive their marks.
- A TV doesn't download: nothing plays local files, and tvOS has no persistent storage. Smart Downloads is the phone app's.

## Engines

- **Video shows through the canvas:** `clearColor: 0` with the renderer's alpha, premultiplied context. On the web hosts it's a `<video>` under `#app`.
- **Web hosts use hls.js wherever there's MSE**, as the web client does: it retries playlists the transcoder hasn't finished writing, and its `fragLoadPolicy` waits 50 s for a segment, since the server holds a request up to 45 s while it encodes.
- **HDR is reported only where `matchMedia("(dynamic-range: high)")` says so**, or in desktop Chromium, which tone-maps it itself (see [`lib/AGENTS.md`](../../../../lib/AGENTS.md)). Tizen and older webOS don't implement the query, so those TVs get tone-mapped SDR.

Every engine moves along a ladder by itself; what Auto gets from each differs:

| Engine                           | Start                                           | Waits for a segment        | Step and estimate                     | Auto                                               |
| -------------------------------- | ----------------------------------------------- | -------------------------- | ------------------------------------- | -------------------------------------------------- |
| hls.js                           | `startPosition`                                 | 50 s, set                  | `LEVEL_SWITCHED`, `bandwidthEstimate` | Leaves the original and comes back                 |
| native HLS in `<video>` (no MSE) | seek on `loadedmetadata`, after the first fetch | the engine's, not settable | none                                  | Leaves the original, never comes back: no estimate |
| AVPlayer                         | seek once ready, holding play                   | the engine's, not settable | access log, polled                    | Leaves and comes back                              |
