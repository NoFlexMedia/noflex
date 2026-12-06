// SPDX-License-Identifier: AGPL-3.0-only

//! The storage saver's benchmark: what each AVIF and JPEG setting costs and
//! scores on a corpus of freely licensed photos, through the same picture
//! paths copies take. `docs/IMAGE_ENCODING.md` says how to run it and what
//! it found.
//!
//! `SAVER_BENCH_DIR` holds the corpus, fetched from Wikimedia Commons on
//! the first run, and what each run writes. `SAVER_BENCH_PHASE` picks the
//! run:
//!
//! - `quality` (the default): every setting on every photo, scored with
//!   SSIMULACRA2 against the photo as decoded and shrunk to the cap
//!   (`SAVER_BENCH_CAP_MP`, 50 by default), and sizes compared at equal
//!   scores.
//! - `skip`: the shipped settings' copies of each photo recompressed
//!   harder, as phones and the web compress them, to see what a copy saves
//!   by how compressed its original was.
//! - `memory`: the process's peak while zenjpeg encodes copies of rising
//!   size.
//!
//! `SAVER_BENCH_ONLY` runs only the settings it names, by their labels.
//! It needs `ssimulacra2`, `avifdec` and `djpeg` beside the dev shell's
//! ffmpeg, and holds 3 to 4 GB scoring a 50 MP photo.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use noflex_core::jpeg::{self, Chroma, PhotoExtras};
use noflex_photos::{avif::Nclx, formats::Container};

use super::{encode, jpeg_copy, saver};

/// The corpus: Wikimedia Commons files under CC0, public domain, CC BY or
/// CC BY-SA, which phones (12 to 50 MP), cameras (20 to 99 MP, landscapes,
/// people, animals, night, high ISO, food, macro, studio) and two PNGs took.
const CORPUS: &[&str] = &[
    "Burlington, NJ CR 645 eb past CR 644, Oct. 2026.jpg",
    "Metro Invalidovna, vestibul.jpg",
    "20250410 View of Ventura 05.jpg",
    "Hofgut Riem 2.jpg",
    "Fire Bureau, Penghu County 11.jpg",
    "Marine Life Propagation Station, Penghu County 06.jpg",
    "High Island Reservoir Monument 02-05-2025(3).jpg",
    "Mamões.jpg",
    "63856 and 6834 CTB A21 01-02-2025.jpg",
    "SMRT Circle Line compartment 11-08-2025(2).jpg",
    "Portrait of a Carpathian Lynx.jpg",
    "Macaca fascicularis looking up to the sky - side view and contre-jour portrait with smooth bokeh.jpg",
    "Iguana portrait acapulco 201905 1.jpg",
    "Hamburg’s Speicherstadt at night.jpg",
    "Bremen, Rathaus und St.-Petri-Dom -- 2021 -- 6400.jpg",
    "Christmas food 001.jpg",
    "Cumulonimbus sunset panorama, Albury NSW Australia.jpg",
    "Sunset Key and Sailboats, Florida, 2025.jpg",
    "Monolepta bifasciatat 1089.jpg",
    "Living room of a typical rural house in northeast Brazil.jpg",
    "013 Alpha male chimpanzee at Kibale forest National Park Photo by Giles Laurent.jpg",
    "Ponte Vecchio at sunset from Piazzale Michelangelo Florence 2023 dllu.jpg",
    "Hyogo Prefectural Museum of Art spiral staircase Kobe 2026 dllu.jpg",
    "Tonna sulcosa 01.JPG",
    "Machu Picchu.png",
    "Steinway & Sons upright piano, model K-132, manufactured at Steinway's factory in Hamburg, Germany.png",
];

/// One way of making a copy.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Setting {
    Avif { preset: u8, crf: u8 },
    Jpeg { quality: u8, chroma: Chroma },
}

