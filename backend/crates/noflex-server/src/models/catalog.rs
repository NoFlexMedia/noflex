// SPDX-License-Identifier: AGPL-3.0-only

//! The models the server knows by hash, compiled in from
//! `packaging/photo-models.toml`, `packaging/music-models.toml` and
//! `packaging/model.toml` (see `build.rs`).

use std::sync::LazyLock;

use serde::Deserialize;

/// One pinned model: a directory of files, each known by its SHA-256.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    /// The pin's directory, which names the model.
    pub dir: String,
    /// What needs it, which says when it's downloaded.
    pub feature: Feature,
    /// The Photos analysis slot it fills; `None` for any other feature's.
    pub slot: Option<String>,
    pub license: String,
    /// Where the model comes from, for people to read.
    pub source: String,
    /// Whether its terms let the server fetch it without an administrator
    /// accepting them.
    pub redistribute: bool,
    pub files: Vec<ModelFile>,
}

impl Model {
    /// Whether the server can download it at all: a gazetteer is derived
    /// at packaging time, so it only ever comes with the assets.
    pub fn fetchable(&self) -> bool {
        self.files.iter().all(|file| file.url.is_some())
    }

    pub fn file(&self, name: &str) -> Option<&ModelFile> {
        self.files.iter().find(|file| file.name == name)
    }
}

/// What a [`Model`] is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    /// Photos' analysis, wanted once a Photos library exists.
    Photos,
    /// Music's sonic analysis, wanted once a music library exists.
    Music,
    /// The works' search embedder, wanted when its plugin asks.
    Works,
}

/// One file of a [`Model`], landing as `<dir>/<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFile {
    pub name: String,
    /// Where it's pinned; `None` when it can't be downloaded.
    pub url: Option<String>,
    /// Lowercase hex.
    pub sha256: String,
}

#[derive(Deserialize)]
struct PhotoPins {
    model: Vec<PhotoPin>,
}

#[derive(Deserialize)]
struct PhotoPin {
    slot: String,
    dir: String,
    license: String,
    source: String,
    base_url: String,
    #[serde(default = "yes")]
    redistribute: bool,
    #[serde(default)]
    derive: Option<String>,
    #[serde(default)]
    places_sha256: Option<String>,
    file: Vec<FilePin>,
}

#[derive(Deserialize)]
struct MusicPins {
    model: Vec<MusicPin>,
}

#[derive(Deserialize)]
struct MusicPin {
    dir: String,
    license: String,
    source: String,
    base_url: String,
    file: Vec<FilePin>,
}

#[derive(Deserialize)]
struct EmbeddingPin {
    dir: String,
    license: String,
    source: String,
    base_url: String,
    file: Vec<FilePin>,
}

#[derive(Deserialize)]
struct FilePin {
    source: String,
    sha256: String,
}

fn yes() -> bool {
    true
}

const PHOTO_PINS: &str = include_str!(concat!(env!("OUT_DIR"), "/photo-models.toml"));
const MUSIC_PINS: &str = include_str!(concat!(env!("OUT_DIR"), "/music-models.toml"));
const EMBEDDING_PIN: &str = include_str!(concat!(env!("OUT_DIR"), "/model.toml"));

fn files(base_url: &str, files: Vec<FilePin>) -> Vec<ModelFile> {
    files
        .into_iter()
        .map(|file| ModelFile {
            name: file
                .source
                .rsplit('/')
                .next()
                .unwrap_or(&file.source)
                .to_string(),
            url: Some(format!("{base_url}/{}", file.source)),
            sha256: file.sha256.to_ascii_lowercase(),
        })
        .collect()
}

fn parse(photos: &str, music: &str, embedding: &str) -> Result<Vec<Model>, toml::de::Error> {
    let photos: PhotoPins = toml::from_str(photos)?;
    let music: MusicPins = toml::from_str(music)?;
    let embedding: EmbeddingPin = toml::from_str(embedding)?;
    let mut models: Vec<Model> = photos
        .model
        .into_iter()
        .map(|pin| {
            // A derived file is made from the pinned sources, not fetched.
            let files = match (pin.derive.as_deref(), pin.places_sha256) {
                (Some("geonames"), Some(sha256)) => vec![ModelFile {
                    name: "places.tsv".to_string(),
                    url: None,
                    sha256,
                }],
                _ => files(&pin.base_url, pin.file),
            };
            Model {
                dir: pin.dir,
                feature: Feature::Photos,
                slot: Some(pin.slot),
                license: pin.license,
                source: pin.source,
                redistribute: pin.redistribute,
                files,
            }
        })
        .collect();
    models.extend(music.model.into_iter().map(|pin| Model {
        files: files(&pin.base_url, pin.file),
        dir: pin.dir,
        feature: Feature::Music,
        slot: None,
        license: pin.license,
        source: pin.source,
        redistribute: true,
    }));
    models.push(Model {
        files: files(&embedding.base_url, embedding.file),
        dir: embedding.dir,
        feature: Feature::Works,
        slot: None,
        license: embedding.license,
        source: embedding.source,
        redistribute: true,
    });
    Ok(models)
}

static CATALOG: LazyLock<Vec<Model>> = LazyLock::new(|| {
    // The pins are compiled in, and a test parses them.
    parse(PHOTO_PINS, MUSIC_PINS, EMBEDDING_PIN).expect("packaging's model pins parse")
});

/// Every pinned model, Photos' in pin order, then music's, then the works'
/// embedder.
pub fn catalog() -> &'static [Model] {
    &CATALOG
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pins_parse_and_every_fetched_file_is_on_a_pinned_host() {
        let models = parse(PHOTO_PINS, MUSIC_PINS, EMBEDDING_PIN).expect("parse");
        assert!(models.iter().any(|m| m.dir == "siglip2-base-p16-224"));
        assert!(models.iter().any(|m| m.feature == Feature::Music));
        assert!(models.iter().any(|m| m.feature == Feature::Works));
        for model in &models {
            assert!(!model.files.is_empty(), "{} has no files", model.dir);
            for file in &model.files {
                assert_eq!(file.sha256.len(), 64, "{}/{}", model.dir, file.name);
                if let Some(url) = &file.url {
                    let url = reqwest::Url::parse(url).expect("a pinned URL");
                    assert_eq!(url.scheme(), "https");
                    let host = url.host_str().unwrap_or_default();
                    assert!(
                        super::super::fetch::pinned_host(host),
                        "{} is fetched from {host}",
                        model.dir
                    );
                }
            }
        }
        let places = models
            .iter()
            .find(|m| m.dir == "geonames")
            .expect("geonames");
        assert!(!places.fetchable());
    }
}
