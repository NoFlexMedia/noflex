# noflex-transcoder

The ffmpeg subprocess manager: playback decisions, HLS planning, hardware detection, and the argv for every transcode. The server's session routes and quality ladder are in [`../noflex-server/AGENTS.md`](../noflex-server/AGENTS.md#streaming-sessions).

## On-demand transcoding

- **A video encode with a known length is on demand** (`src/segmented.rs`). Its media playlists are whole VOD playlists on a 4 s grid from the start, and a segment is encoded when a player asks for it: a run of ffmpeg starts there, and a request within `AHEAD` segments of a run waits for it. So `startPositionMs` is `0` and the player seeks itself. A copied video stream and live TV stay linear: one ffmpeg from the offset, its own growing playlist.
- **Runs splice because they agree**: timestamps are source time plus `PTS_PAD_SECS` (`-output_ts_offset`, `-use_editlist 0`, `frag_discont`), which gives every run the same init segment. Audio is encoded in runs (`audio_for_runs`), as copied audio ignores the input seek, and `-copyts` misplaces streams of a source that doesn't start at zero.
- A session's files are `v<n>.m3u8`, `v<n>_init.mp4` and `v<n>_<index>.m4s`. ffmpeg's own `v<n>_run.m3u8` is how a run says what it finished, and is never served. A variant nobody asks for in `SWITCH_IDLE` (12 s) stops encoding, a session in `PAUSED_IDLE` (2 min), and the server drops one untouched for `ON_DEMAND_IDLE` (30 min) with its files.

## Subtitles

- **Image subtitles burn in by overlay, read from a second opening of the file** (`SubtitleBurnSource::EmbeddedImage`), as the `subtitles` filter draws only text. Read from the video's own input, ffmpeg's sub2video replays the picture at each video packet's pts, so with B-frames cues show late and a PGS clear is dropped. `real_ffmpeg_burns_in_image_subtitles` covers both, and a run started mid-cue.

## Hardware

- **Decode on the GPU only what it proved at startup** (`src/hwdecode.rs`): ffmpeg falls back to the CPU quietly for most codecs but fails outright for AV1, and a decode that falls back hands `hwdownload` frames it refuses, which is how the probe tells. Its clips are 640x360, as Intel's driver crashes on 10-bit AV1 at 256x144.
- **A VAAPI encode keeps the picture on VAAPI surfaces** (`on_vaapi_surfaces`): `format=…|vaapi,hwupload` passes GPU-decoded frames through and uploads CPU-decoded ones, then `scale_vaapi` and a `VaapiTonemap`. Don't use libplacebo: VAAPI–Vulkan interop loses the device on Intel Arc, and copying frames to Vulkan runs below real time for 4K.
- **HDR on VAAPI surfaces is tone-mapped by OpenCL, not the driver** (`VaapiTonemap::OpenCl`, `hwmap` to OpenCL and back): Intel's `tonemap_vaapi` has a fixed curve that crushes shadows. `tonemap_opencl` takes the configured curve, but measures the peak from the frame before, so a run's first frame alone differs. It needs an OpenCL runtime that shares VAAPI surfaces (Intel's compute runtime); `hwdetect::vaapi_tonemap` falls back to `tonemap_vaapi` without one.
- **A run that fails while leaning on the GPU runs again on the CPU** (`fall_back_to_cpu`): `tonemap_vaapi` refuses HDR10 without mastering metadata, which a probe can't see when it's only in the stream, as with Dolby Vision 8.1.
- **One ffmpeg everywhere:** the dev shell, the Nix package and every bundle run the ffmpeg-builds release `packaging/ffmpeg/prebuilt.lock` pins, so tests see what ships, SVT-AV1 included. An encoder or filter the transcoder starts using goes into `packaging/ffmpeg/ffmpeg.toml`'s lists and into ffmpeg-builds' own ([`packaging/AGENTS.md`](../../../packaging/AGENTS.md#ffmpeg)).