impl Setting {
    /// The settings a knob is swept along, for comparing at equal scores.
    fn family(self) -> String {
        match self {
            Self::Avif { preset, .. } => format!("AVIF p{preset}"),
            Self::Jpeg { chroma, .. } => format!("JPEG {}", chroma_name(chroma)),
        }
    }

    fn label(self) -> String {
        match self {
            Self::Avif { crf, .. } => format!("{} crf{crf}", self.family()),
            Self::Jpeg { quality, .. } => format!("{} q{quality}", self.family()),
        }
    }
}

fn chroma_name(chroma: Chroma) -> &'static str {
    match chroma {
        Chroma::Full => "4:4:4",
        Chroma::Quarter => "4:2:0",
    }
}

fn settings() -> Vec<Setting> {
    let mut out = Vec::new();
    for crf in [6, 8, 10, 12, 14, 16, 18, 20, 24] {
        out.push(Setting::Avif { preset: 6, crf });
    }
    for preset in [4, 8] {
        out.push(Setting::Avif { preset, crf: 12 });
    }
    for quality in [84, 86, 88, 90, 92, 94, 96] {
        out.push(Setting::Jpeg {
            quality,
            chroma: Chroma::Full,
        });
    }
    for quality in [86, 88, 90, 92, 94, 96] {
        out.push(Setting::Jpeg {
            quality,
            chroma: Chroma::Quarter,
        });
    }
    out
}

/// Whether `SAVER_BENCH_ONLY`, a comma-separated list of labels
/// (`AVIF p6 crf12`, `JPEG 4:4:4 q92`), names `setting`; any when unset.
fn wanted(setting: Setting) -> bool {
    std::env::var("SAVER_BENCH_ONLY")
        .map(|only| only.split(',').any(|label| label.trim() == setting.label()))
        .unwrap_or(true)
}

/// What one setting made of one photo.
struct Row {
    photo: String,
    pixels: u64,
    source_bytes: u64,
    setting: Setting,
    bytes: u64,
    score: f64,
    cpu: Duration,
}

#[tokio::test]
#[ignore = "fetches a corpus and runs for an hour; see docs/IMAGE_ENCODING.md"]
async fn saver_bench() {
    let dir = PathBuf::from(std::env::var("SAVER_BENCH_DIR").expect("SAVER_BENCH_DIR"));
    let corpus = dir.join("corpus");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).expect("out");
    fetch(&corpus).await;
    let cap = std::env::var("SAVER_BENCH_CAP_MP")
        .ok()
        .and_then(|mp| mp.parse::<u64>().ok())
        .unwrap_or(50)
        * 1_000_000;
    let mut photos: Vec<PathBuf> = CORPUS.iter().map(|t| corpus.join(file_name(t))).collect();
    photos.sort();
    match std::env::var("SAVER_BENCH_PHASE").as_deref() {
        Ok("skip") => skip(&photos, cap, &out).await,
        Ok("memory") => memory(&photos).await,
        _ => quality(&photos, cap, &out).await,
    }
}

/// A Commons title's file name, as its URL writes it.
fn file_name(title: &str) -> String {
    title.replace(' ', "_")
}

