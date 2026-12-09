// SPDX-License-Identifier: AGPL-3.0-only
//
// `cargo xtask <command>` task runner. Lives outside the main workspace
// build path (added as a workspace member so it's discoverable, but its
// commands invoke nested cargo processes against `plugins/<name>/`).
//
// Available commands:
//   - `plugin-build [<name>...]` — compile first-party plugins to
//     `wasm32-wasip3` components. Each embeds its own `src/manifest.toml` as
//     the `noflex:manifest` custom section. With no arguments, builds every
//     plugin under `plugins/`.
//   - `plugin-dev <name>` — same as plugin-build, then symlinks the
//     output into `$XDG_CONFIG_HOME/noflex/plugins/` so the running
//     server picks it up via hot-reload (a copy where Windows refuses).
//   - `ffmpeg-fetch <target> <out>` — download the ffmpeg build the lock pins.
//   - `ffmpeg-verify <target> <dir>` — check an ffmpeg has what we require.
//   - `ffmpeg-lock [<tag> | --check]` — pin an ffmpeg-builds release.
//   - `model-fetch <assets_dir>` — download the pinned embedding model,
//     Photos' models and gazetteer, and music's models.
//   - `bundle <target>` — assemble a release bundle under `dist/`.
//   - `third-party check|sync|source <out>` — the third-party code the apps
//     ship, as `packaging/third-party/apps.toml` records it.

mod bundle;
mod download;
mod ffmpeg;
mod photo_models;
mod third_party;

use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

// Tier 2 since Rust 1.100: stable, no `-Z build-std` needed.
const WASI_TARGET: &str = "wasm32-wasip3";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("plugin-build") => plugin_build(&args[1..]),
        Some("plugin-dev") => plugin_dev(&args[1..]),
        Some("ffmpeg-fetch") => ffmpeg_command(&args[1..], |root, pin, target, dir| {
            ffmpeg::fetch(root, pin, target, &ffmpeg::cache_dir(root), dir)
        }),
        Some("ffmpeg-lock") => ffmpeg_lock(&args[1..]),
        Some("ffmpeg-verify") => ffmpeg_command(&args[1..], |_, pin, target, dir| {
            ffmpeg::verify(pin, target, dir)
        }),
        Some("model-fetch") => model_fetch(&args[1..]),
        Some("bundle") => bundle_command(&args[1..]),
        Some("third-party") => third_party_command(&args[1..]),
        Some(other) => {
            eprintln!("xtask: unknown command `{other}`");
            print_help();
            return ExitCode::from(2);
        }
        None => {
            print_help();
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    eprintln!(
        r#"xtask — NoFlex repo-local task runner

USAGE:
    cargo xtask <command> [args...]

COMMANDS:
    plugin-build [<name>...]   Build first-party WASM plugins. With no
                               arguments builds everything under plugins/.
    plugin-dev <name>          Build a plugin and symlink it into the
                               user plugin dir for hot-reload pickup.
    ffmpeg-fetch <target> <out>
                               Download the ffmpeg build
                               packaging/ffmpeg/prebuilt.lock pins.
    ffmpeg-lock [<tag> | --check]
                               Pin GodTamIt/ffmpeg-builds' release <tag>, or
                               its newest; --check fails if the lock lacks a
                               target.
    ffmpeg-verify <target> <dir>
                               Check the ffmpeg in <dir> has every encoder,
                               filter and muxer that target requires.
    model-fetch <assets_dir>   Download the embedding model pinned in
                               packaging/model.toml, Photos' models in
                               packaging/photo-models.toml and music's in
                               packaging/music-models.toml, checking their
                               hashes, and derive Photos' gazetteer.
    bundle <target> [--ffmpeg <dir>] [--web <dir>] [--profile <profile>]
                               Assemble dist/noflex-<target>/ and its archive:
                               the server, plugins, ffmpeg, ONNX Runtime and the
                               model. ffmpeg is the locked build unless --ffmpeg
                               names another; --web reuses a built web client.
    third-party check          Check packaging/third-party/apps.toml against
                               the app's media_kit and the license assets.
    third-party sync           Write the apps' license assets from it.
    third-party source <out>   Gather the pinned sources it names into <out>.

Requires the `wasm32-wasip3` rustc target and `wasm-tools` on PATH (both
provided by `nix develop`)."#
    );
}

fn third_party_command(args: &[String]) -> Result<()> {
    let root = checkout_root()?;
    match args {
        [command] if command == "check" => third_party::check(&root),
        [command] if command == "sync" => third_party::sync(&root),
        [command, out] if command == "source" => third_party::source(&root, Path::new(out)),
        _ => bail!("expected check, sync, or source <out>"),
    }
}

