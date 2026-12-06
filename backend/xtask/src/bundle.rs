// SPDX-License-Identifier: AGPL-3.0-only
//
// Assembles a release bundle: the server and everything it would otherwise need
// from the host, laid out as `noflex_core::bundle` looks for it.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::{
    discover_plugins,
    download::{fetch, read_toml},
    ffmpeg,
};

#[derive(Debug, Deserialize)]
struct ModelPin {
    base_url: String,
    dir: String,
    file: Vec<ModelFile>,
}

#[derive(Debug, Deserialize)]
struct ModelFile {
    source: String,
    sha256: String,
}

/// `packaging/onnxruntime.toml`: a NuGet package, and each target's runtime
/// identifier in it.
#[derive(Debug, Deserialize)]
struct RuntimePin {
    url: String,
    sha256: String,
    target: std::collections::BTreeMap<String, String>,
    windows: WindowsRuntime,
}

/// The DirectML build Windows bundles take instead.
#[derive(Debug, Deserialize)]
struct WindowsRuntime {
    url: String,
    sha256: String,
    directml_url: String,
    directml_sha256: String,
    directml_library: std::collections::BTreeMap<String, String>,
}

/// `packaging/accelerators.toml`, as much as a bundle needs.
#[derive(Debug, Deserialize)]
struct AcceleratorPins {
    pack: Vec<AcceleratorPin>,
}

#[derive(Debug, Deserialize)]
struct AcceleratorPin {
    id: String,
    name: String,
    license: String,
    dir: String,
    build: Vec<AcceleratorBuild>,
}

#[derive(Debug, Deserialize)]
struct AcceleratorBuild {
    target: String,
    url: String,
    sha256: String,
    #[serde(default)]
    bundled: bool,
}

/// Downloads the pinned embedding model into `assets`.
pub fn model_fetch(root: &Path, assets: &Path) -> Result<()> {
    let pin: ModelPin = read_toml(&root.join("packaging/model.toml"))?;
    for file in &pin.file {
        let name = file
            .source
            .rsplit('/')
            .next()
            .context("a model file has an empty path")?;
        fetch(
            &format!("{}/{}", pin.base_url, file.source),
            &file.sha256,
            &assets.join(&pin.dir).join(name),
        )?;
    }
    Ok(())
}

