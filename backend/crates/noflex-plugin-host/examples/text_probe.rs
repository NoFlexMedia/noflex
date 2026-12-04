// SPDX-License-Identifier: AGPL-3.0-only
// Scratch: PP-OCRv5 det text coverage per keyframe of a file's last minutes.
use std::process::Command;

use ort::{session::Session, value::TensorRef};
const W: usize = 640;
const H: usize = 352;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (path, model, minutes): (&str, &str, f64) =
        (&a[0], &a[1], a.get(2).map_or(15.0, |m| m.parse().unwrap()));
    let env = ort::init_from(std::env::var("ORT_DYLIB_PATH").unwrap())
        .unwrap()
        .with_name("probe")
        .build()
        .unwrap();
    let mut session = Session::builder(&env)
        .unwrap()
        .with_intra_threads(4)
        .unwrap()
        .commit_from_file(model)
        .unwrap();
    let input = session.inputs()[0].name().to_string();
    let d: f64 = String::from_utf8_lossy(
        &Command::new("ffprobe")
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
            .unwrap()
            .stdout,
    )
    .trim()
    .parse()
    .unwrap();
    let from = (d - minutes * 60.0).max(0.0);
    let out = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-nostats",
            "-loglevel",
            "info",
            "-skip_frame",
            "nokey",
            "-ss",
            &from.to_string(),
            "-i",
            path,
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &format!("scale={W}:{H},format=bgr24,showinfo"),
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    let times: Vec<f64> = String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter_map(|l| {
            l.split("pts_time:")
                .nth(1)?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
        .collect();
    let (mean, std) = ([0.485f32, 0.456, 0.406], [0.229f32, 0.224, 0.225]);
    let started = std::time::Instant::now();
    for (t, px) in times.iter().zip(out.stdout.as_chunks::<{ W * H * 3 }>().0) {
        let mut chw = vec![0f32; 3 * W * H];
        let mut dark = 0;
        for i in 0..W * H {
            let (b, g, r) = (px[i * 3], px[i * 3 + 1], px[i * 3 + 2]);
            if (u32::from(b) + u32::from(g) + u32::from(r)) / 3 < 40 {
                dark += 1;
            }
            for c in 0..3 {
                chw[c * W * H + i] = (f32::from(px[i * 3 + c]) / 255.0 - mean[c]) / std[c];
            }
        }
        let outputs = session.run(ort::inputs![input.as_str() => TensorRef::from_array_view(([1usize, 3, H, W], chw.as_slice())).unwrap()]).unwrap();
        let (_, map) = outputs[0].try_extract_tensor::<f32>().unwrap();
        let text = map.iter().filter(|&&p| p > 0.3).count() as f32 / map.len() as f32;
        let at = from + t;
        println!(
            "{:3}:{:04.1} {:5.0}  dark {:.2}  text {:.4}",
            (at / 60.0) as u32,
            at % 60.0,
            d - at,
            dark as f32 / (W * H) as f32,
            text
        );
    }
    eprintln!("{} frames in {:.1?}", times.len(), started.elapsed());
}