fn ffmpeg_lock(args: &[String]) -> Result<()> {
    let root = checkout_root()?;
    let pin = ffmpeg::Pin::load(&root)?;
    match args {
        [flag] if flag == "--check" => {
            let lock = ffmpeg::check_lock(&root, &pin)?;
            println!("==> packaging/ffmpeg/prebuilt.lock pins {}", lock.tag);
            Ok(())
        }
        [] => ffmpeg::pull_lock(&root, &pin, None),
        [tag] => ffmpeg::pull_lock(&root, &pin, Some(tag)),
        _ => bail!("expected [<tag> | --check]"),
    }
}

/// Runs an ffmpeg subcommand taking `<target> <dir>`.
fn ffmpeg_command(
    args: &[String],
    run: impl FnOnce(&Path, &ffmpeg::Pin, &str, &Path) -> Result<()>,
) -> Result<()> {
    let [target, dir] = args else {
        bail!("expected <target> <dir>");
    };
    let root = checkout_root()?;
    run(&root, &ffmpeg::Pin::load(&root)?, target, Path::new(dir))
}

fn model_fetch(args: &[String]) -> Result<()> {
    let [assets] = args else {
        bail!("expected <assets_dir>");
    };
    let root = checkout_root()?;
    let assets = Path::new(assets);
    bundle::model_fetch(&root, assets)?;
    photo_models::fetch_all(
        &root,
        assets,
        &env::temp_dir().join("noflex-model-sources"),
        false,
    )
}

fn bundle_command(args: &[String]) -> Result<()> {
    let Some((target, rest)) = args.split_first() else {
        bail!("expected <target>");
    };
    let mut options = bundle::BundleOptions {
        target: target.clone(),
        ffmpeg_dir: None,
        web_dir: None,
        profile: "release".to_string(),
    };
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        let value = rest
            .next()
            .with_context(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--ffmpeg" => options.ffmpeg_dir = Some(PathBuf::from(value)),
            "--web" => options.web_dir = Some(PathBuf::from(value)),
            "--profile" => options.profile = value.clone(),
            other => bail!("unknown option `{other}`"),
        }
    }
    bundle::bundle(&checkout_root()?, &options)
}

/// The directory holding `packaging/`, one level above the Cargo workspace that
/// [`repo_root`] finds.
fn checkout_root() -> Result<PathBuf> {
    Ok(repo_root()?
        .parent()
        .context("the Cargo workspace has no parent")?
        .to_path_buf())
}

fn plugin_build(names: &[String]) -> Result<()> {
    let plugins = discover_plugins()?;
    let targets: Vec<&PluginDef> = if names.is_empty() {
        plugins.iter().collect()
    } else {
        names
            .iter()
            .map(|n| {
                plugins
                    .iter()
                    .find(|p| &p.crate_name == n || &p.plugin_id == n)
                    .ok_or_else(|| anyhow::anyhow!("no plugin named `{n}` under plugins/"))
            })
            .collect::<Result<Vec<_>>>()?
    };

    for plugin in targets {
        println!("==> building {} ({})", plugin.crate_name, WASI_TARGET);
        let status = Command::new("cargo")
            .args([
                "build",
                "--release",
                "--target",
                WASI_TARGET,
                "--manifest-path",
            ])
            .arg(&plugin.manifest_path)
            // From the plugin's own directory, so its `.cargo/config.toml`
            // applies.
            .current_dir(
                plugin
                    .manifest_path
                    .parent()
                    .context("a plugin manifest has a parent")?,
            )
            .status()
            .with_context(|| format!("invoke cargo for {}", plugin.crate_name))?;
        if !status.success() {
            bail!("cargo build failed for {}", plugin.crate_name);
        }

        // The manifest is embedded by the plugin source itself via
        // `#[link_section = "noflex:manifest"]` on a static byte array
        // backed by `manifest.toml`. No post-build step is needed.
        let wasm = plugin.output_wasm()?;
        println!("   {}", wasm.display());
    }

    Ok(())
}

fn plugin_dev(names: &[String]) -> Result<()> {
    if names.is_empty() {
        bail!("plugin-dev requires a plugin name");
    }
    plugin_build(names)?;

    let plugins = discover_plugins()?;
    let user_dir = user_plugin_dir()?;
    std::fs::create_dir_all(&user_dir)
        .with_context(|| format!("create user plugin dir {}", user_dir.display()))?;
    for name in names {
        let plugin = plugins
            .iter()
            .find(|p| &p.crate_name == name || &p.plugin_id == name)
            .ok_or_else(|| anyhow::anyhow!("no plugin named `{name}` under plugins/"))?;
        let wasm = plugin.output_wasm()?;
        let dest = user_dir.join(format!("{}.wasm", plugin.plugin_id));
        let _ = std::fs::remove_file(&dest);
        link_or_copy(&wasm, &dest)?;
    }
    Ok(())
}

