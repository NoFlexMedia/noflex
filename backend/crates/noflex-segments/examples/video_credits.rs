// SPDX-License-Identifier: AGPL-3.0-only
//
// Scores credits found in the picture against labels: decodes each file's
// keyframes from where the search starts, refines run edges on dense frames,
// and reports how far each labelled run's edges land from what was found.
//
//   cargo run --release -p noflex-segments --example video_credits -- [-v] labels.tsv
//
// labels.tsv: one run of credits per line, `path<TAB>start<TAB>end` in seconds
// into the file (`-12.5` counts back from the end, `end` is the end), several
// lines for a file whose credits a scene splits, or `path<TAB>-` for a file
// without any. -v prints every keyframe's measurements.

use std::{process::Command, time::Instant};

use anyhow::{Context, Result, bail};
use noflex_segments::video::{CreditSearch, FrameStats, Raster};

const WIDTH: usize = 480;
const HEIGHT: usize = 270;

fn duration(path: &str) -> Result<f64> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration"])
        .args(["-of", "csv=p=0", path])
        .output()
        .context("ffprobe")?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .context("duration")
}

/// Frames of `path` from `from_ms`, as the server decodes them: keyframes to
/// the end, or `CreditSearch::DENSE_FPS` a second for `len_ms`.
fn frames(
    path: &str,
    from_ms: i64,
    len_ms: Option<i64>,
    raster: &mut Raster,
) -> Result<Vec<(i64, FrameStats)>> {
    let secs = |ms: i64| format!("{:.3}", ms as f64 / 1000.0);
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-nostdin", "-nostats", "-loglevel", "info"]);
    let filter = match len_ms {
        None => {
            cmd.args(["-skip_frame", "nokey"]);
            format!("scale={WIDTH}:{HEIGHT},format=gray,showinfo")
        }
        Some(_) => format!(
            "fps={},scale={WIDTH}:{HEIGHT},format=gray,showinfo",
            CreditSearch::DENSE_FPS
        ),
    };
    cmd.args(["-ss", &secs(from_ms), "-i", path]);
    if let Some(len) = len_ms {
        cmd.args(["-t", &secs(len)]);
    }
    cmd.args(["-map", "0:v:0", "-vf", &filter]).args([
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "-",
    ]);
    let out = cmd.output().context("ffmpeg")?;
    if !out.status.success() {
        bail!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr));
    }
    let times = String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter_map(|l| {
            l.split("pts_time:")
                .nth(1)?
                .split_whitespace()
                .next()?
                .parse::<f64>()
                .ok()
        })
        .collect::<Vec<_>>();
    Ok(times
        .iter()
        .zip(out.stdout.chunks_exact(raster.frame_len()))
        .map(|(t, px)| (from_ms + (t * 1000.0).round() as i64, raster.measure(px)))
        .collect())
}

fn time(field: &str, duration_secs: f64) -> Option<f64> {
    match field {
        "end" => Some(duration_secs),
        f if f.starts_with('-') => f[1..].parse::<f64>().ok().map(|s| duration_secs - s),
        f => f.parse().ok(),
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "-v");
    let labels = args.iter().find(|a| *a != "-v").context("labels.tsv")?;
    let mut files: Vec<(String, Vec<(f64, f64)>)> = Vec::new();
    for line in std::fs::read_to_string(labels)?
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let fields: Vec<&str> = line.split('\t').collect();
        let path = fields[0].to_string();
        if !files.iter().any(|f| f.0 == path) {
            files.push((path.clone(), Vec::new()));
        }
        if fields.get(1) != Some(&"-") {
            let duration_secs = duration(&path)?;
            let label = (
                time(fields[1], duration_secs).context("start")?,
                time(fields.get(2).context("end")?, duration_secs).context("end")?,
            );
            files
                .iter_mut()
                .find(|f| f.0 == path)
                .context("file")?
                .1
                .push(label);
        }
    }

    for (path, labelled) in &files {
        let runtime_ms = (duration(path)? * 1000.0).round() as i64;
        let started = Instant::now();
        let mut raster = Raster::new(WIDTH, HEIGHT);
        let from_ms = CreditSearch::window_start_ms(runtime_ms);
        let keyframes = frames(path, from_ms, None, &mut raster)?;
        let search = CreditSearch::new(&raster, &keyframes, runtime_ms);
        let mut dense = Vec::new();
        let mut dense_secs = 0.0;
        for span in search.spans() {
            let len_ms = span.end_ms - span.start_ms;
            dense_secs += len_ms as f64 / 1000.0;
            dense.push((
                span,
                frames(path, span.start_ms, Some(len_ms), &mut raster)?,
            ));
        }
        let found = search.credits(&raster, &dense);
        let name = path.rsplit('/').next().unwrap_or(path);
        println!(
            "{name}: {} keyframes, {dense_secs:.0} s dense, {:.1?}",
            keyframes.len(),
            started.elapsed()
        );
        if verbose {
            let area = raster.picture_area() as f64;
            for (at_ms, stats) in &keyframes {
                println!(
                    "  {:8.1}  lit {:.3}  edges/lit {:.2}  {:?}",
                    *at_ms as f64 / 1000.0,
                    f64::from(stats.lit) / area,
                    f64::from(stats.edges) / f64::from(stats.lit.max(1)),
                    raster.look(*stats)
                );
            }
        }
        let secs = |ms: i64| ms as f64 / 1000.0;
        for &(start, end) in &found {
            let nearest = labelled.iter().min_by(|a, b| {
                (a.0 - secs(start))
                    .abs()
                    .total_cmp(&(b.0 - secs(start)).abs())
            });
            match nearest {
                Some(&(ls, le)) => println!(
                    "  found {:.1}–{:.1}  start {:+.2}  end {:+.2}",
                    secs(start),
                    secs(end),
                    secs(start) - ls,
                    secs(end) - le
                ),
                None => println!("  found {:.1}–{:.1}, labelled none", secs(start), secs(end)),
            }
        }
        for &(ls, le) in labelled {
            let hit = found.iter().any(|&(s, e)| secs(s) < le && ls < secs(e));
            if !hit {
                println!("  missed {ls:.1}–{le:.1}");
            }
        }
    }
    Ok(())
}
