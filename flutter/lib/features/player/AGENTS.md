# Player

`features/player/` plays media through media_kit (libmpv): the full player, the mini player, version choice, streaming quality and picture-in-picture. iOS draws its picture through [`packages/noflex_video_ios`](../../../packages/noflex_video_ios/AGENTS.md).

- **media_kit, not fvp**: fvp's MDK is a closed-source binary, which can't meet AGPL's corresponding-source requirement.
- `pubspec.yaml` overrides every media_kit package to a commit on `main`: media_kit is in limited maintenance, and its last release lacks a year of fixes.

## Mini player

- **`PlaybackService.player` owns the `PlayerController`.** It's created with the first title and disposed in `closed()`, after the frame that drops its last `Video`, since disposing first pulls the texture out from under it. `PlayerScreen` and `MiniPlayer` only draw it, so minimizing and expanding never reopen the stream.
- Leaving the full player (back, its arrow, Escape, or pulling the upright page down by its picture) goes through `leave()`: `minimize()` while `keepMini` is on ("Keep playing in a mini player", per device, in the player's Settings sheet), `close()` otherwise. Minimizing pops the route; expanding pushes a new one.
- Outside the shell (offline, onboarding) leaving closes, and playback ends if the shell goes away under it.
- `minimized` turns false only once the expanding route covers the shell, so the `PlayerPicture` `Hero` has both ends. Read `covering`, not `current != null`, for "the full player is over everything".
- The mini player is a floating card in `AppShell`'s content layer: above a phone's bottom navigation and clear of the keyboard, or beside the navigation and above the remote's bar on wider windows. It starts in the bottom right and stays wherever it's let go (`placeMini`), saved per device, held by its nearest corner and its inset from that corner's edges, so a smaller window keeps it near the same edges; within 24dp of an edge it sits against it. Thrown past a side or the bottom, it slides off and closes (`flungAway`). Its buttons are play or pause at the top left and close at the top right, as on the web; a tap anywhere else expands it (on touch, once a first tap has shown the buttons).
- Touch resizes it as Android's picture-in-picture window does: pinch, or double-tap between its starting size and the largest that fits. A mouse gets a grip on the inner corner. A phone's card (`miniCompactWidth`, 160dp up to the room it has) is sized apart from a wider window's (240–720dp, at most 60% of the window), so unfolding doesn't carry one size to the other (`mini_geometry.dart`).
- The scale gesture doesn't report a pinch's last finger lifting if it didn't move after the first lifted, so the card counts fingers itself and settles in a microtask after the gesture ends.
- While minimized nothing has focus or keys, and the next-episode countdown doesn't run; the next episode still follows the end.
- A new title while one plays ends that one first (`PlayerController.handOver`), then shows full.

## Orientation

- **A phone held upright gets a page, not a picture** (`_Upright` in `player_screen.dart`): the picture across the top with its own controls, the scrubber under it, and the title's details below, then tabs that stick to the top once scrolled to: Episodes (an episode's season), Chapters (or Scenes, from `stops.dart`, as `chapterStops` in `lib/ts/player.ts`), Cast (an episode's own, then its show's) and More like this (`moreLikeThis`). `NowPlaying` loads them, one per title; the chosen tab carries over to the next episode. A title opened from there leaves the player as its back button does (`openWork` calls `leave()`): to the mini player, unless the viewer turned that off. Dragging the picture down pulls the page with it (`_UprightState._pull`), with the route's overlay entry made see-through meanwhile so the app shows above; let go past 22% of the screen, or thrown, it leaves. It's decided by size (narrower than 600 and taller than wide), like every layout, and the system's bars stay; anything else is the full-screen picture, immersive.
- **The player turns with the device**: auto-rotate, or Android's rotate button when it's off. `heldOrientation` is the viewer's rotation lock and holds whichever way the player is turned.
- The fullscreen buttons `turn` the player against the device. On Android `DeviceTurn` (`MainActivity`'s `DeviceTurn.kt`, an `OrientationEventListener`) lets the turn go once the phone is physically held that way with auto-rotate on, so rotating carries on from there. Elsewhere, or with auto-rotate off, the turn stays until turned back.
- Leaving the full player gives the app its rotation back (`leaveFullscreen`); expanding applies the hold again.

## Controller

`PlayerController` is one state machine around one libmpv player. The pieces below keep it testable and keep its state from leaking between streams.

- **It reaches libmpv only through `PlayerEngine`** (`player_engine.dart`): media_kit's player, mpv properties, the picture and the wakelock. `test/player_controller_test.dart` stands a fake in, with fakes of `PlaybackService` and friends in `getIt`. Anything new the controller asks of media_kit goes on the interface.
- **Every new `ActivePlayback` opens, even at the same address.** `PlaybackService` replaces `current` whole for a new title, session or form of a file, and nothing else writes it.
- **What belongs to one stream lives on its `_Opened`** (whole-title playlist, ready file's HLS form, ladder, tracks applied, finished), so a new stream starts clean by construction. An `_open` that's been overtaken sees it isn't `_opened` any more and stops.
- **Nothing replaces a finished stream or a closing player** (`_replaceable`): a debounced restart or a quality tick landing after a hand-over or close would start a session nobody stops. Quality moves go one at a time through `_switch` (`_Phase.switching`).
- **Watch rooms are `WatchRoomSync`** (`watch_room_sync.dart`): the host sends its play, pause and seeks; a guest follows the room's events, resyncs every 30 s, and seeks once it's drifted 2 s. One per room, kept across restarts, so its sequence numbers carry over.

## Decoders and version choice

- libmpv tries the platform's hardware decoder first and falls back to software by itself.
- **Measure, don't assume.** `DecoderProbeService` plays black-frame clips (`assets/decoder-probes/`, from `tool/make_decoder_probes.sh`) through a hidden libmpv with `vo=null` and `hwdec=auto-copy`, and reads `hwdec-current`: one code path on every platform, no native code. Results are cached per app version and OS version.
- **Software is timed, not guessed.** The probe decodes `av1-speed-2160-10` (4K 10-bit AV1 with a film's detail and grain; black frames decode for free) with `hwdec=no` and `untimed`, and `softwareCeilingFrom` places every size from that rate, since dav1d's work grows with the picture. A size needs `softwareFps` (1.5× a 24 fps film). A Snapdragon 8+ Gen 1 manages 4K at about 52 fps.
- If real playback lands in software where the probe said hardware, `PlayerController` corrects the profile.
- `rankVersions` (`decoders.dart`) orders one part's versions: hardware, then the most picture the display can show, then SDR over HDR that must be tone-mapped, then the cheaper file.
- **`pickEdition` never chooses a cut for the viewer.** It opens the first edition in the server's order with anything on disk, at its best version: a Director's Cut can run far longer than the theatrical, so how well it decodes never decides. A Cast device's version is ranked by the server for the receiver's capabilities (`mediaFiles(bestFor:)`).
- Editions are different cuts, so ties between them keep the server's order. Once the viewer picks an edition or version, the pick stands.
- `buildCapabilities` (`capabilities.dart`) reports the better of hardware and the software ceiling for each codec, and only audio this libmpv build decodes (`decoder-list`; Windows has no TrueHD). Dolby Vision without a compatible base layer is left out.

## Streams and seeking

- **The home server's media takes its local route when there is one** (`LocalRoute`, `services/local_route.dart`): the first of `serverInfo.localUrls` that answers `serverInfo { id }` with the home server's id, found after bootstrap and on every `NetworkService.changes`. Only `PlaybackService` resolves through it. GraphQL, credentials and downloads stay on the origin, as `background_downloader` keeps a task's URL after leaving home.
- Server-encoded streams wait for their playlist before `open` (`_awaitPlaylist`). libmpv gives up on the first failed fetch, media_kit's network timeout is 5 s, and the server holds a playlist request up to 10 s before answering 404, so a live channel or slow encoder would otherwise never start.
- Non-live transcodes set `network-timeout` to 50 s (`_segmentPatience`), as the server holds a segment request up to 45 s while it encodes it. Everything else keeps 5 s.
- **A video transcode is on demand** (whole-title playlist, see [`noflex-transcoder`](../../../../backend/crates/noflex-transcoder/AGENTS.md#on-demand-transcoding)): `startPositionMs` is `0`, the player opens at the resume point, and every seek is native (`_Opened.wholeTitle`, from the `#EXT-X-ENDLIST` that `_awaitPlaylist` reads). A copied-video stream (remux, or audio alone) is linear from its offset, and a seek past the buffer opens a new session.
- Every platform's libmpv seeks fragmented-MP4 HLS (FFmpeg 9 from libmpv-builds, or 8 on iOS), so a ready version plays from its HLS form and a whole-title transcode is fMP4 everywhere. The FFmpeg 6.0 in media_kit's Android libmpv didn't: its HLS demuxer kept the mp4 fragments it had parsed across a seek, so a seek read to the end or landed seconds late, and Android asked for MPEG-TS and opened ready files whole to seek.
- Don't play a ready version's whole file (`fileUrl`): it has no index, so opening it walks every fragment (21 s to start a 30-minute film at 50 ms round trip, against 1 s on HLS). A global `sidx` doesn't help, and `use_mfra_for` ends playback a couple of seconds after a seek.
- libmpv reports a lost stream as it does a finished film, and may jump to the last frame on the way. `playback_position.dart` tells them apart, so a server going away mid-film shows an error with Try again rather than marking the title watched.
- Live sets `force-seekable=no`: libmpv seeks to attach its video output once playing, and a live stream that claims to be seekable never recovers from that.

## Quality

- **Quality starts where the viewer's `playbackPreferences.quality` says** (`startingChoice`: Original only when they asked for it) until the viewer picks, in the player's Quality sheet or You → On this device → Streaming quality: one value per device (`noflex.quality`, `encodeChoice`). A pinned step sends its `bitrateBps` as `maxBitrateBps`. The sheet offers the first session's `qualities`, since later sessions are asked with a limit.
- `quality.dart` ports `lib/ts/quality.ts`, and `test/quality_test.dart` mirrors the TV's tests of it: change a threshold (`Auto`) in both.
- Auto asks for `adaptive` sessions. On the original, stalls (`AutoQuality.struggling`) reopen the session at the same place on the ladder, capped below the original's bitrate. After three minutes there, once the estimate has held 1.5× the original's bitrate for a minute, it goes back. Both moves toast.
- **libmpv doesn't adapt along a ladder.** FFmpeg's HLS demuxer plays whichever variant it's given, and given a master it fetches the first segment of every variant to probe them. So the app reads an adaptive master itself (`parseMaster`) and opens one variant's playlist, and `LadderSteps` (`ladder.dart`) moves: down on the stalls that would leave the original, up once a better variant has fit the estimate for 20 s after 45 s on one. Each move reopens that variant at the same place, a short wait where hls.js or ExoPlayer would switch seamlessly.
- **The bandwidth estimate is `demuxer-cache-state`'s `raw-input-rate`, read only while the buffer fills**: not `idle`, and `fw-bytes` above zero and under 90% of the 64 MB buffer. A full buffer reads as fast as it plays, and an empty one is the server starting. `PlaybackService.measuredBps` carries it to the next play's first variant.

## Tracks and picture-in-picture

- In-file audio and subtitle tracks switch in libmpv. Only a transcode needs the server: `audioStream`, or `burnSubtitle` for a track it can't deliver as text. libass draws subtitles into the picture.
- Picture-in-picture is Android's (`services/pip_service.dart`, `MainActivity.kt`) and iOS's (`noflex_video_ios`). Leaving the app while something plays enters it. `PlaybackService` keeps its buttons (back 10 s, play or pause, forward 10 s, whatever the viewer's Skip by, as their icons say 10; none for a guest, no seeking live) current through `PipService.update`, and both platforms send the same `PipAction`s back.
- On Android the window grows out of the picture: `PlayerPicture` reports its box as it's painted, and `MainActivity` fits the window's exact shape into it for `setSourceRectHint`. Android animates only from a hint bigger than the window it opens (108dp on the short side, or 23% of the screen's) and otherwise shrinks the whole app with its icon, so a mini player's picture is widened around itself to that size. Hints are ignored while in the window.
- Android's window shows the whole app, so with the mini player up `PipPicture` (laid over everything from `MaterialApp.builder`) fills it. `PipService.showsIn` decides, and also counts a window under 60% of the screen's short side as the small one, because Android can lay the app out at the window's size a frame before it reports the mode. `onUserLeaveHint` doesn't arrive before auto-entry, so there's no earlier signal. `showsIn` is always false on iOS, whose window is the system's.
- Closing Android's window pauses (a guest leaves the room's playback), as it stops the activity before leaving the mode. Opening it back up lands in the full player.
- An HDR picture on Android forces `mediacodec-copy`, because SurfaceTexture's conversion doesn't know PQ or HLG. `hdrPicture` is the picture delivered: an HDR master the server tone-maps arrives SDR.
