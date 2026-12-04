# noflex-segments

Pure detection of an edition's recap, intro and credits: callers decode media with ffmpeg and store what comes back. `noflex-server/src/segments.rs` (`SegmentWorker`) is the caller, and its rules are here too. [`README.md`](README.md) records the measurements behind every threshold.

## Detection

- **Audio detection is Chromaprint, chosen by measurement** (`src/audio.rs`): Panako, Wang and Haitsma–Kalker started later or ended earlier on real episodes. Don't swap hashes without rerunning `examples/evaluate.rs`.
- `src/align.rs` finds the runs two fingerprints share: exact-frame votes propose diagonals, X-drop over per-frame bit errors finds runs with sharp edges, and `chain` joins runs a re-timed stretch splits. `src/consensus.rs` keeps the stretch most neighbouring episodes share, with median edges, so a recap (shared with one episode) loses to the intro (shared with all).
- **Video detection reads text on black** (`src/video.rs`): keyframes of the last `WINDOW_SHARE` (25%) of a film's or episode's first part, at most `WINDOW_MS` (30 min), with run edges placed on `DENSE_FPS` (4 fps) frames decoded between keyframes, kept only when they close the file. It finds credits only, for films and for episodes audio misses; it never reads text over a picture. Rerun `examples/video_credits.rs` before changing a threshold.
- An intro starting within `EDGE_MS` (3 s) of the file's start starts at 0, and one over `MAX_INTRO_MS` (200 s) isn't one. Credits ending within 3 s of the end run to it; ending earlier, a scene follows.

## Storage and display

- **An edition's segments are rows per source** (`edition_segments`: manual, audio, video), and `Edition::segments_shown` shows each kind from its most trusted source: manual, chapter, audio, video. Chapter titles are read from `chapters_json` on every read, never stored. A source replaces only its own rows (`replace_edition_segments`).
- **A source may have several segments of a kind**, never overlapping: credits a mid-credits scene splits are two. A manual segment from 0 to 0 says the edition has none of its kind, hiding what detection found.
- **Clients decide skip and Up Next with `lib/ts/segments.ts`** (`offerAt`; Flutter ports it): Up Next only once credits or a preview run to the end, so a post-credits scene is never skipped by it. Play completion is the first credits' start.

## The worker

- **Prints are per media file version** (`audio_prints`, keyed by `media_source_fingerprint`): the first part's head and tail, each `WINDOW_MS` (12 min) or `WINDOW_SHARE` (40%) of the runtime, whichever is shorter, so they never overlap. A file with no audio gets empty prints, so it isn't decoded again.
- **Detection runs per series from stored prints**: any new print redetects its series, each episode against the `NEIGHBOURS` (8) nearest in viewing order, another edition of the same episode excluded. A stretch needs 2 neighbours once 3 are compared, which keeps recaps out; edges are the neighbours' median.
- **The picture is searched once per media file version** (`video_scans`, keyed like `audio_prints`), and what's found replaces the edition's video segments. A failed pass backs off its edition for a day without holding up the other pass.
- `detectEditionSegments` forgets the edition's prints and scans and wakes the worker; what it shows stays until detection replaces it.