/// Unpacks the pinned ONNX Runtime's shared libraries for `target` into
/// `out/lib`, keeping its license. The package's import libraries and the other
/// platforms' builds stay behind.
fn runtime_fetch(root: &Path, target: &str, cache: &Path, out: &Path) -> Result<()> {
    let pin: RuntimePin = read_toml(&root.join("packaging/onnxruntime.toml"))?;
    let rid = pin
        .target
        .get(target)
        .with_context(|| format!("no ONNX Runtime pinned for `{target}`"))?;
    let windows = target.contains("windows");
    let (url, sha256) = if windows {
        (&pin.windows.url, &pin.windows.sha256)
    } else {
        (&pin.url, &pin.sha256)
    };
    let name = url
        .rsplit('/')
        .next()
        .context("the ONNX Runtime url has no file name")?;
    let archive = cache.join(name);
    fetch(url, sha256, &archive)?;
    let unpacked = cache.join("onnxruntime-unpacked");
    let _ = std::fs::remove_dir_all(&unpacked);
    std::fs::create_dir_all(&unpacked)?;
    unzip(&archive, &unpacked)?;
    std::fs::create_dir_all(out.join("lib"))?;
    let native = unpacked.join("runtimes").join(rid).join("native");
    for entry in std::fs::read_dir(&native).with_context(|| format!("read {}", native.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let shared = name.contains(".so") || name.ends_with(".dylib") || name.ends_with(".dll");
        if entry.file_type()?.is_dir() || !shared {
            continue;
        }
        std::fs::copy(entry.path(), out.join("lib").join(entry.file_name()))?;
    }
    std::fs::copy(unpacked.join("LICENSE"), out.join("LICENSE"))?;
    let _ = std::fs::remove_dir_all(&unpacked);
    if windows {
        directml_fetch(&pin.windows, target, cache, out)?;
    }
    Ok(())
}

/// DirectML's library, beside the server, where Windows finds what ONNX
/// Runtime's DirectML build loads; its license in `onnxruntime/`.
fn directml_fetch(pin: &WindowsRuntime, target: &str, cache: &Path, out: &Path) -> Result<()> {
    let library = pin
        .directml_library
        .get(target)
        .with_context(|| format!("no DirectML pinned for `{target}`"))?;
    let name = pin
        .directml_url
        .rsplit('/')
        .next()
        .context("the DirectML url has no file name")?;
    let archive = cache.join(name);
    fetch(&pin.directml_url, &pin.directml_sha256, &archive)?;
    let unpacked = cache.join("directml-unpacked");
    let _ = std::fs::remove_dir_all(&unpacked);
    std::fs::create_dir_all(&unpacked)?;
    unzip(&archive, &unpacked)?;
    let bundle = out.parent().context("the runtime folder has no parent")?;
    std::fs::copy(unpacked.join(library), bundle.join("DirectML.dll"))?;
    std::fs::copy(
        unpacked.join("LICENSE.txt"),
        out.join("DirectML-LICENSE.txt"),
    )?;
    let _ = std::fs::remove_dir_all(&unpacked);
    Ok(())
}

/// Unpacks the accelerator packs a bundle for `target` carries into
/// `out/<id>/`, each the package directory of its wheel with the wheel's
/// licenses, and none of its Python. Returns each pack's name and license.
fn accelerators_fetch(
    root: &Path,
    target: &str,
    cache: &Path,
    out: &Path,
) -> Result<Vec<(String, String)>> {
    let pins: AcceleratorPins = read_toml(&root.join("packaging/accelerators.toml"))?;
    let mut bundled = Vec::new();
    for pack in pins.pack {
        let Some(build) = pack.build.iter().find(|b| b.target == target && b.bundled) else {
            continue;
        };
        let name = build
            .url
            .rsplit('/')
            .next()
            .context("an accelerator url has no file name")?;
        let archive = cache.join("accelerators").join(name);
        fetch(&build.url, &build.sha256, &archive)?;
        let unpacked = cache.join("accelerator-unpacked");
        let _ = std::fs::remove_dir_all(&unpacked);
        std::fs::create_dir_all(&unpacked)?;
        unzip(&archive, &unpacked)?;
        let dest = out.join(&pack.id);
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::create_dir_all(&dest)?;
        for entry in std::fs::read_dir(unpacked.join(&pack.dir))? {
            let entry = entry?;
            let file = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type()?.is_dir() || file.ends_with(".py") {
                continue;
            }
            std::fs::copy(entry.path(), dest.join(&file))?;
        }
        for entry in std::fs::read_dir(&unpacked)? {
            let licenses = entry?.path().join("licenses");
            if licenses.is_dir() {
                for license in std::fs::read_dir(licenses)? {
                    let license = license?;
                    std::fs::copy(license.path(), dest.join(license.file_name()))?;
                }
            }
        }
        // What the server checks a downloaded pack against, so a bundled one
        // reads the same.
        std::fs::write(dest.join(".pack-sha256"), &build.sha256)?;
        let _ = std::fs::remove_dir_all(&unpacked);
        bundled.push((pack.name, pack.license));
    }
    Ok(bundled)
}

/// Unpacks a zip with the host's own tool: Windows' and macOS's `tar` are bsdtar,
/// which reads zips, and GNU tar can't, so Linux takes `unzip`.
fn unzip(archive: &Path, into: &Path) -> Result<()> {
    let mut command = if cfg!(target_os = "linux") {
        let mut unzip = Command::new("unzip");
        unzip.args(["-q", "-o"]).arg(archive).arg("-d").arg(into);
        unzip
    } else {
        let mut tar = Command::new("tar");
        tar.arg("-xf").arg(archive).arg("-C").arg(into);
        tar
    };
    let status = command.status().context("run unzip")?;
    if !status.success() {
        bail!("could not unpack {}", archive.display());
    }
    Ok(())
}

/// `cp -P`, because a library's symlinks have to stay symlinks.
pub(crate) fn run_cp(from: &Path, to: &Path) -> Result<()> {
    let status = Command::new("cp")
        .args(["-RP"])
        .arg(from)
        .arg(to)
        .status()
        .context("run cp")?;
    if !status.success() {
        bail!("could not copy {} to {}", from.display(), to.display());
    }
    Ok(())
}

/// Options for [`bundle`].
pub struct BundleOptions {
    pub target: String,
    /// Another ffmpeg than the locked build.
    pub ffmpeg_dir: Option<PathBuf>,
    /// Embed this build of the web client rather than building one, so every
    /// platform's bundle serves the same one.
    pub web_dir: Option<PathBuf>,
    /// Cargo profile for the server. Release takes minutes of link-time
    /// optimization, which a layout check doesn't need.
    pub profile: String,
}

/// Builds `dist/noflex-<target>/` and its `.tar.zst`, or `.zip` for Windows. Linux
/// targets link through cargo-zigbuild against glibc 2.28, matching the ffmpeg
/// build, because a binary linked in the Nix shell would only run on a machine with
/// that Nix store. macOS and Windows targets need their own toolchains, and so
/// their own runners: see `release.yml` and `macos.yml` in `.github/workflows/`.
pub fn bundle(root: &Path, options: &BundleOptions) -> Result<()> {
    let target = options.target.as_str();
    let dist = root.join("dist");
    let cache = dist.join("cache");
    let out = dist.join(format!("noflex-{target}"));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out)?;
    std::fs::create_dir_all(&cache)?;

    let web_dir = match &options.web_dir {
        Some(dir) => std::path::absolute(dir)?,
        None => {
            println!("==> building the web client");
            let web = root.join("web");
            run_in(&web, "npm", &["ci", "--no-audit", "--no-fund"])?;
            run_in(&web, "npm", &["run", "build"])?;
            web.join("build")
        }
    };

    println!("==> building noflex-server for {target}");
    let backend = root.join("backend");
    let linux = target.contains("linux");
    let cargo_target = if linux {
        format!("{target}.2.28")
    } else {
        target.to_string()
    };
    let subcommand = if linux { "zigbuild" } else { "build" };
    let status = Command::new("cargo")
        .current_dir(&backend)
        .args([subcommand, "-p", "noflex-server", "--target", &cargo_target])
        .args(["--profile", &options.profile])
        .env("NOFLEX_WEB_DIR", &web_dir)
        .status()
        .context("run cargo")?;
    if !status.success() {
        bail!("building noflex-server failed");
    }
    let profile_dir = match options.profile.as_str() {
        "dev" => "debug",
        other => other,
    };
    let exe = format!("noflex-server{}", exe_suffix(target));
    run_cp(
        &backend
            .join("target")
            .join(target)
            .join(profile_dir)
            .join(&exe),
        &out.join(&exe),
    )?;

    println!("==> building plugins");
    crate::plugin_build(&[])?;
    let plugins = out.join("plugins");
    std::fs::create_dir_all(&plugins)?;
    for plugin in discover_plugins()? {
        std::fs::copy(
            plugin.output_wasm()?,
            plugins.join(format!("{}.wasm", plugin.plugin_id)),
        )?;
    }

    let ffmpeg_dest = out.join("ffmpeg");
    let pin = ffmpeg::Pin::load(root)?;
    match &options.ffmpeg_dir {
        Some(dir) => run_cp(dir, &ffmpeg_dest)?,
        None => ffmpeg::fetch(root, &pin, target, &cache, &ffmpeg_dest)?,
    }
    if target == host_target() {
        ffmpeg::verify(&pin, target, &ffmpeg_dest)?;
    } else {
        println!("==> not verifying ffmpeg: {target} doesn't run here");
    }

    runtime_fetch(root, target, &cache, &out.join("onnxruntime"))?;
    let accelerators =
        accelerators_fetch(root, target, &cache, &out.join("onnxruntime/accelerators"))?;
    // Fetched once into the cache, then copied: it's the slow part of a rebuild.
    // Not `assets`, which once held Photos' models as well.
    let model_cache = cache.join("bundle-assets");
    model_fetch(root, &model_cache)?;
    crate::photo_models::fetch_all(root, &model_cache, &cache, true)?;
    run_cp(&model_cache, &out.join("assets"))?;

    if linux {
        let service = out.join("linux");
        std::fs::create_dir_all(&service)?;
        for file in LINUX_SERVICE {
            std::fs::copy(root.join("packaging/linux").join(file), service.join(file))?;
        }
    }

    std::fs::copy(root.join("LICENSE"), out.join("LICENSE"))?;
    let mut notice = NOTICE.to_string();
    for (name, license) in &accelerators {
        notice.push_str(&format!(
            "  onnxruntime/accelerators/  {name}, {license} (its folder holds the license).\n"
        ));
    }
    if target.contains("windows") {
        notice.push_str(
            "  DirectML.dll   DirectML, Microsoft's license (onnxruntime/DirectML-LICENSE.txt).\n",
        );
    }
    std::fs::write(out.join("README.txt"), notice)?;

    let mut tar = Command::new("tar");
    tar.current_dir(&dist);
    let archive = if target.contains("windows") {
        // Windows' own tar, which Command finds before Git's, writes zips.
        let archive = format!("noflex-{target}.zip");
        tar.args(["-a", "-cf", &archive]);
        archive
    } else {
        let archive = format!("noflex-{target}.tar.zst");
        // Not `--zstd`, which macOS's tar may lack.
        tar.args(["--use-compress-program=zstd", "-cf", &archive]);
        archive
    };
    let status = tar
        .arg(format!("noflex-{target}"))
        .status()
        .context("run tar")?;
    if !status.success() {
        bail!("could not archive the bundle");
    }
    println!("==> {}", dist.join(archive).display());
    Ok(())
}

