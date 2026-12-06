// SPDX-License-Identifier: AGPL-3.0-only

//! A whole library as one zip, laid out the way Google Takeout lays out
//! Google Photos, so it reads back as a Takeout here and elsewhere.
//!
//! - `Photos from YYYY/` holds each photo or video taken that year (where
//!   it was taken), as it's kept: its original, or its optimized copy once
//!   that's all there is. Beside it are its companions, named after it: a
//!   Live Photo's clip, the RAW it was shot with, its edit as
//!   `name (edited).jpg`, and its Top Shot frames when they aren't inside
//!   the original. Then its sidecar, `name.json`: Takeout's fields, and a
//!   `noflex` block with what Takeout has no field for.
//! - Each of the owner's albums is a folder holding its `metadata.json`;
//!   its photos aren't copied in, as Takeout does, since a sidecar names
//!   the albums its photo is in.
//! - Locked Folder photos, when it's open, are in `Locked Folder/`, and
//!   their sidecars say so, so an import leaves them out rather than bring
//!   them back where anyone opening the library sees them.

use std::collections::{HashMap, HashSet};

use noflex_auth::Principal;
use noflex_core::{AlbumId, WorkId};
use noflex_photos::strip::StripLevel;
use noflex_storage::{PhotoAsset, PhotoFile, PhotoFileOrigin, PhotoFileRole};
use serde_json::{Map, Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::{
    ingest::{IngestError, media_file_id},
    vault::PhotoVault,
    zip::{Item, Ticket, cleanable, strip_for, taken_locally, unique_name},
};

/// The folder a photo taken in `year` goes in.
fn year_folder(year: i32) -> String {
    format!("Photos from {year}")
}

const LOCKED_FOLDER: &str = "Locked Folder";

/// A folder name for an album titled `title`: no path separators, and none
/// of a year's or the Locked Folder's names, which `taken` already holds.
fn album_folder(taken: &mut HashSet<String>, title: &str) -> String {
    unique_name(taken, title.trim().trim_matches('.'))
}

/// The extension a file of `mime` is kept under, or `fallback`.
fn extension_of(mime: &str, fallback: &str) -> String {
    noflex_photos::formats::format_of_mime(mime)
        .map_or_else(|| fallback.to_string(), |f| f.extension.to_string())
}

/// Of `files`, the one of `role` to export: an upload while it's kept, else
/// the copy kept in its place.
fn best(files: &[PhotoFile], role: PhotoFileRole) -> Option<&PhotoFile> {
    [
        PhotoFileOrigin::Upload,
        PhotoFileOrigin::Optimized,
        PhotoFileOrigin::Extracted,
    ]
    .into_iter()
    .find_map(|origin| {
        files
            .iter()
            .find(|file| file.role == role && file.origin == origin)
    })
}

/// A companion of a photo in the export, as its sidecar lists it.
struct Companion {
    name: String,
    kind: &'static str,
}

/// Everything `ticket` exports for `principal`, in order: every photo the
/// ticket names that's still theirs to export, with its companions and
/// sidecar, then a `metadata.json` per album.
///
/// # Errors
/// Reading the store or a sealed file failed.
pub(super) async fn export_items(
    vault: &PhotoVault,
    principal: Principal,
    ticket: &Ticket,
) -> Result<Vec<Item>, IngestError> {
    let storage = &vault.storage;
    let Some(library) = storage.photo_library_of(principal.user_id).await? else {
        return Ok(Vec::new());
    };
    let wanted: HashSet<WorkId> = ticket.works.iter().copied().collect();
    let mut assets: Vec<PhotoAsset> = storage
        .photo_library_assets(library.library_id)
        .await?
        .into_iter()
        .filter(|asset| wanted.contains(&asset.work_id))
        .collect();
    let mut locked: Vec<PhotoAsset> = storage
        .locked_photo_assets(library.library_id)
        .await?
        .into_iter()
        .filter(|asset| asset.trashed_at.is_none() && wanted.contains(&asset.work_id))
        .collect();
    locked.sort_by_key(|asset| (asset.taken_at, asset.work_id.into_uuid()));
    assets.extend(locked);

    // Folders: a year's, the Locked Folder, then the albums'.
    let mut top: HashSet<String> = assets
        .iter()
        .map(|asset| year_folder(taken_locally(asset).year()).to_lowercase())
        .collect();
    top.insert(LOCKED_FOLDER.to_lowercase());
    let albums: HashMap<AlbumId, noflex_storage::PhotoAlbum> = storage
        .photo_albums_for(principal.user_id)
        .await?
        .into_iter()
        .filter(|album| album.owner_id == principal.user_id)
        .map(|album| (album.id, album))
        .collect();
    let mut album_folders: Vec<(String, &noflex_storage::PhotoAlbum)> = Vec::new();
    let mut albums_of: HashMap<WorkId, Vec<String>> = HashMap::new();
    for (album_id, works) in storage.photo_own_album_items(principal.user_id).await? {
        let Some(album) = albums.get(&album_id) else {
            continue;
        };
        let folder = album_folder(&mut top, &album.title);
        for work in works {
            albums_of.entry(work).or_default().push(folder.clone());
        }
        album_folders.push((folder, album));
    }

    let mut taken_in: HashMap<String, HashSet<String>> = HashMap::new();
    let mut items = Vec::with_capacity(assets.len() * 2 + album_folders.len());
    for asset in &assets {
        let key = match vault
            .ingest
            .asset_key(asset, principal.user_id, principal.session_id)
            .await
        {
            Ok(key) => key,
            // Locked again since it was prepared.
            Err(IngestError::Locked) => continue,
            Err(error) => return Err(error),
        };
        let strip = strip_for(vault, principal, asset, ticket.strip).await?;
        let modified = taken_locally(asset);
        let folder = if asset.locked {
            LOCKED_FOLDER.to_string()
        } else {
            year_folder(modified.year())
        };
        let taken = taken_in.entry(folder.clone()).or_default();
        let work = storage.get_work(asset.work_id).await?;
        let (title, description) = work
            .map(|work| (work.title, work.overview))
            .unwrap_or_default();
        let files = storage.photo_files(asset.work_id).await?;
        let Some(primary) = best(&files, PhotoFileRole::Primary) else {
            continue;
        };
        let original = primary.origin == PhotoFileOrigin::Upload;
        let stem = title
            .rsplit_once('.')
            .map_or(title.as_str(), |(stem, _)| stem)
            .to_string();
        let name = if original {
            title.clone()
        } else {
            format!("{stem}.{}", extension_of(&primary.mime, "avif"))
        };
        let name = unique_name(taken, &name);
        let stem = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem)
            .to_string();
        let sealed = |name: String, file: &PhotoFile| {
            Item::sealed(
                vault,
                name,
                modified,
                &key,
                (
                    &file.path,
                    file.size_bytes,
                    media_file_id(file.media_file_id),
                ),
                strip,
            )
        };
        let mut companions = Vec::new();
        let mut entries = vec![sealed(format!("{folder}/{name}"), primary)?];

        // A clip uploaded beside the still is always its own file; one cut
        // out of a motion photo, and Top Shot's frames, are inside the
        // original while it's kept.
        let motion = best(&files, PhotoFileRole::Motion)
            .filter(|clip| !original || clip.origin == PhotoFileOrigin::Upload);
        if let Some(clip) = motion {
            let name = unique_name(
                taken,
                &format!("{stem}.{}", extension_of(&clip.mime, "mp4")),
            );
            entries.push(sealed(format!("{folder}/{name}"), clip)?);
            companions.push(Companion {
                name,
                kind: "motion",
            });
        }
        if let Some(raw) = best(&files, PhotoFileRole::Raw) {
            let extension = storage
                .media_file_by_id(raw.media_file_id)
                .await?
                .and_then(|media| media.container)
                .unwrap_or_else(|| extension_of(&raw.mime, "raw"));
            let name = unique_name(taken, &format!("{stem}.{extension}"));
            entries.push(sealed(format!("{folder}/{name}"), raw)?);
            companions.push(Companion { name, kind: "raw" });
        }
        if !original {
            let frames = files.iter().filter(|file| {
                file.role == PhotoFileRole::Frame && file.origin != PhotoFileOrigin::Upload
            });
            for (n, frame) in frames.enumerate() {
                let name = unique_name(
                    taken,
                    &format!(
                        "{stem} (frame {}).{}",
                        n + 1,
                        extension_of(&frame.mime, "avif")
                    ),
                );
                entries.push(sealed(format!("{folder}/{name}"), frame)?);
                companions.push(Companion {
                    name,
                    kind: "frame",
                });
            }
        }
        if let Some(rendition) = asset.edit.as_ref().and_then(|e| e.rendition.as_ref())
            && let Some(edited) = storage.media_file_by_id(rendition.media_file_id).await?
        {
            let name = unique_name(taken, &format!("{stem} (edited).jpg"));
            entries.push(Item::sealed(
                vault,
                format!("{folder}/{name}"),
                modified,
                &key,
                (&edited.path, edited.size_bytes, media_file_id(edited.id)),
                strip,
            )?);
            companions.push(Companion {
                name,
                kind: "edited",
            });
        }

        let mut kept = Vec::with_capacity(entries.len());
        for entry in entries {
            let mut names = HashSet::new();
            let entry_name = entry.name.clone();
            if let Some(cleaned) = cleanable(vault, asset, &key, entry, &mut names).await? {
                // A file sent as its preview keeps its folder and its stem.
                let renamed = if cleaned.name == entry_name {
                    cleaned
                } else {
                    let (dir, _) = entry_name.rsplit_once('/').unwrap_or(("", ""));
                    let file = cleaned.name.rsplit('/').next().unwrap_or_default();
                    let unique = unique_name(taken, file);
                    for companion in &mut companions {
                        if format!("{folder}/{}", companion.name) == entry_name {
                            companion.name = unique.clone();
                        }
                    }
                    Item {
                        name: format!("{dir}/{unique}"),
                        ..cleaned
                    }
                };
                kept.push(renamed);
            }
        }
        // The primary is first; without it there's nothing to describe.
        let Some(first) = kept.first() else {
            continue;
        };
        let shown_name = first
            .name
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string();
        let sidecar = sidecar(
            asset,
            &shown_name,
            description.as_deref(),
            albums_of
                .get(&asset.work_id)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            &companions,
            strip,
        );
        let sidecar_name = unique_name(taken, &format!("{shown_name}.json"));
        items.extend(kept);
        items.push(Item::memory(
            format!("{folder}/{sidecar_name}"),
            modified,
            sidecar,
        ));
    }

    let now = OffsetDateTime::now_utc();
    for (folder, album) in album_folders {
        let metadata = json!({
            "title": album.title,
            "description": album.description.clone().unwrap_or_default(),
            "date": {
                "timestamp": album.created_at.unix_timestamp().to_string(),
                "formatted": album.created_at.format(&Rfc3339).unwrap_or_default(),
            },
        });
        items.push(Item::memory(
            format!("{folder}/metadata.json"),
            now,
            serde_json::to_vec_pretty(&metadata).unwrap_or_default(),
        ));
    }
    Ok(items)
}

