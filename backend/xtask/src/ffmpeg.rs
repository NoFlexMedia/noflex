// SPDX-License-Identifier: AGPL-3.0-only
//
// The ffmpeg a release bundle ships: a build from GodTamIt/ffmpeg-builds, pinned by
// `packaging/ffmpeg/prebuilt.lock`, and checked against what
// `packaging/ffmpeg/ffmpeg.toml` says NoFlex needs. See packaging/AGENTS.md.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::download;

const BUILDS: &str = "https://github.com/GodTamIt/ffmpeg-builds/releases";
const LOCK: &str = "packaging/ffmpeg/prebuilt.lock";

/// `packaging/ffmpeg/ffmpeg.toml`: what NoFlex needs from a build.
#[derive(Debug, Deserialize)]
pub struct Pin {
    target: BTreeMap<String, TargetPin>,
    required: Required,
}

#[derive(Debug, Deserialize)]
struct TargetPin {
    /// The target's name in the lock.
    build: String,
    #[serde(default)]
    encoders: Vec<String>,
    #[serde(default)]
    filters: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Required {
    encoders: Vec<String>,
    filters: Vec<String>,
    muxers: Vec<String>,
}

impl Pin {
    pub fn load(root: &Path) -> Result<Self> {
        download::read_toml(&root.join("packaging/ffmpeg/ffmpeg.toml"))
    }

    fn target(&self, target: &str) -> Result<&TargetPin> {
        self.target.get(target).with_context(|| {
            let known = self.target.keys().cloned().collect::<Vec<_>>().join(", ");
            format!("no ffmpeg for `{target}` (have: {known})")
        })
    }
}

/// `packaging/ffmpeg/prebuilt.lock`: a release's `manifest.toml`, as published.
#[derive(Debug, Deserialize)]
pub struct Lock {
    pub tag: String,
    pub targets: BTreeMap<String, LockedArchive>,
}

#[derive(Debug, Deserialize)]
pub struct LockedArchive {
    pub url: String,
    pub sha256: String,
}

impl Lock {
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(LOCK);
        if !path.exists() {
            bail!("{LOCK} is missing; run `cargo xtask ffmpeg-lock` to pin the newest build");
        }
        download::read_toml(&path)
    }
}

/// Fails unless the lock has a build for every target NoFlex ships.
pub fn check_lock(root: &Path, pin: &Pin) -> Result<Lock> {
    let lock = Lock::load(root)?;
    let missing: Vec<_> = pin
        .target
        .values()
        .filter(|t| !lock.targets.contains_key(&t.build))
        .map(|t| t.build.as_str())
        .collect();
    if !missing.is_empty() {
        bail!(
            "{LOCK} ({}) has no build for {}",
            lock.tag,
            missing.join(", ")
        );
    }
    Ok(lock)
}

