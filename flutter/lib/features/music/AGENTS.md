# Music

`features/music/` plays music: the listener's play queues, kept on the server, through a libmpv engine of its own; the Music destination's pages; the docked bar and Now playing; and Settings → Playback → Music. The design is DESIGN.md's [Music](../../../../DESIGN.md#music).

## Queue

- **The server owns the queue** (`createPlayQueue`, `playQueueAdd` … `playQueueSetRepeat`); `MusicService` never reorders, shuffles or repeats on the device. It follows the queue's head over the `playQueue` subscription and reads the items again only when `version` moves, since every `playQueuePosition` pushes too.
- **This device owns where it is**: `MusicService.currentItemId` leads the server's `currentItemId`, and is told back with `playQueuePosition` on every move and every `reportEvery`.
- Progress is `reportProgress` on the track's work, as for any title: `PLAYING` on the beat, `PAUSED`, and `STOPPED` as a track ends or is skipped. Plays and scrobbles come from those.
- `PlaybackService.playWork` hands a track, album or artist to `MusicService.playWork`; cards and menus call `playWork` as for anything else.
- The sleep timer is `music_sleep.dart`, a port of `lib/ts/music/sleep.ts`: change both together. It fades through a gain of its own on top of `volume`, never the listener's setting.
- Stations, Sonic Adventure and Sonic Sage are queue sources (`radioSource`, `adventureSource`, `sageSource`); the server refills a station or an autoplay queue as `playQueuePosition` nears the end, so nothing here adds tracks.
- **A local queue (`PlayQueueState.local`, id `local:…`) is the one exception**: made by `playLocal` when the server can't be reached, it holds every item and its changes are made here; only listens leave it, through the journal.
- **What plays next or before is only `entryAfter` and `entryBefore`** (`music_models.dart`): they pass over an entry that isn't `playsThrough` (gone, or a track the listener hid, by the server's `hidden` or what they changed here), so a hidden track plays only as the current one or when picked in the queue.
- `createPlayQueue`'s builder refuses a request without `shuffle`, `repeat` and `autoplay`: set all three.

## Engine

- **`MusicService` reaches libmpv only through `MusicEngine`** (`engine/music_engine.dart`), so `test/music_service_test.dart` stands a fake in. The engine knows the track playing and the one after, nothing more of the queue.
- `MpvMusicEngine` is two media_kit players without a picture. It drives mpv with `loadfile` and observes properties itself: media_kit's state streams assume it owns the playlist.
- **Never await an mpv command or property inside an `observeProperty` callback**: media_kit completes them from the event loop running the callback, so the player stops sending events (time-pos freezes, a sweet fade never starts).
- **Each track's filters are its per-file `af`** (`filterChain` in `engine/audio_chain.dart`), so leveling switches on the sample at a gapless join. Live changes (equalizer bands, a fade-out moved into place) go through `af-command`; a seek rebuilds mpv's filters from the string, so the deck sends them again after each.
- **mpv refuses an `af-command` until it has built the file's filters, and media_kit only logs the refusal**: a file reports a position only once they exist, so `LiveFadeOut` sends a fade moved before then again at the first one.
- A stream mpv can't seek in (a session still encoding) opens at its top whatever `start=` says; the incoming deck of a sweet fade then starts that much earlier (`startShortfallSec`).
- **A gapless or plain join is the next `loadfile append`** in the playing deck; a sweet fade loads the incoming track paused on the other deck and starts it at `outgoingEndMs - overlapMs`. The server's `musicTransition` decides which; the client only executes it.
- afade reads a duration of 0 as a second: a fade of nothing is left out of the chain, never written as `d=0`.
- **AAC is asked for bare (ADTS), never in M4A**: mpv drops an extra 1024 samples from an M4A's edit list. `gaplessTrim` cuts bare AAC's priming and padding from the session's counts; mpv trims FLAC, Ogg, MP3 and ALAC itself.
- Bit-perfect and exclusive output allow one player only, so they join tracks gaplessly and never fade. Bit-perfect also drops every filter and asks for `ORIGINAL`.
- Android's bit-perfect is the platform's USB mixer mode (`engine/usb_bit_perfect.dart`, `UsbAudio.kt`): the preferred mixer attributes must match the stream, so they're set again whenever the track's rate changes. iOS has none.

