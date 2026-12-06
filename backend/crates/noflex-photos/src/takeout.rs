// SPDX-License-Identifier: AGPL-3.0-only

//! Google Takeout's JSON sidecars, and finding which photo each describes.
//!
//! Takeout writes a photo's details beside it as JSON rather than into the
//! file: when it was taken, where, its description, whether it was a
//! favorite. Album folders carry a `metadata.json` naming the album. Which
//! sidecar belongs to which photo is only in the names, and Takeout mangles
//! those in several ways [`pair_sidecars`] undoes:
//!
//! - `IMG_1.JPG` → `IMG_1.JPG.json`, or since 2024
//!   `IMG_1.JPG.supplemental-metadata.json`;
//! - a sidecar's name is cut to 46 characters before `.json`, which can cut
//!   into `supplemental-metadata` (`IMG_1.JPG.supplemental-met.json`) or
//!   into the photo's own name;
//! - the second photo of a name in a folder is `IMG_1(1).JPG`, but its
//!   sidecar `IMG_1.JPG(1).json`, the counter moving past the extension;
//! - an edited copy, `IMG_1-edited.JPG` (or `-bearbeitet`, `-modifié`, …),
//!   has no sidecar of its own and shares the original's;
//! - a Live Photo's clip, `IMG_1.MP4`, shares its still's `IMG_1.HEIC.json`.

use serde::Deserialize;
use time::OffsetDateTime;

use crate::GeoPoint;

/// What a sidecar says about its photo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sidecar {
    /// The photo's name before Takeout cut or numbered it.
    pub title: Option<String>,
    pub description: Option<String>,
    /// When it was taken, to the second, in UTC.
    pub taken_at: Option<OffsetDateTime>,
    pub location: Option<GeoPoint>,
    pub favorite: bool,
    pub archived: bool,
    pub trashed: bool,
    /// What a NoFlex export adds, when it's one.
    pub noflex: Option<NoflexDetails>,
}

/// What a NoFlex export's sidecar says beyond Takeout's fields.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoflexDetails {
    /// The album folders of the export it's in.
    #[serde(default)]
    pub albums: Vec<String>,
    /// Its edit's recipe, as NoFlex stores it.
    #[serde(default)]
    pub edit: Option<serde_json::Value>,
    /// Files of the same photo beside it in its folder.
    #[serde(default)]
    pub companions: Vec<NoflexCompanion>,
    /// Whether it was in the Locked Folder.
    #[serde(default)]
    pub locked: bool,
}

/// A file a NoFlex export puts beside its photo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct NoflexCompanion {
    pub name: String,
    /// `motion` (a Live Photo's clip), `raw`, `frame` (Top Shot) or `edited`.
    pub kind: String,
}

/// What a JSON file in a Takeout is.
#[derive(Debug, Clone, PartialEq)]
pub enum TakeoutJson {
    /// A photo's details.
    Sidecar(Sidecar),
    /// An album folder's own details: its name and description.
    Album {
        title: String,
        description: Option<String>,
    },
    /// Anything else Takeout writes (print orders, shared-album comments).
    Other,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    title: Option<String>,
    description: Option<String>,
    photo_taken_time: Option<Timestamp>,
    creation_time: Option<Timestamp>,
    geo_data: Option<Geo>,
    geo_data_exif: Option<Geo>,
    #[serde(default)]
    favorited: bool,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    trashed: bool,
    noflex: Option<NoflexDetails>,
}

