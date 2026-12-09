# Music

`features/music/` plays music: the listener's play queues, kept on the server, through a libmpv engine of its own; the Music destination's pages; the docked bar and Now playing; and Settings → Playback → Music. The design is DESIGN.md's [Music](../../../../DESIGN.md#music).

## Queue

- **The server owns the queue** (`createPlayQueue`, `playQueueAdd` … `playQueueSetRepeat`); `MusicService` never reorders, shuffles or repeats on the device. It follows the queue's head over the `playQueue` subscription and reads the items again only when `version` moves, since every `playQueuePosition` pushes too.
- **This device owns where it is**: `MusicService.currentItemId` leads the server's `currentItemId`, and is told back with `playQueuePosition` on every move and every `reportEvery`.
- Progress is `reportProgress` on the track's work, as for any title: `PLAYING` on the beat, `PAUSED`, and `STOPPED` as a track ends or is skipped. Plays and scrobbles come from those.
- `PlaybackService.playWork` hands a track, album or artist to `MusicService.playWork`; cards and menus call `playWork` as for anything else.

## Engine

- **`MusicService` reaches libmpv only through `MusicEngine`** (`engine/music_engine.dart`), so `test/music_service_test.dart` stands a fake in. The engine knows the track playing and the one after, nothing more of the queue.
- `MpvMusicEngine` is two media_kit players without a picture. It drives mpv with `loadfile` and observes properties itself: media_kit's state streams assume it owns the playlist.
- **Never await an mpv command or property inside an `observeProperty` callback**: media_kit completes them from the event loop running the callback, so the player stops sending events (time-pos freezes, a sweet fade never starts).
- **Each track's filters are its per-file `af`** (`filterChain` in `engine/audio_chain.dart`), so leveling switches on the sample at a gapless join. Live changes (equalizer bands, a fade-out moved into place) go through `af-command`; a seek rebuilds mpv's filters from the string, so the deck sends them again after each.
- **A gapless or plain join is the next `loadfile append`** in the playing deck; a sweet fade loads the incoming track paused on the other deck and starts it at `outgoingEndMs - overlapMs`. The server's `musicTransition` decides which; the client only executes it.
- afade reads a duration of 0 as a second: a fade of nothing is left out of the chain, never written as `d=0`.
- **AAC is asked for bare (ADTS), never in M4A**: mpv drops an extra 1024 samples from an M4A's edit list. `gaplessTrim` cuts bare AAC's priming and padding from the session's counts; mpv trims FLAC, Ogg, MP3 and ALAC itself.
- Bit-perfect and exclusive output allow one player only, so they join tracks gaplessly and never fade. Bit-perfect also drops every filter and asks for `ORIGINAL`.
- Android's bit-perfect is the platform's USB mixer mode (`engine/usb_bit_perfect.dart`, `UsbAudio.kt`): the preferred mixer attributes must match the stream, so they're set again whenever the track's rate changes. iOS has none.

## Sources

- **Every playback URL comes from `TrackSources`** (`track_sources.dart`). Downloads stand in front of it; nothing else opens a track's file.
- The current track and the next two have sessions open, so the server's encodes are under way; their bytes are copied to the device as they come and stand in for the URL once whole.
