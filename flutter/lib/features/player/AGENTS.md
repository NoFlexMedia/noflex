# Player

`features/player/` plays media through media_kit (libmpv): the full player, the mini player, version choice, streaming quality and picture-in-picture. iOS draws its picture through [`packages/noflex_video_ios`](../../../packages/noflex_video_ios/AGENTS.md). The design is in [`DESIGN.md`](../../../../DESIGN.md#the-player).

- **media_kit, not fvp**: fvp's MDK is a closed-source binary, which can't meet AGPL's corresponding-source requirement.

## Mini player

- **`PlaybackService.player` owns the `PlayerController`**, from the first title until `closed()`. `PlayerScreen` and `MiniPlayer` only draw it, so minimizing and expanding never reopen the stream.
- Leaving the full player goes through `leave()`: to the mini player while `keepMini` is on and the shell is up, `close()` otherwise.
- Read `covering`, not `current != null`, for "the full player is over everything": `minimized` stays true until the expanding route covers the shell, so the picture's `Hero` has both ends.
- Placing, sizing and flinging the card live in `mini_geometry.dart`, tested without a window.

## Orientation

- The upright phone page is `_Upright` in `player_screen.dart`, chosen by size (narrower than 600 and taller than wide), never by device.
- `heldOrientation` is the viewer's rotation lock. On Android the fullscreen buttons' turn lets go once the phone is held that way (`DeviceTurn`), so auto-rotate carries on.
- Leaving the full player gives the app its rotation back (`leaveFullscreen`); expanding applies the hold again.

## Controller

`PlayerController` is one state machine around one libmpv player.

- **It reaches libmpv only through `PlayerEngine`** (`player_engine.dart`), so `test/player_controller_test.dart` can stand a fake in. Anything new the controller asks of media_kit goes on the interface.
- **Every new `ActivePlayback` opens, even at the same address.** `PlaybackService` replaces `current` whole for a new title, session or form of a file, and nothing else writes it.
- **What belongs to one stream lives on its `_Opened`**, so a new stream starts clean. Anything that could start a session checks `_replaceable` first, and quality moves go one at a time through `_switch`.
- Watch rooms are `WatchRoomSync` (`watch_room_sync.dart`): the host sends its play, pause and seeks; a guest follows.

## Decoders and version choice

- **Measure, don't assume.** `DecoderProbeService` plays clips from `assets/decoder-probes/` (`tool/make_decoder_probes.sh`) through a hidden libmpv to learn what decodes in hardware, and times software on a 4K AV1 clip. Results are cached per app and OS version.
- `rankVersions` (`decoders.dart`) orders one part's versions; `buildCapabilities` (`capabilities.dart`) tells the server what keeps up.
- **`pickEdition` never chooses a cut for the viewer**: the first edition in the server's order with anything on disk, at its best version. Once the viewer picks an edition or version, the pick stands.

## Streams and seeking

- **The home server's media takes its local route when there is one** (`LocalRoute`, `services/local_route.dart`). Only `PlaybackService` resolves through it; GraphQL, credentials and downloads stay on the origin.
- **A video transcode is on demand** (see [`noflex-transcoder`](../../../../backend/crates/noflex-transcoder/AGENTS.md#on-demand-transcoding)): the player opens it at the resume point and every seek is native. A copied-video stream is linear from its offset, and a seek past the buffer opens a new session.
- Never play a ready version's `fileUrl`: it has no index, so opening it walks every fragment (21 s to start a 30-minute film at 50 ms round trip, against 1 s on HLS). A global `sidx` doesn't help, and `use_mfra_for` ends playback soon after a seek.

## Quality

- The viewer's choice is one value per device (`noflex.quality`); `startingChoice` decides until they pick.
- `quality.dart` ports `lib/ts/quality.ts`, and `test/quality_test.dart` mirrors the TV's tests of it: change a threshold in both.
- **libmpv doesn't adapt along a ladder.** The app reads an adaptive master itself (`parseMaster`), opens one variant, and `LadderSteps` (`ladder.dart`) decides when to reopen another at the same place.

## Tracks and picture-in-picture

- In-file audio and subtitle tracks switch in libmpv. Only a transcode needs the server: `audioStream`, or `burnSubtitle` for a track it can't send as text.
- **A subtitle shift is libmpv's `sub-delay`**, whatever drew the track; only a burned-in one restarts the session. The server keeps the viewer's shifts (`setSubtitleOffset`, to the file's own server), a download keeps its own in the manifest, and a watch room never hears of them.
- **Dialogue boost is libmpv's `af`** (`dialogue_boost.dart`, the server's chain), and never on a session the server already boosts (`SessionInfo.dialogueBoost`). Once libmpv refuses the filters, `PlaybackService.boostOnServer` asks the server for every session after, as Cast always does.
- Picture-in-picture is Android's (`services/pip_service.dart`, `MainActivity.kt`) and iOS's (`noflex_video_ios`); both send the same `PipAction`s back through `PipService`.
