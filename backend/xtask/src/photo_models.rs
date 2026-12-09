// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos' models and gazetteer, pinned in `packaging/photo-models.toml`, and
// music's, pinned in `packaging/music-models.toml` the same way.

use std::{
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::download::{fetch, read_toml, sha256};

#[derive(Debug, Deserialize)]
struct Pins {
    model: Vec<Pin>,
}

#[derive(Debug, Deserialize)]
struct Pin {
    dir: String,
    base_url: String,
    #[serde(default)]
    derive: Option<String>,
    #[serde(default)]
    places_sha256: Option<String>,
    file: Vec<File>,
}

#[derive(Debug, Deserialize)]
struct File {
    source: String,
    sha256: String,
}

/// Downloads every pinned model into `assets/<dir>/`, and derives the
/// gazetteer from GeoNames' files, which wait in `cache`. A release bundle
/// carries only the gazetteer: the server downloads the models the first
/// time Photos or music needs them, and can't derive the gazetteer itself.
pub fn fetch_all(root: &Path, assets: &Path, cache: &Path, for_bundle: bool) -> Result<()> {
    let photos: Pins = read_toml(&root.join("packaging/photo-models.toml"))?;
    let music: Pins = read_toml(&root.join("packaging/music-models.toml"))?;
    for pin in photos.model.iter().chain(&music.model) {
        if for_bundle && pin.derive.is_none() {
            continue;
        }
        match pin.derive.as_deref() {
            Some("geonames") => geonames(root, pin, assets, cache)?,
            Some(other) => bail!("{}: no derivation called `{other}`", pin.dir),
            None => {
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
            }
        }
    }
    Ok(())
}

/// `places.tsv` from countries, regions and cities, by
/// `packaging/geonames/derive.awk`, as the flake derives it.
fn geonames(root: &Path, pin: &Pin, assets: &Path, cache: &Path) -> Result<()> {
    let want = pin
        .places_sha256
        .as_deref()
        .context("geonames: no places_sha256")?;
    let out = assets.join(&pin.dir).join("places.tsv");
    if out.is_file() && sha256(&out)? == want {
        return Ok(());
    }
    let mut sources = Vec::new();
    for file in &pin.file {
        let name = file.source.rsplit('/').next().context("an empty path")?;
        let dest = cache.join("geonames").join(name);
        fetch(
            &format!("{}/{}", pin.base_url, file.source),
            &file.sha256,
            &dest,
        )?;
        sources.push(dest);
    }
    let [countries, regions, cities] = sources.as_slice() else {
        bail!("geonames: expected countries, regions and cities");
    };
    std::fs::create_dir_all(out.parent().context("no assets dir")?)?;
    let unzip = Command::new("unzip")
        .arg("-p")
        .arg(cities)
        .stdout(Stdio::piped())
        .spawn()
        .context("run unzip")?;
    let output = std::fs::File::create(&out)?;
    let status = Command::new("awk")
        .env("LC_ALL", "C")
        .arg("-f")
        .arg(root.join("packaging/geonames/derive.awk"))
        .arg(countries)
        .arg(regions)
        .arg("-")
        .stdin(unzip.stdout.context("unzip's output")?)
        .stdout(output)
        .status()
        .context("run awk")?;
    if !status.success() {
        bail!("deriving places.tsv failed");
    }
    let got = sha256(&out)?;
    if got != want {
        bail!("places.tsv derived as {got}, but packaging/photo-models.toml pins {want}");
    }
    Ok(())
}