/// A photo's sidecar: Takeout's fields, then a `noflex` block with its
/// albums (by folder), its edit and its companions. What `strip` leaves out
/// of the files is left out here too: location, and with every detail,
/// when it was taken and its description.
fn sidecar(
    asset: &PhotoAsset,
    title: &str,
    description: Option<&str>,
    albums: &[String],
    companions: &[Companion],
    strip: Option<StripLevel>,
) -> Vec<u8> {
    let mut out = Map::new();
    out.insert("title".into(), json!(title));
    if strip < Some(StripLevel::All) {
        out.insert("description".into(), json!(description.unwrap_or_default()));
        out.insert(
            "photoTakenTime".into(),
            json!({
                "timestamp": asset.taken_at.unix_timestamp().to_string(),
                "formatted": asset.taken_at.format(&Rfc3339).unwrap_or_default(),
            }),
        );
    }
    if strip.is_none()
        && let Some(location) = asset.location
    {
        out.insert(
            "geoData".into(),
            json!({
                "latitude": location.latitude,
                "longitude": location.longitude,
                "altitude": location.altitude.unwrap_or_default(),
                "latitudeSpan": 0.0,
                "longitudeSpan": 0.0,
            }),
        );
    }
    out.insert("favorited".into(), json!(asset.favorite));
    out.insert("archived".into(), json!(asset.archived));
    let mut noflex = Map::new();
    noflex.insert("albums".into(), json!(albums));
    if let Some(edit) = &asset.edit {
        noflex.insert(
            "edit".into(),
            serde_json::to_value(&edit.recipe).unwrap_or(Value::Null),
        );
    }
    noflex.insert(
        "companions".into(),
        Value::Array(
            companions
                .iter()
                .map(|c| json!({ "name": c.name, "kind": c.kind }))
                .collect(),
        ),
    );
    if strip < Some(StripLevel::All)
        && let Some(offset) = asset.taken_offset_minutes
    {
        noflex.insert("takenOffsetMinutes".into(), json!(offset));
    }
    if asset.locked {
        noflex.insert("locked".into(), json!(true));
    }
    out.insert("noflex".into(), Value::Object(noflex));
    serde_json::to_vec_pretty(&Value::Object(out)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_album_folder_never_takes_a_years_name() {
        let mut taken: HashSet<String> = [year_folder(2024).to_lowercase()].into();
        assert_eq!(
            album_folder(&mut taken, "Photos from 2024"),
            "Photos from 2024 (1)"
        );
        assert_eq!(album_folder(&mut taken, "a/b"), "a_b");
        assert_eq!(album_folder(&mut taken, "A/B"), "A_B (1)");
    }
}