/// Pins the release `tag`, or the newest, by copying its `manifest.toml` to the lock.
pub fn pull_lock(root: &Path, pin: &Pin, tag: Option<&str>) -> Result<()> {
    let url = match tag {
        Some(tag) => format!("{BUILDS}/download/{tag}/manifest.toml"),
        None => format!("{BUILDS}/latest/download/manifest.toml"),
    };
    let output = Command::new("curl")
        .args(["--fail", "--location", "--silent", "--show-error", &url])
        .output()
        .context("run curl")?;
    if !output.status.success() {
        bail!(
            "fetching {url} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let text = String::from_utf8(output.stdout)?;
    let lock: Lock = toml::from_str(&text).with_context(|| format!("parse {url}"))?;
    let path = root.join(LOCK);
    let header = "# SPDX-License-Identifier: AGPL-3.0-only\n#\n\
        # The ffmpeg build NoFlex ships: a release's manifest.toml from\n\
        # https://github.com/GodTamIt/ffmpeg-builds, written by `cargo xtask ffmpeg-lock`.\n\
        # Don't edit it; see packaging/AGENTS.md.\n\n";
    std::fs::write(&path, format!("{header}{text}"))
        .with_context(|| format!("write {}", path.display()))?;
    check_lock(root, pin)?;
    println!("==> {LOCK} now pins {}", lock.tag);
    Ok(())
}

/// Puts the locked build for `target` at `out`, downloading it into `cache` once.
pub fn fetch(root: &Path, pin: &Pin, target: &str, cache: &Path, out: &Path) -> Result<()> {
    let lock = check_lock(root, pin)?;
    let build = &pin.target(target)?.build;
    let locked = &lock.targets[build];
    let name = locked
        .url
        .rsplit('/')
        .next()
        .context("a lock url without a file name")?;
    let archive_dir = cache.join("ffmpeg");
    let archive = archive_dir.join(name);
    download::fetch(&locked.url, &locked.sha256, &archive)?;

    let unpacked = archive_dir.join("unpacked");
    let _ = std::fs::remove_dir_all(&unpacked);
    std::fs::create_dir_all(&unpacked)?;
    let mut tar = Command::new("tar");
    if name.ends_with(".zst") {
        // Not `--zstd`, which macOS's tar may lack. `-d` is ours, as bsdtar
        // runs the command as written where GNU tar adds it.
        tar.arg("--use-compress-program=zstd -d");
    }
    // A zip is for Windows, whose own tar reads it.
    let status = tar
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&unpacked)
        .status()
        .context("run tar")?;
    if !status.success() {
        bail!("could not unpack {}", archive.display());
    }
    let _ = std::fs::remove_dir_all(out);
    crate::bundle::run_cp(&unpacked.join("ffmpeg"), out)?;
    println!("==> ffmpeg {} for {target}", lock.tag);
    Ok(())
}

/// Where `cargo xtask` keeps downloads.
pub fn cache_dir(root: &Path) -> PathBuf {
    root.join("dist/cache")
}

/// Check the ffmpeg in `dir` has everything `target` requires. Runs the binary,
/// so `target` must be one this host can execute.
pub fn verify(pin: &Pin, target: &str, dir: &Path) -> Result<()> {
    let target_pin = pin.target(target)?;
    let ffmpeg = dir
        .join("bin")
        .join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
    let listing = |flag: &str| -> Result<BTreeSet<String>> {
        let output = Command::new(&ffmpeg)
            .args(["-hide_banner", flag])
            .output()
            .with_context(|| format!("run {}", ffmpeg.display()))?;
        if !output.status.success() {
            bail!("{} {flag} failed", ffmpeg.display());
        }
        Ok(listed_names(&String::from_utf8_lossy(&output.stdout)))
    };

    let mut missing = Vec::new();
    let mut check = |kind: &str, have: &BTreeSet<String>, want: &[&Vec<String>]| {
        for name in want.iter().flat_map(|list| list.iter()) {
            if !have.contains(name) {
                missing.push(format!("{kind} {name}"));
            }
        }
    };
    let required = &pin.required;
    check(
        "encoder",
        &listing("-encoders")?,
        &[&required.encoders, &target_pin.encoders],
    );
    check(
        "filter",
        &listing("-filters")?,
        &[&required.filters, &target_pin.filters],
    );
    check("muxer", &listing("-muxers")?, &[&required.muxers]);
    if !missing.is_empty() {
        bail!("{} lacks {}", ffmpeg.display(), missing.join(", "));
    }
    println!("==> {} has everything {target} requires", ffmpeg.display());
    Ok(())
}

/// The names in `ffmpeg -encoders`-style output, whose rows are flags, a name and
/// a description. The second word of every line is enough: headers and legends
/// contribute only names that nothing asks for.
fn listed_names(listing: &str) -> BTreeSet<String> {
    listing
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_names_reads_every_listing_shape() {
        let names = listed_names(
            " V....D libx264              libx264 H.264 / AVC\n\
             \x20T.. scale             V->V       Scale the input video size.\n\
             \x20 E hls             Apple HTTP Live Streaming\n",
        );
        assert!(names.contains("libx264") && names.contains("scale") && names.contains("hls"));
    }

    #[test]
    fn every_target_names_a_locked_build() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let pin = Pin::load(&root).expect("ffmpeg.toml parses");
        if root.join(LOCK).exists() {
            check_lock(&root, &pin).expect("the lock covers every target");
        }
        assert_eq!(
            pin.target("aarch64-apple-darwin").unwrap().build,
            "macos-arm64"
        );
    }
}