/// What runs a Linux bundle as a system service, from `packaging/linux/`.
const LINUX_SERVICE: [&str; 3] = ["noflex.service", "noflex.sysusers", "config.toml"];

const NOTICE: &str = "\
NoFlex, AGPL-3.0-only: https://github.com/NoFlexMedia/noflex

Run ./noflex-server, then open http://127.0.0.1:28793. docs/PACKAGING.md in the
source explains what each hardware accelerator needs from this machine, and
docs/DEPLOYMENT.md how to run this as a service, with what's in linux/ on Linux.

Third-party software in this bundle, under its own license:

  ffmpeg/        FFmpeg, GPL-3.0 (ffmpeg/LICENSE.txt). ffmpeg/SOURCE.txt says
                 where its source and that of every library in it are.
  onnxruntime/   ONNX Runtime, MIT (onnxruntime/LICENSE).
  assets/        EmbeddingGemma 2, Apache-2.0, as packaged by the export named in
                 packaging/model.toml, and places from GeoNames
                 (https://www.geonames.org), CC BY 4.0. Photos' models aren't
                 here: the server downloads each from the source
                 packaging/photo-models.toml pins, under the license it names,
                 the first time Photos needs it.
";

fn run_in(dir: &Path, program: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(program)
        .current_dir(dir)
        .args(args)
        .status()
        .with_context(|| format!("run {program}"))?;
    if !status.success() {
        bail!("{program} {} failed", args.join(" "));
    }
    Ok(())
}

fn exe_suffix(target: &str) -> &'static str {
    if target.contains("windows") {
        ".exe"
    } else {
        ""
    }
}

fn host_target() -> String {
    let (arch, os) = (std::env::consts::ARCH, std::env::consts::OS);
    match os {
        "macos" => format!("{arch}-apple-darwin"),
        "windows" => format!("{arch}-pc-windows-msvc"),
        _ => format!("{arch}-unknown-linux-gnu"),
    }
}
