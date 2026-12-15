# noflex-segments

Pure detection of an edition's recap, intro and credits: callers decode media with ffmpeg and store what comes back. `noflex-server/src/segments.rs` (`SegmentWorker`) is the caller. [`README.md`](README.md) records the measurements behind every threshold.

## Detection

- **Thresholds and hashes are set by measurement.** Rerun `examples/evaluate.rs` before changing the audio hash (Chromaprint) or an audio threshold, and `examples/video_credits.rs` before changing a video one.
- Video detection finds credits only, as text on black; it never reads text over a picture.

## Storage and display

- **An edition's segments are rows per source** (`edition_segments`), and `Edition::segments_shown` shows each kind from its most trusted source: manual, chapter, remote (a marker provider's), audio, video.
- **A provider's answer goes through `remote::accept`** before it's stored: it times a release, not this file, so credits and previews from a release more than `RELEASE_TOLERANCE_MS` away are dropped. A source replaces only its own rows (`replace_edition_segments`); chapter segments are read from `chapters_json`, never stored.
- **Marker providers are asked once a title is matched**: `SegmentProviders::fetch` refuses, recording nothing, while `IndexingProgress::stage` is `Some`, and `SegmentFetchWorker` sweeps again after each metadata sweep.
- **`LocalDetection::Fallback` detects only what providers' answers lack**: `SegmentWorker` waits for an answer, then runs the audio pass unless they time intro and credits, and the video pass unless they time credits (a 0–0 remote segment counts). The fetch worker wakes it when answers land. With no marker provider loaded, it detects as `Always` does.
- **A source may have several segments of a kind**, never overlapping. A manual segment from 0 to 0 says the edition has none of its kind, hiding what detection found.
- **Clients decide skip and Up Next with `lib/ts/segments.ts`** (`offerAt`; Flutter ports it). Play completion is the first credits' start.
- **Prints and picture scans are per media file version** (`audio_prints`, `video_scans`, keyed by `media_source_fingerprint`), and detection runs per series from stored prints, so a new episode costs one decode.
