# noflex-segments

Finds an edition's recap, intro and credits. Pure: callers decode media with ffmpeg and store what comes back.

- `audio` — `AudioPrint`, Chromaprint's algorithm 2 over a window of 11.025 kHz mono, and the runs two windows share.
- `align` — the runs two dense fingerprints share: exact-frame votes propose diagonals, X-drop over per-frame bit errors finds runs with unblurred edges, `chain` joins runs a re-timed stretch splits.
- `consensus` — the stretch most neighbouring episodes share, with median edges, so a recap (shared with one episode) loses to the intro (shared with all).
- `detect` — intros from head windows, credits from tail windows, in milliseconds into the file.
- `video` — credits from the picture: text on black in the keyframes of a file's last 25% (at most 30 minutes), edges placed on frames decoded densely between keyframes, and kept only if they close the file.

## Measured

`cargo run --release -p noflex-segments --example evaluate -- [--credits] labels.tsv` decodes the head (or tail) of each listed episode, detects each one's segment from all the others through `detect`, and scores the edges against labels: `path<TAB>start<TAB>end` in seconds into the file (`-12.5` counts back from the end, `end` is the end), or `path<TAB>-` for none.

Person of Interest season 1 through `detect`, 2026-11-14: intros 0 missed, 0 false, start exact, end 0.27–0.83 s early (Chromaprint frames are 124 ms; a decode starting a few samples differently moves an edge a frame or two). Credits 1 missed (the pilot's music is its own), start 0.6–1.8 s late.

## Credits in the picture

`cargo run --release -p noflex-segments --example video_credits -- [-v] labels.tsv` runs `video` as the server does, one labelled run of credits per line (`path<TAB>start<TAB>end`, several for credits a scene splits, `path<TAB>-` for none), and scores each edge.

A crawl or an end card is thin, sharp strokes on black. What tells it from a dark scene is edges per lit pixel: almost every pixel of a glyph sits on a sharp step, where light in a scene falls on surfaces with soft edges. Measured on 480×270 greyscale keyframes, as a share of the picture inside any letterbox:

| Frames | Lit | Edges per lit pixel |
| --- | --- | --- |
| End cards (Person of Interest) | 0.01–0.05 | 1.1–1.3 |
| Crawl (Spider-Man: Far From Home, HDR10) | 0.005–0.17 | 0.4–0.6 |
| Vanity logos on black | 0.01–0.10 | 0.3–0.7 |
| Scenes lit under 0.2, last 12 minutes of seven episodes | 0.03–0.2 | most under 0.23; nine lone frames of screens 0.26–0.87 |

So text is lit at most 0.2 with at least 0.25 edges per lit pixel, and black is lit at most 0.003. The lone dark screens that pass are what the run rules are for: credits run to within 20 s of the end, and each run before the last is at least 15 s with no more than 5 minutes of scene after it.

Keyframes alone put an edge anywhere in a GOP: Person of Interest's run up to 20 s apart, and the first keyframe of one episode's run was a dark screen 10 s before its credits. Each run's start is placed on 4 fps frames from the picture keyframe before it to its second keyframe, at the last turn into credits, and its end from its last keyframe to the picture after it, at the last turn out, so a logo animating in at the end of a crawl doesn't end it.

### Person of Interest season 1 and Spider-Man: Far From Home (2026-11-21)

Labels are the frame the picture goes black, from per-frame luma. Seven episodes, one of them (e04) a file cut off 5 minutes before its end, and a 4K AV1 HDR10 film whose crawl is split from its closing cards by a post-credits scene.

| File | Found | Start | End |
| --- | --- | --- | --- |
| e01 (the pilot, which audio misses) | 43:31.5 to the end | −0.10 | exact |
| e02 (fades out over 1.6 s) | 43:23.1 to the end | −0.57, inside the fade | exact |
| e03, e11, e12, e23 | to the end | −0.08 to +0.10 | exact |
| e04 (cut off) | nothing | | |
| Spider-Man, crawl | 1:59:22.4–2:07:16.8 | +0.09 | exact, at the post-credits scene |
| Spider-Man, closing cards | 2:08:55.4 to the end | −0.01 | exact |

Under 4 s a file: keyframes of the window and 6–40 s of dense frames, where decoding every frame of a 4K AV1 window costs 68 CPU-seconds a minute.

Not found: Spider-Man's designed credits over artwork (about 1:55:30–1:57:30, before the mid-credits scene) aren't text on black, and nothing here reads text over a picture. Credits over a show's last scene are audio's to find.

## Choosing an audio fingerprint

Measured at `bf5878c`, where `evaluate` ran every hash through the same consensus; the landmark hashes left with `audiofp` after it.

### Person of Interest, season 1 (2026-11-14)

AV1 with 5.1 Opus, untitled chapters. Every episode but the pilot opens on the same title sequence, 0:00–0:51.1 counting the 2 s of black and silence before it, with its narration re-timed by up to 1.7 s from episode to episode; every episode ends on ~24 s of credits on black and three logos. Labels come from subtitles and frame luminance. Seven episodes (e01–e04, e11, e12, e23), each compared with the other six.

Intro, edge error in seconds (the pilot has none, and no hash claimed one):

| Hash | Start | End | Fingerprint, 12 min |
| --- | --- | --- | --- |
| Chromaprint (`rusty-chromaprint`) | 0.00 | −0.09 to −0.71 | 23 KB |
| Panako (`audiofp`) | +2.06 to +4.02 | −0.19 to −0.60, and −4.22 | ~600 KB |
| Wang (`audiofp`) | +2.06 to +3.92 | −0.30 to −4.64 | ~650 KB |
| Haitsma–Kalker (`audiofp`) | found 0:06–0:25 of the sequence between two episodes, before consensus | | 225 KB |

Credits start, five episodes (the pilot's music is its own, so every hash misses it; that's the visual detector's case):

| Hash | Start |
| --- | --- |
| Chromaprint | +0.62 to +1.75 |
| Panako | +2.71 to +3.94 |
| Wang | +2.71 to +3.94 |

What the numbers come from:

- **Haitsma–Kalker loses on mixes.** Its bits are signs of band-energy differences, so narration over an identical music bed flips them: 3–11 bit errors a second through the intro, with no bit-exact frames for most of it. Chromaprint's chroma follows the music: 1.6–4.8.
- **Landmarks miss quiet edges.** Panako and Wang hash spectral peaks, and the sequence's first seconds, a fade into credits, or a soft passage have few, so they start late and sometimes stop early. Where peaks are dense they place an edge within 20 ms, which is why Panako's best intro ends are the tightest.
- **Chromaprint's 0.00 starts are the leading silence matching itself.** Where a match starts within a few seconds of the file's start with only silence before it, the intro starts at 0 whatever the hash.
- **Landmarks are nearly free of chance matches.** Unrelated audio shares ~0 landmarks a second against Chromaprint's ~13 bit errors in 32, so landmarks would separate a weak match more cleanly. No weak match has needed it yet.
- **Only Panako survives a speed change** (a 25 fps PAL release beside a 23.976 one plays 4% fast), and only with a matcher that searches the time ratio, which `landmarks` doesn't.

Chromaprint is the detector's hash: the best start on every edge measured, ends within 0.71 s, and a twenty-fifth of the storage.
