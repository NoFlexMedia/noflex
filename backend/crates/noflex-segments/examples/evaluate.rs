// SPDX-License-Identifier: AGPL-3.0-only
//
// Scores intro or credits detection against labels: decodes the head (or with
// --credits, the tail) of every episode with ffmpeg, detects each episode's
// segment from all the others, and reports how far its edges land from the
// labelled ones.
//
//   cargo run --release -p noflex-segments --example evaluate -- [--credits] labels.tsv
//
// labels.tsv: one episode per line, `path<TAB>start<TAB>end` in seconds into
// the file, or `path<TAB>-` for an episode without one. A time starting with
// `-` counts back from the end of the file, and `end` is the end.

use std::{process::Command, time::Instant};

use anyhow::{Context, Result, bail};
use noflex_segments::{
    audio::AudioPrint,
    detect::{self, Detection},
};

const WINDOW_SECS: f64 = 12.0 * 60.0;

struct Episode {
    path: String,
    duration_secs: f64,
    label: Option<(f64, f64)>,
}

fn duration(path: &str) -> Result<f64> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
            path,
        ])
        .output()
        .context("ffprobe")?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .context("duration")
}

fn decode(path: &str, from_secs: f64) -> Result<AudioPrint> {
    let rate = AudioPrint::SAMPLE_RATE.to_string();
    let (from, len) = (from_secs.to_string(), WINDOW_SECS.to_string());
    let out = Command::new("ffmpeg")
        .args([
            "-v", "error", "-ss", &from, "-i", path, "-t", &len, "-map", "0:a:0",
        ])
        .args(["-ac", "1", "-ar", &rate, "-f", "s16le", "-"])
        .output()
        .context("ffmpeg")?;
    if !out.status.success() {
        bail!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr));
    }
    let pcm: Vec<i16> = out
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| i16::from_le_bytes(b))
        .collect();
    Ok(AudioPrint::from_pcm(&pcm))
}

fn time(field: &str, duration_secs: f64) -> Option<f64> {
    match field {
        "end" => Some(duration_secs),
        f if f.starts_with('-') => f[1..].parse::<f64>().ok().map(|s| duration_secs - s),
        f => f.parse().ok(),
    }
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let credits = args
        .iter()
        .position(|a| a == "--credits")
        .map(|i| args.remove(i))
        .is_some();
    let labels = std::fs::read_to_string(args.first().context("labels file")?)?;
    let episodes = labels
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|line| {
            let mut fields = line.split('\t');
            let path = fields.next().unwrap_or_default().to_string();
            let duration_secs = duration(&path)?;
            let start = fields.next().and_then(|f| time(f, duration_secs));
            let end = fields.next().and_then(|f| time(f, duration_secs));
            Ok(Episode {
                path,
                duration_secs,
                label: start.zip(end),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let started = Instant::now();
    let windows: Vec<(f64, AudioPrint)> = episodes
        .iter()
        .map(|e| {
            let from = if credits {
                (e.duration_secs - WINDOW_SECS).max(0.0)
            } else {
                0.0
            };
            decode(&e.path, from).map(|print| (from, print))
        })
        .collect::<Result<_>>()?;
    let printed = started.elapsed();

    let started = Instant::now();
    let (mut errors, mut misses, mut false_hits, mut lines) = (Vec::new(), 0, 0, Vec::new());
    for (i, episode) in episodes.iter().enumerate() {
        let neighbours: Vec<&AudioPrint> = windows
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != i)
            .map(|(_, (_, p))| p)
            .collect();
        let (from, print) = &windows[i];
        let found: Option<Detection> = if credits {
            let runtime_ms = (episode.duration_secs * 1000.0) as i64;
            detect::credits(print, (from * 1000.0) as i64, runtime_ms, &neighbours)
        } else {
            detect::intro(print, &neighbours)
        };
        let found = found.map(|d| {
            (
                d.start_ms as f64 / 1000.0,
                d.end_ms as f64 / 1000.0,
                d.support,
                d.compared,
            )
        });
        let verdict = match (episode.label, found) {
            (Some((ls, le)), Some((s, e, ..))) => {
                errors.extend([(s - ls).abs(), (e - le).abs()]);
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
        let name = episode.path.rsplit('/').next().unwrap_or_default();
        let found = found.map_or("-".into(), |(s, e, n, of)| {
            format!("{s:8.2}–{e:8.2} ({n}/{of})")
        });
        lines.push(format!("  {name:56.56} {found:26} {verdict}"));
    }
    errors.sort_by(f64::total_cmp);
    let pct = |p: f64| {
        errors
            .get(((errors.len() as f64 - 1.0) * p).round() as usize)
            .copied()
            .unwrap_or(f64::NAN)
    };
    println!(
        "{}: print {printed:.1?}, match {:.1?} | edge error median {:.2}s, p90 {:.2}s, max {:.2}s | {misses} missed, {false_hits} false",
        if credits { "credits" } else { "intro" },
        started.elapsed(),
        pct(0.5),
        pct(0.9),
        pct(1.0),
    );
    lines.iter().for_each(|l| println!("{l}"));
    Ok(())
}