/// Fetch whatever of the corpus isn't in `dir` yet, checking each file's
/// licence first.
async fn fetch(dir: &Path) {
    std::fs::create_dir_all(dir).expect("corpus");
    let client = reqwest::Client::builder()
        .user_agent("noflex-saver-bench/1.0")
        .build()
        .expect("client");
    for title in CORPUS {
        let path = dir.join(file_name(title));
        if path.exists() {
            continue;
        }
        let mut info = None;
        for attempt in 1..=6u64 {
            let answer = client
                .get("https://commons.wikimedia.org/w/api.php")
                .query(&[
                    ("format", "json"),
                    ("action", "query"),
                    ("titles", &format!("File:{title}")),
                    ("prop", "imageinfo"),
                    ("iiprop", "url|extmetadata"),
                    ("iiextmetadatafilter", "LicenseShortName"),
                ])
                .send()
                .await
                .and_then(reqwest::Response::error_for_status);
            if let Ok(answer) = answer
                && let Ok(json) = answer.json::<serde_json::Value>().await
            {
                info = json["query"]["pages"]
                    .as_object()
                    .and_then(|pages| pages.values().next())
                    .map(|page| page["imageinfo"][0].clone());
                break;
            }
            tokio::time::sleep(Duration::from_secs(20 * attempt)).await;
        }
        let info = info.unwrap_or_else(|| panic!("no answer for {title}"));
        let licence = info["extmetadata"]["LicenseShortName"]["value"]
            .as_str()
            .unwrap_or_default();
        assert!(
            ["CC0", "Public domain", "CC BY ", "CC BY-SA "]
                .iter()
                .any(|free| licence == free.trim() || licence.starts_with(free)),
            "{title} is under {licence}"
        );
        let url = info["url"].as_str().expect("url");
        let bytes = client
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .expect("download")
            .bytes()
            .await
            .expect("body");
        std::fs::write(&path, &bytes).expect("write");
        eprintln!("fetched {title} ({licence}, {} bytes)", bytes.len());
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

fn input(bytes: &[u8]) -> encode::StillInput {
    encode::still_input(
        Container::of(bytes),
        encode::Feed::Bytes(bytes.to_vec()),
        &[],
    )
    .expect("a still ffmpeg reads")
}

/// CPU this process's waited-for children have used.
fn children_cpu() -> Duration {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage fills the struct it's handed.
    let usage = unsafe {
        libc::getrusage(libc::RUSAGE_CHILDREN, usage.as_mut_ptr());
        usage.assume_init()
    };
    let time = |t: libc::timeval| {
        Duration::from_secs(t.tv_sec as u64) + Duration::from_micros(t.tv_usec as u64)
    };
    time(usage.ru_utime) + time(usage.ru_stime)
}

/// The peak resident memory of this process so far, in megabytes.
fn peak_mb() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: as above.
    let usage = unsafe {
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init()
    };
    usage.ru_maxrss as u64 / 1024
}

/// A copy of the photo `bytes` hold with `setting`, from `reference`, the
/// PPM the JPEG path encodes from: the same picture paths copies take.
async fn copy(bytes: &[u8], reference: &[u8], setting: Setting, cap: u64) -> (Vec<u8>, Duration) {
    match setting {
        Setting::Avif { preset, crf } => {
            let before = children_cpu();
            let picture =
                encode::still_av1(Path::new("ffmpeg"), input(bytes), Some(cap), (crf, preset))
                    .await
                    .expect("avif");
            let cpu = children_cpu() - before;
            let avif = noflex_photos::avif::write(&picture, Nclx::SRGB, &Default::default(), None)
                .expect("write");
            (avif, cpu)
        }
        Setting::Jpeg { quality, chroma } => {
            let reference = reference.to_vec();
            tokio::task::spawn_blocking(move || {
                let started = Instant::now();
                let (width, height, rgb) = jpeg_copy::ppm_pixels(&reference).expect("ppm");
                let jpeg = jpeg::encode_photo(
                    rgb,
                    (width, height),
                    quality,
                    chroma,
                    PhotoExtras::default(),
                )
                .expect("jpeg");
                (jpeg, started.elapsed())
            })
            .await
            .expect("task")
        }
    }
}

/// SSIMULACRA2 of `copy` against `reference`, decoded as browsers do.
fn score(reference: &Path, copy: &Path) -> f64 {
    let decoded = copy.with_extension("decoded.png");
    let status = if copy.extension().is_some_and(|e| e == "avif") {
        std::process::Command::new("avifdec")
            .args(["--depth", "8"])
            .arg(copy)
            .arg(&decoded)
            .output()
    } else {
        std::process::Command::new("djpeg")
            .arg("-outfile")
            .arg(decoded.with_extension("ppm"))
            .arg(copy)
            .output()
    }
    .expect("decoder");
    assert!(status.status.success(), "decoding {}", copy.display());
    let decoded = if copy.extension().is_some_and(|e| e == "avif") {
        decoded
    } else {
        decoded.with_extension("ppm")
    };
    let output = std::process::Command::new("ssimulacra2")
        .arg(reference)
        .arg(&decoded)
        .output()
        .expect("ssimulacra2");
    let _ = std::fs::remove_file(&decoded);
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("a score")
}

async fn quality(photos: &[PathBuf], cap: u64, out: &Path) {
    let mut rows = Vec::new();
    let mut tsv = String::from("photo\tpixels\tsource_bytes\tsetting\tbytes\tscore\tcpu_s\n");
    for photo in photos {
        let bytes = std::fs::read(photo).expect("photo");
        // Even sides, as the AVIF copy has, so one reference scores both.
        let reference = encode::still_ppm(Path::new("ffmpeg"), input(&bytes), Some(cap), true)
            .await
            .expect("reference");
        let (width, height, _) = jpeg_copy::ppm_pixels(&reference).expect("ppm");
        let pixels = u64::from(width) * u64::from(height);
        let name = photo
            .file_name()
            .expect("name")
            .to_string_lossy()
            .to_string();
        let reference_path = out.join("reference.ppm");
        std::fs::write(&reference_path, &reference).expect("reference");
        let mut made = Vec::new();
        for setting in settings().into_iter().filter(|s| wanted(*s)) {
            let (copy, cpu) = copy(&bytes, &reference, setting, cap).await;
            let extension = if matches!(setting, Setting::Avif { .. }) {
                "avif"
            } else {
                "jpg"
            };
            let path = out.join(format!("{}.{extension}", made.len()));
            std::fs::write(&path, &copy).expect("copy");
            made.push((setting, path, copy.len() as u64, cpu));
        }
        // Scored after every encode, so no scorer's CPU counts as theirs:
        // two at a time, a large photo's one at a time, as SSIMULACRA2
        // holds 3 to 4 GB for a 50 MP picture.
        let at_once = if pixels > 24_000_000 { 1 } else { 2 };
        let mut scored = Vec::with_capacity(made.len());
        for batch in made.chunks(at_once) {
            scored.extend(std::thread::scope(|scope| {
                let handles: Vec<_> = batch
                    .iter()
                    .map(|(_, path, ..)| scope.spawn(|| score(&reference_path, path)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("score"))
                    .collect::<Vec<f64>>()
            }));
        }
        for ((setting, path, size, cpu), score) in made.into_iter().zip(scored) {
            let _ = std::fs::remove_file(path);
            let _ = writeln!(
                tsv,
                "{name}\t{pixels}\t{}\t{}\t{size}\t{score:.2}\t{:.2}",
                bytes.len(),
                setting.label(),
                cpu.as_secs_f64()
            );
            rows.push(Row {
                photo: name.clone(),
                pixels,
                source_bytes: bytes.len() as u64,
                setting,
                bytes: size,
                score,
                cpu,
            });
        }
        eprintln!("{name}: {:.1} MP", pixels as f64 / 1e6);
        std::fs::write(out.join("quality.tsv"), &tsv).expect("tsv");
    }
    eprintln!("{}", summary(&rows));
}

/// Each setting's scores, sizes and CPU, then each family's size at equal
/// scores against AVIF preset 6.
fn summary(rows: &[Row]) -> String {
    let mut text = String::from(
        "| Setting | Mean SSIMULACRA2 | Lowest | Bits a pixel | Of the original | CPU s/MP |\n\
         | --- | --- | --- | --- | --- | --- |\n",
    );
    for setting in settings() {
        let of: Vec<&Row> = rows.iter().filter(|r| r.setting == setting).collect();
        if of.is_empty() {
            continue;
        }
        let n = of.len() as f64;
        let mean = of.iter().map(|r| r.score).sum::<f64>() / n;
        let lowest = of.iter().map(|r| r.score).fold(f64::MAX, f64::min);
        let bpp = of
            .iter()
            .map(|r| r.bytes as f64 * 8.0 / r.pixels as f64)
            .sum::<f64>()
            / n;
        let ratio = of
            .iter()
            .map(|r| r.bytes as f64 / r.source_bytes as f64)
            .sum::<f64>()
            / n;
        let cpu = of
            .iter()
            .map(|r| r.cpu.as_secs_f64() / (r.pixels as f64 / 1e6))
            .sum::<f64>()
            / n;
        let _ = writeln!(
            text,
            "| {} | {mean:.1} | {lowest:.1} | {bpp:.2} | {:.0}% | {cpu:.3} |",
            setting.label(),
            ratio * 100.0
        );
    }
    let mut families: Vec<String> = Vec::new();
    for family in settings().iter().map(|s| s.family()) {
        if !families.contains(&family) {
            families.push(family);
        }
    }
    let _ = writeln!(
        text,
        "\nSize at equal SSIMULACRA2, against AVIF p6 (photos reaching it):"
    );
    for target in [80.0, 82.0, 84.0, 85.0, 86.0, 87.0, 88.0] {
        let mut line = format!("@{target}:");
        for family in &families {
            let mut logs = Vec::new();
            let mut reached = 0;
            let photos: std::collections::BTreeSet<&str> =
                rows.iter().map(|r| r.photo.as_str()).collect();
            for photo in photos {
                let at = |family: &str| bytes_at(rows, photo, family, target);
                if let (Some(bytes), Some(base)) = (at(family), at("AVIF p6")) {
                    logs.push((bytes / base).ln());
                }
                if at(family).is_some() {
                    reached += 1;
                }
            }
            if logs.is_empty() {
                let _ = write!(line, " {family} –;");
            } else {
                let ratio = (logs.iter().sum::<f64>() / logs.len() as f64).exp();
                let _ = write!(line, " {family} {:.0}% ({reached});", ratio * 100.0);
            }
        }
        let _ = writeln!(text, "{line}");
    }
    text
}

/// The bytes `family` needs for `photo` to score `target`, interpolated on
/// log bytes between the settings either side of it.
fn bytes_at(rows: &[Row], photo: &str, family: &str, target: f64) -> Option<f64> {
    let mut points: Vec<(f64, f64)> = rows
        .iter()
        .filter(|r| r.photo == photo && r.setting.family() == family)
        .map(|r| (r.score, (r.bytes as f64).ln()))
        .collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    points.windows(2).find_map(|pair| {
        let ((s0, b0), (s1, b1)) = (pair[0], pair[1]);
        (s0 <= target && target <= s1 && s1 > s0)
            .then(|| (b0 + (b1 - b0) * (target - s0) / (s1 - s0)).exp())
    })
}

/// What the shipped settings' copies save from originals compressed as far
/// as phones and the web compress them: JPEGs at falling qualities for an
/// AVIF copy, AVIFs at rising CRFs for a JPEG copy.
async fn skip(photos: &[PathBuf], cap: u64, out: &Path) {
    let mut tsv = String::from("photo\tsource\tsource_bpp\tcopy\tcopy_bpp\tsaving\n");
    for photo in photos {
        let bytes = std::fs::read(photo).expect("photo");
        // Even sides, as the AVIF copy has, so one reference scores both.
        let reference = encode::still_ppm(Path::new("ffmpeg"), input(&bytes), Some(cap), true)
            .await
            .expect("reference");
        let (width, height, rgb) = jpeg_copy::ppm_pixels(&reference).expect("ppm");
        let pixels = (u64::from(width) * u64::from(height)) as f64;
        let name = photo
            .file_name()
            .expect("name")
            .to_string_lossy()
            .to_string();
        let mut sources = Vec::new();
        for quality in [50, 65, 75, 85, 92] {
            let source = jpeg::encode_photo(
                rgb,
                (width, height),
                quality,
                Chroma::Quarter,
                PhotoExtras::default(),
            )
            .expect("jpeg");
            sources.push((format!("JPEG q{quality}"), source));
        }
        for crf in [20, 28, 36, 44] {
            let picture =
                encode::still_av1(Path::new("ffmpeg"), input(&bytes), Some(cap), (crf, 8))
                    .await
                    .expect("avif");
            let avif = noflex_photos::avif::write(&picture, Nclx::SRGB, &Default::default(), None)
                .expect("write");
            sources.push((format!("AVIF crf{crf}"), avif));
        }
        for (label, source) in sources {
            let made = if label.starts_with("JPEG") {
                let picture = encode::still_av1(
                    Path::new("ffmpeg"),
                    input(&source),
                    Some(cap),
                    (encode::STILL_CRF, encode::STILL_PRESET),
                )
                .await
                .expect("avif");
                noflex_photos::avif::write(&picture, Nclx::SRGB, &Default::default(), None)
                    .expect("write")
            } else {
                // ffmpeg reads a HEIF only lent; avifdec reads it as browsers do.
                let avif = out.join("source.avif");
                let png = out.join("source.png");
                std::fs::write(&avif, &source).expect("write");
                let decoded = std::process::Command::new("avifdec")
                    .args(["--depth", "8"])
                    .arg(&avif)
                    .arg(&png)
                    .output()
                    .expect("avifdec");
                assert!(decoded.status.success());
                let png = std::fs::read(&png).expect("png");
                let decoded = encode::still_ppm(Path::new("ffmpeg"), input(&png), Some(cap), false)
                    .await
                    .expect("decode");
                let (w, h, rgb) = jpeg_copy::ppm_pixels(&decoded).expect("ppm");
                jpeg::encode_photo(
                    rgb,
                    (w, h),
                    jpeg_copy::STILL_JPEG_QUALITY,
                    jpeg_copy::STILL_JPEG_CHROMA,
                    PhotoExtras::default(),
                )
                .expect("jpeg")
            };
            let (from, to) = (source.len() as f64, made.len() as f64);
            let _ = writeln!(
                tsv,
                "{name}\t{label}\t{:.3}\t{}\t{:.3}\t{:.3}",
                from * 8.0 / pixels,
                if label.starts_with("JPEG") {
                    "avif"
                } else {
                    "jpeg"
                },
                to * 8.0 / pixels,
                1.0 - to / from
            );
        }
        eprintln!("{name}");
        std::fs::write(out.join("skip.tsv"), &tsv).expect("tsv");
    }
    let _ = saver::MIN_SAVING;
}

/// The process's peak as zenjpeg encodes copies of rising size: each step's
/// growth is what a copy that size holds beyond the last.
async fn memory(photos: &[PathBuf]) {
    let largest = photos
        .iter()
        .max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .expect("a photo");
    let bytes = std::fs::read(largest).expect("photo");
    for mp in [8u64, 24, 50, 88] {
        let ppm = encode::still_ppm(
            Path::new("ffmpeg"),
            input(&bytes),
            Some(mp * 1_000_000),
            false,
        )
        .await
        .expect("decode");
        let before = peak_mb();
        let jpeg = tokio::task::spawn_blocking(move || {
            let (w, h, rgb) = jpeg_copy::ppm_pixels(&ppm).expect("ppm");
            jpeg::encode_photo(
                rgb,
                (w, h),
                jpeg_copy::STILL_JPEG_QUALITY,
                jpeg_copy::STILL_JPEG_CHROMA,
                PhotoExtras::default(),
            )
            .expect("jpeg")
            .len()
        })
        .await
        .expect("task");
        eprintln!(
            "{mp} MP: peak {} MB (was {before} MB, RGB {} MB), {jpeg} bytes",
            peak_mb(),
            mp * 3
        );
    }
}