#[derive(Deserialize)]
struct Timestamp {
    timestamp: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Geo {
    latitude: Option<f64>,
    longitude: Option<f64>,
    altitude: Option<f64>,
}

impl Timestamp {
    fn moment(&self) -> Option<OffsetDateTime> {
        let seconds = match self.timestamp.as_ref()? {
            serde_json::Value::String(text) => text.trim().parse::<i64>().ok()?,
            serde_json::Value::Number(number) => number.as_i64()?,
            _ => return None,
        };
        // Zero is Takeout's "unknown", not 1970.
        (seconds > 0)
            .then(|| OffsetDateTime::from_unix_timestamp(seconds).ok())
            .flatten()
    }
}

impl Geo {
    fn point(&self) -> Option<GeoPoint> {
        GeoPoint::new(self.latitude?, self.longitude?, self.altitude)
    }
}

/// Read a JSON file found in a Takeout.
pub fn parse_json(bytes: &[u8]) -> TakeoutJson {
    let Ok(raw) = serde_json::from_slice::<Raw>(bytes) else {
        return TakeoutJson::Other;
    };
    let nonempty = |text: Option<String>| text.filter(|t| !t.trim().is_empty());
    if raw.photo_taken_time.is_none() && raw.creation_time.is_none() {
        return match nonempty(raw.title) {
            Some(title) => TakeoutJson::Album {
                title,
                description: nonempty(raw.description),
            },
            None => TakeoutJson::Other,
        };
    }
    TakeoutJson::Sidecar(Sidecar {
        title: nonempty(raw.title),
        description: nonempty(raw.description),
        taken_at: raw
            .photo_taken_time
            .as_ref()
            .and_then(Timestamp::moment)
            .or_else(|| raw.creation_time.as_ref().and_then(Timestamp::moment)),
        location: raw
            .geo_data
            .as_ref()
            .and_then(Geo::point)
            .or_else(|| raw.geo_data_exif.as_ref().and_then(Geo::point)),
        favorite: raw.favorited,
        archived: raw.archived,
        trashed: raw.trashed,
        noflex: raw.noflex,
    })
}

const SUPPLEMENTAL: &str = "supplemental-metadata";

/// Suffixes Google Photos gives an edited copy, by language.
const EDITED: [&str; 12] = [
    "-edited",
    "-bearbeitet",
    "-modifié",
    "-modificato",
    "-editado",
    "-bewerkt",
    "-redigeret",
    "-redigert",
    "-redigerad",
    "-muokattu",
    "-edytowane",
    "-upravené",
];

/// The shortest cut-down name taken to be a cut-down name: shorter ones
/// are other photos' names that happen to begin the same way.
const MIN_TRUNCATED: usize = 30;

/// `name` without a trailing `(n)`, and `n`.
fn split_counter(name: &str) -> (&str, Option<&str>) {
    if let Some(open) = name.strip_suffix(')').and_then(|n| n.rfind('(')) {
        let digits = &name[open + 1..name.len() - 1];
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return (&name[..open], Some(digits));
        }
    }
    (name, None)
}

fn split_extension(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, Some(extension)),
        _ => (name, None),
    }
}

/// A photo's name, read for the parts a sidecar's name is made from.
struct MediaName<'a> {
    /// Without the counter, as it was before Takeout numbered it.
    original: String,
    /// The same, before it was edited, if it's an edited copy.
    unedited: Option<String>,
    stem: &'a str,
    counter: Option<&'a str>,
}

impl<'a> MediaName<'a> {
    fn new(name: &'a str) -> Self {
        let (stem, extension) = split_extension(name);
        let (stem, counter) = split_counter(stem);
        let join = |stem: &str| match extension {
            Some(extension) => format!("{stem}.{extension}"),
            None => stem.to_string(),
        };
        let lower = stem.to_lowercase();
        let unedited = EDITED.iter().find_map(|suffix| {
            lower
                .ends_with(suffix)
                .then(|| join(&stem[..stem.len() - suffix.len()]))
        });
        Self {
            original: join(stem),
            unedited,
            stem,
            counter,
        }
    }

    /// The names it may go by in a sidecar's name, best first.
    fn originals(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.original.as_str()).chain(self.unedited.as_deref())
    }
}

/// A sidecar's name, read back into the photo name it was made from.
struct SidecarName<'a> {
    /// Before `.json`, without a counter or `supplemental-metadata`.
    base: &'a str,
    counter: Option<&'a str>,
    /// Whether some of `supplemental-metadata` was cut away with it.
    supplemental: bool,
}

impl<'a> SidecarName<'a> {
    fn new(name: &'a str) -> Option<Self> {
        let stem = name
            .strip_suffix(".json")
            .or_else(|| name.strip_suffix(".JSON"))?;
        let (stem, counter) = split_counter(stem);
        if let Some((base, tail)) = stem.rsplit_once('.')
            && !tail.is_empty()
            && SUPPLEMENTAL.starts_with(tail)
            && !base.is_empty()
        {
            return Some(Self {
                base,
                counter,
                supplemental: true,
            });
        }
        Some(Self {
            base: stem,
            counter,
            supplemental: false,
        })
    }
}

