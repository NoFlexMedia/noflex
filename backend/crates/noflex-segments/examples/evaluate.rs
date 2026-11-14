// SPDX-License-Identifier: AGPL-3.0-only
//
// Scores each fingerprint hash's recurring-segment detection against labels:
// decodes a window of every episode with ffmpeg, finds what each shares with
// the others, and reports how far the agreed edges land from the labelled
// ones.
//
//   cargo run --release -p noflex-segments --example evaluate -- [--tail] labels.tsv
//
// labels.tsv: one episode per line, `path<TAB>start<TAB>end` in seconds into
// the window (from the window's end with --tail), or `path<TAB>-` for none.

use std::{process::Command, time::Instant};

use anyhow::{Context, Result, bail};
use noflex_segments::{audio::Hash, consensus::agree};

const WINDOW_SECS: f64 = 12.0 * 60.0;
const MIN_SECS: f64 = 15.0;

struct Episode {
    path: String,
    label: Option<(f64, f64)>,
}

fn decode(path: &str, rate: u32, tail: bool) -> Result<Vec<i16>> {
    let mut args: Vec<String> = vec!["-v".into(), "error".into()];
    if tail {
        args.extend(["-sseof".into(), format!("-{WINDOW_SECS}")]);
    }
    args.extend([
        "-i".into(),
        path.into(),
        "-t".into(),
        WINDOW_SECS.to_string(),
    ]);
    args.extend(
        [
            "-map",
            "0:a:0",
            "-ac",
            "1",
            "-ar",
            &rate.to_string(),
            "-f",
            "s16le",
            "-",
        ]
        .map(String::from),
    );
    let out = Command::new("ffmpeg")
        .args(&args)
        .output()
        .context("ffmpeg")?;
    if !out.status.success() {
        bail!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(out
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| i16::from_le_bytes(b))
        .collect())
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let tail = args
        .iter()
        .position(|a| a == "--tail")
        .map(|i| args.remove(i))
        .is_some();
    let labels = std::fs::read_to_string(args.first().context("labels file")?)?;
    let episodes: Vec<Episode> = labels
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|line| {
            let mut fields = line.split('\t');
            let path = fields.next().unwrap_or_default().to_string();
            let start = fields.next().and_then(|s| s.parse().ok());
            let end = fields.next().and_then(|s| s.parse().ok());
            Episode {
                path,
                label: start.zip(end),
            }
        })
        .collect();

    for hash in Hash::ALL {
        let fps = hash.frames_per_sec();
        let started = Instant::now();
        let prints = episodes
            .iter()
            .map(|e| decode(&e.path, hash.sample_rate(), tail).map(|pcm| hash.fingerprint(&pcm)))
            .collect::<Result<Vec<_>>>()?;
        let printed = started.elapsed();
        let started = Instant::now();
        let mut errors = Vec::new();
        let mut lines = Vec::new();
        let (mut misses, mut false_hits) = (0, 0);
        for (i, episode) in episodes.iter().enumerate() {
            let runs: Vec<_> = (0..prints.len())
                .filter(|&j| j != i)
                .map(|j| hash.shared(&prints[i], &prints[j]))
                .collect();
            let found = agree(&runs, (MIN_SECS * fps) as usize).map(|a| {
                (
                    a.start as f64 / fps,
                    a.end as f64 / fps,
                    a.support,
                    a.compared,
                )
            });
            let name = episode.path.rsplit('/').next().unwrap_or_default();
            let verdict = match (episode.label, found) {
                (Some((ls, le)), Some((s, e, ..))) => {
                    errors.push((s - ls).abs());
                    errors.push((e - le).abs());
                    format!("start {:+.2}s end {:+.2}s", s - ls, e - le)
                }
                (Some(_), None) => {
                    misses += 1;
                    "MISSED".into()
                }
                (None, Some(_)) => {
                    false_hits += 1;
                    "FALSE".into()
                }
                (None, None) => "none, correctly".into(),
            };
            let found = found.map_or("-".into(), |(s, e, n, of)| {
                format!("{s:7.2}–{e:7.2} ({n}/{of})")
            });
            lines.push(format!("  {name:60.60} {found:24} {verdict}"));
        }
        errors.sort_by(f64::total_cmp);
        let pct = |p: f64| {
            errors
                .get(((errors.len() as f64 - 1.0) * p).round() as usize)
                .copied()
                .unwrap_or(f64::NAN)
        };
        println!(
            "{hash:?}: print {printed:.1?}, match {:.1?} | edge error median {:.2}s, p90 {:.2}s, max {:.2}s | {misses} missed, {false_hits} false",
            started.elapsed(),
            pct(0.5),
            pct(0.9),
            pct(1.0),
        );
        lines.iter().for_each(|l| println!("{l}"));
    }
    Ok(())
}