## Sources

- **Every playback URL comes from `TrackSources`** (`track_sources.dart`). `OfflineTrackSources` (`offline/music_offline.dart`) answers from a download, then the cache, then the server; nothing else opens a track's file.
- The current track and the next two have sessions open, so the server's encodes are under way; their bytes are copied to the device as they come and stand in for the URL once whole.

## Art and motion

- **Draw a track's art through `MusicArt`**: tracks carry no images, so it shows the album's cover from `AlbumCovers` (`album_covers.dart`); `Artwork` on a track draws the placeholder.
- Music's motion (the bar-to-Now-playing hero, the art wash, the playing bars on cards, skeletons) is `ui/music_motion.dart`; `test/music_motion_test.dart` fails on a spinner standing in for a page load, or on a music view that animates without checking `MediaQuery.disableAnimationsOf`.

## Waveform

- **Ask for `waveform` only for the track playing and a track being downloaded** (`TrackWaveforms`, `askWaveform` in `waveform.dart`): the server decodes every file it's asked about and hasn't read, so it never goes in `TrackMedia`, a fragment or a list.
- The first ask of an unread file returns null and starts the read; it's asked once more after `waveformReadTime`, then the bar stays plain.

## Offline

`offline/` keeps music on the device (`MusicOffline`), PlexAmp's way.

- **Kept tracks are ordinary downloads**: `DownloadsService` transfers them (`keepFile`), honours Wi-Fi only, and is the sole writer of the manifest. Music's side lives in it as `MusicManifest` (`OfflineStore.music`), changed only through `DownloadsService.editMusic`.
- **A source's tracks are what the server's queue of it holds**: `_tracksOf` makes a queue, reads it whole and deletes it. Refresh (`planRefresh`) runs on start, as the server comes back and every `refreshEvery`; a station is kept as heard and never refreshed.
- **A kept track stores its session's `audio` delivery, loudness and neighbours' sweet fades**, so `preparedFrom` plays it exactly as streaming does. Original comes through `deviceDownload` when the route is `DIRECT`; anything else only exists as the session's file.
- Played sessions' whole copies go to `MusicCache` (per account, least recently played out first past `MusicPrefs.cacheBytes`).
- **Reports go through `MusicOffline.report`**: while anything waits or the server is away, they join the journal (`appendToJournal`), which `replayJournal` sends in order, each listen PLAYING to STOPPED with a gap after it, as the server counts a listen again only when it began after the last ended.
- With the server away, a station's source falls back to `offlineRadio` (`music_manifest.dart`), made from the downloads and titled so it never passes for the server's.
- `MusicOffline.online` is what Music branches on; it probes the server whenever the subscription socket drops, since `SessionService.reachable` only changes as a session starts.

## Android Auto

`car/` is Music for Android Auto, through audio_service's media browser (`AppMediaSession.library`, `services/media_session.dart`).

- **The session starts with the app on Android** (`AppMediaSession.start` in `main.dart`), not at the first play: Android Auto starts the app through the service with nothing on screen, and audio_service holds every browse call until Dart configures it.
- **Ids are `CarId`s** (`car_items.dart`), `kind:arg:arg`; the tree, the tabs (at most four), the extras that lay lists out and what a spoken "play …" picks are pure there, so `test/car_items_test.dart` holds them. `CarLibrary` (`car_library.dart`) fills them.
- **Everything plays as a tap in the app does**: a server queue through `MusicService.playSource` or `resumeQueue`; with the server away (`MusicOffline.online`) the tree is the downloads, played with `playLocal`. The library's `shape` changes as the server comes and goes, and every subscribed list is told to read again.
- **The car reads pictures only as `content://` URIs**: `carArtUri` wraps an image's URL (with its media token) for `CarArtProvider.kt`, which fetches it into the cache and serves only Android Auto's and Android Automotive's media hosts (and the shell, in a debug build).
- A description shows `displaySubtitle` only beside a `displayTitle`, so `carFolder` and `carPlayable` set both.
- Verified against a MediaBrowser client, never the Desktop Head Unit: the emulator images' Android Auto is a Play Store stub that needs a Google account to update.