/// How well a sidecar fits a photo; higher is better, `None` not at all.
fn fit(media: &MediaName<'_>, sidecar: &SidecarName<'_>, title: Option<&str>) -> Option<u32> {
    if sidecar.counter != media.counter {
        return None;
    }
    for (rank, original) in media.originals().enumerate() {
        let bonus = if rank == 0 { 1 } else { 0 };
        if sidecar.base == original {
            return Some(40 + bonus);
        }
        if title == Some(original) {
            return Some(30 + bonus);
        }
        // Cut to fit 46 characters, into the photo's own name. Only a name
        // that long is cut; with `supplemental-metadata` it's cut at its
        // end, so this case has none of it left.
        if !sidecar.supplemental
            && sidecar.base.len() >= MIN_TRUNCATED
            && original.len() > sidecar.base.len()
            && original.starts_with(sidecar.base)
        {
            return Some(20 + bonus);
        }
    }
    // A clip shares its still's sidecar: `IMG_1.MP4` and `IMG_1.HEIC.json`.
    let (still_stem, _) = split_extension(sidecar.base);
    (still_stem == media.stem && sidecar.base != media.original).then_some(10)
}

/// For each of `media` (file names in one folder), the index into
/// `sidecars` of the one that describes it, if any. `sidecars` are the
/// folder's sidecar file names with the title each holds.
pub fn pair_sidecars(media: &[&str], sidecars: &[(&str, Option<&str>)]) -> Vec<Option<usize>> {
    let parsed: Vec<Option<SidecarName<'_>>> = sidecars
        .iter()
        .map(|(name, _)| SidecarName::new(name))
        .collect();
    media
        .iter()
        .map(|name| {
            let media = MediaName::new(name);
            parsed
                .iter()
                .zip(sidecars)
                .enumerate()
                .filter_map(|(index, (sidecar, (_, title)))| {
                    Some((fit(&media, sidecar.as_ref()?, *title)?, index))
                })
                .max_by_key(|(score, index)| (*score, std::cmp::Reverse(*index)))
                .map(|(_, index)| index)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs<'a>(media: &[&'a str], sidecars: &[&'a str]) -> Vec<(&'a str, Option<&'a str>)> {
        let with_titles: Vec<(&str, Option<&str>)> = sidecars.iter().map(|s| (*s, None)).collect();
        media
            .iter()
            .zip(pair_sidecars(media, &with_titles))
            .map(|(m, i)| (*m, i.map(|i| sidecars[i])))
            .collect()
    }

    #[test]
    fn pairs_every_naming_quirk() {
        let media = [
            "IMG_1234.JPG",
            "IMG_1234(1).JPG",
            "IMG_1234-edited.JPG",
            "IMG_1234(1)-edited.JPG",
            "PXL_20230805_123456789.jpg",
            "PXL_20230805_123456789.MP.jpg",
            "IMG_5678.HEIC",
            "IMG_5678(2).HEIC",
            "IMG_5678.MP4",
            "Screenshot_20230101-101010_Some Very Long Application Name.png",
            "Foto-modifié.jpg",
            "stray.jpg",
        ];
        let sidecars = [
            "IMG_1234.JPG.json",
            "IMG_1234.JPG(1).json",
            "PXL_20230805_123456789.jpg.supplemental-metadata.json",
            "PXL_20230805_123456789.MP.jpg.supplemental-met.json",
            "IMG_5678.HEIC.supplemental-metadata.json",
            "IMG_5678.HEIC.supplemental-metadata(2).json",
            "Screenshot_20230101-101010_Some Very Long Appl.json",
            "Foto.jpg.suppl.json",
            "metadata.json",
        ];
        assert_eq!(
            pairs(&media, &sidecars),
            vec![
                ("IMG_1234.JPG", Some("IMG_1234.JPG.json")),
                ("IMG_1234(1).JPG", Some("IMG_1234.JPG(1).json")),
                ("IMG_1234-edited.JPG", Some("IMG_1234.JPG.json")),
                ("IMG_1234(1)-edited.JPG", None),
                (
                    "PXL_20230805_123456789.jpg",
                    Some("PXL_20230805_123456789.jpg.supplemental-metadata.json")
                ),
                (
                    "PXL_20230805_123456789.MP.jpg",
                    Some("PXL_20230805_123456789.MP.jpg.supplemental-met.json")
                ),
                (
                    "IMG_5678.HEIC",
                    Some("IMG_5678.HEIC.supplemental-metadata.json")
                ),
                (
                    "IMG_5678(2).HEIC",
                    Some("IMG_5678.HEIC.supplemental-metadata(2).json")
                ),
                (
                    "IMG_5678.MP4",
                    Some("IMG_5678.HEIC.supplemental-metadata.json")
                ),
                (
                    "Screenshot_20230101-101010_Some Very Long Application Name.png",
                    Some("Screenshot_20230101-101010_Some Very Long Appl.json")
                ),
                ("Foto-modifié.jpg", Some("Foto.jpg.suppl.json")),
                ("stray.jpg", None),
            ]
        );
    }

    #[test]
    fn a_cut_down_name_is_found_by_the_title_inside() {
        let media = ["a very long name for a photo that takes many char.jpg"];
        let sidecars = [
            ("unrelated.jpg.json", Some("unrelated.jpg")),
            (
                "a very long name for a ph.json",
                Some("a very long name for a photo that takes many char.jpg"),
            ),
        ];
        assert_eq!(pair_sidecars(&media, &sidecars), vec![Some(1)]);
        // A short name that merely begins another isn't taken for a cut one.
        assert_eq!(
            pair_sidecars(&["IMG_12.jpg"], &[("IMG_1.json", None)]),
            vec![None]
        );
    }

    #[test]
    fn reads_a_sidecar() {
        let json = br#"{
            "title": "IMG_1234.JPG",
            "description": "Lighthouse",
            "imageViews": "3",
            "creationTime": { "timestamp": "1700000000", "formatted": "" },
            "photoTakenTime": { "timestamp": "1690000000", "formatted": "" },
            "geoData": { "latitude": 0.0, "longitude": 0.0, "altitude": 0.0 },
            "geoDataExif": { "latitude": 48.85, "longitude": 2.29, "altitude": 35.0 },
            "favorited": true
        }"#;
        let TakeoutJson::Sidecar(sidecar) = parse_json(json) else {
            panic!("a sidecar");
        };
        assert_eq!(sidecar.title.as_deref(), Some("IMG_1234.JPG"));
        assert_eq!(sidecar.description.as_deref(), Some("Lighthouse"));
        assert_eq!(
            sidecar.taken_at,
            Some(OffsetDateTime::from_unix_timestamp(1_690_000_000).unwrap())
        );
        assert_eq!(sidecar.location, GeoPoint::new(48.85, 2.29, Some(35.0)));
        assert!(sidecar.favorite && !sidecar.archived && !sidecar.trashed);

        let bare = br#"{ "title": "x.jpg", "description": "",
            "photoTakenTime": { "timestamp": "0" } }"#;
        let TakeoutJson::Sidecar(bare) = parse_json(bare) else {
            panic!("a sidecar");
        };
        assert_eq!(
            (bare.description, bare.taken_at, bare.location),
            (None, None, None)
        );

        assert_eq!(
            parse_json(
                br#"{ "title": "Paris 2023", "description": "", "access": "protected",
                "date": { "timestamp": "1690000000" } }"#
            ),
            TakeoutJson::Album {
                title: "Paris 2023".into(),
                description: None,
            }
        );
        // A NoFlex export's sidecar says more.
        let TakeoutJson::Sidecar(sidecar) = parse_json(
            br#"{ "title": "IMG_1.jpg", "photoTakenTime": { "timestamp": "1690000000" },
            "noflex": { "albums": ["Trip"], "edit": { "rotate": 1 },
                "companions": [{ "name": "IMG_1.MOV", "kind": "motion" }], "locked": true } }"#,
        ) else {
            panic!("a sidecar");
        };
        let noflex = sidecar.noflex.expect("its NoFlex details");
        assert_eq!(noflex.albums, ["Trip"]);
        assert_eq!(noflex.edit, Some(serde_json::json!({ "rotate": 1 })));
        assert_eq!(noflex.companions[0].kind, "motion");
        assert!(noflex.locked);
        assert_eq!(parse_json(b"[1, 2]"), TakeoutJson::Other);
        assert_eq!(parse_json(br#"{ "foo": 1 }"#), TakeoutJson::Other);
    }
}