/// Symlinks `dest` to `wasm`, so a rebuild reaches the server without rerunning
/// this. Windows lets only an administrator or Developer Mode make symlinks, so
/// there a refused one falls back to a copy, which the next `plugin-dev` refreshes.
fn link_or_copy(wasm: &Path, dest: &Path) -> Result<()> {
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(wasm, dest);
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(wasm, dest);
    match linked {
        Ok(()) => println!("==> linked {} -> {}", dest.display(), wasm.display()),
        Err(_) if cfg!(windows) => {
            std::fs::copy(wasm, dest)
                .with_context(|| format!("copy {} to {}", wasm.display(), dest.display()))?;
            println!("==> copied {} to {}", wasm.display(), dest.display());
        }
        Err(e) => {
            return Err(e)
                .with_context(|| format!("symlink {} -> {}", wasm.display(), dest.display()));
        }
    }
    Ok(())
}

/// The user tier of the server's plugin search path: `$XDG_CONFIG_HOME/noflex/plugins`, or
/// `.config/noflex/plugins` in the home directory, on every platform, as
/// `user_config_dir` in `noflex-server/src/config.rs` resolves it.
fn user_plugin_dir() -> Result<PathBuf> {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| directories::UserDirs::new().map(|u| u.home_dir().join(".config")))
        .context("no XDG_CONFIG_HOME or home directory to put the plugin in")?;
    Ok(config.join("noflex").join("plugins"))
}

#[derive(Debug)]
struct PluginDef {
    crate_name: String,
    manifest_path: PathBuf,
    target_dir_relative: PathBuf,
    plugin_id: String,
}

impl PluginDef {
    fn output_wasm(&self) -> Result<PathBuf> {
        // Per-plugin cargo invocations write to `<plugin>/target/<triple>/release/<name>.wasm`.
        let parent = self
            .manifest_path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("plugin manifest has no parent"))?;
        let wasm = parent.join(&self.target_dir_relative);
        if !wasm.is_file() {
            bail!(
                "expected wasm at {} after build — did the cargo step succeed?",
                wasm.display()
            );
        }
        Ok(wasm)
    }
}

/// The one manifest field xtask needs: the name the server loads a plugin by.
#[derive(Debug, Deserialize)]
struct EmbeddedManifest {
    plugin_id: String,
}

fn discover_plugins() -> Result<Vec<PluginDef>> {
    let plugins_dir = repo_root()?.join("plugins");
    let mut out = Vec::new();
    let entries = std::fs::read_dir(&plugins_dir)
        .with_context(|| format!("read plugins dir {}", plugins_dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let cargo_toml = path.join("Cargo.toml");
        if !cargo_toml.is_file() {
            continue;
        }
        let raw = std::fs::read_to_string(&cargo_toml)
            .with_context(|| format!("read {}", cargo_toml.display()))?;
        let parsed: CrateToml =
            toml::from_str(&raw).with_context(|| format!("parse {}", cargo_toml.display()))?;
        let crate_name = parsed.package.name.clone();
        let manifest_toml = path.join("src/manifest.toml");
        let manifest: EmbeddedManifest = toml::from_str(
            &std::fs::read_to_string(&manifest_toml)
                .with_context(|| format!("read {}", manifest_toml.display()))?,
        )
        .with_context(|| format!("parse {}", manifest_toml.display()))?;
        let target_subpath: PathBuf = format!(
            "target/{}/release/{}.wasm",
            WASI_TARGET,
            crate_name.replace('-', "_")
        )
        .into();
        out.push(PluginDef {
            crate_name,
            manifest_path: cargo_toml,
            target_dir_relative: target_subpath,
            plugin_id: manifest.plugin_id,
        });
    }
    Ok(out)
}

fn repo_root() -> Result<PathBuf> {
    // xtask runs from the repo root via `cargo xtask`, so CARGO_MANIFEST_DIR
    // points at xtask/. Step up one.
    let manifest_dir = env::var("CARGO_MANIFEST_DIR")
        .context("CARGO_MANIFEST_DIR unset (run via `cargo xtask`)")?;
    PathBuf::from(manifest_dir)
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow::anyhow!("CARGO_MANIFEST_DIR has no parent"))
}

#[derive(Debug, Deserialize)]
struct CrateToml {
    package: CratePackage,
}

#[derive(Debug, Deserialize)]
struct CratePackage {
    name: String,
}
