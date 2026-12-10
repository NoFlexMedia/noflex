// SPDX-License-Identifier: AGPL-3.0-only
//
// HTTP serve path for images attached to works, editions, and tags.
// Originals stream straight from the path recorded in the `images`
// table; `?w=`/`?h=` resizes are rendered on the fly and cached under
// the image cache dir, keyed by target/kind/geometry so each
// geometry is rendered once. The `serve_image` axum handler in
// `main.rs` is a thin wrapper that parses the route segments; the
// integration tests in `tests/it/images.rs` call this directly.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use noflex_core::ImageKind;
use noflex_storage::{
    Storage,
    domain::{ImageSource, ImageTarget},
};

use crate::file_serve::{OpenedFile, RootCapability, ServeOpts, open_from_roots, serve_file};

/// Hard cap on requested resize dimensions; beyond this the Lanczos
/// render gets silly-expensive for a poster fetch.
const MAX_DIMENSION: u32 = 4096;

/// jpegli's quality for JPEG renders, which every TV can show: SSIMULACRA2
/// about 79, in 82–90% of the bytes the `image` crate's encoder took for 78.
/// `docs/IMAGE_ENCODING.md` has the measurements; rerun them before changing it.
const JPEG_QUALITY: u8 = 80;

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ImageQuery {
    pub w: Option<u32>,
    pub h: Option<u32>,
    pub fill: Option<bool>,
    /// `top` crops a fill from the top edge rather than the middle, so a
    /// portrait made square keeps the head.
    pub anchor: Option<String>,
    /// Pins one image source (`local`, `provider`, `generated`); absent,
    /// the target's effective image is served.
    pub source: Option<String>,
    /// Scoped media token, checked by the route handler against
    /// `img:{target_kind}:{target_id}`; ignored here.
    pub token: Option<String>,
}

pub async fn serve_image(
    storage: &Arc<dyn Storage>,
    cache_dir: &Path,
    target: ImageTarget,
    kind: ImageKind,
    query: ImageQuery,
) -> Response {
    let pinned;
    let order = match query.source.as_deref() {
        Some(source) => match ImageSource::from_str(source) {
            Some(source) => {
                pinned = [source];
                &pinned[..]
            }
            None => return (StatusCode::NOT_FOUND, "image not found").into_response(),
        },
        None => match target.source_order(storage.as_ref()).await {
            Ok(order) => order,
            Err(e) => {
                tracing::error!(error = %e, "storage error reading artwork preference");
                return (StatusCode::INTERNAL_SERVER_ERROR, "storage error").into_response();
            }
        },
    };
    let image = match storage.image(target, kind, order).await {
        Ok(Some(image)) => image,
        Ok(None) => return (StatusCode::NOT_FOUND, "image not found").into_response(),
        Err(e) => {
            tracing::error!(error = %e, "storage error reading image");
            return (StatusCode::INTERNAL_SERVER_ERROR, "storage error").into_response();
        }
    };

    let cache_root = match RootCapability::new(cache_dir).await {
        Ok(root) => root,
        Err(error) => {
            tracing::error!(%error, path = %cache_dir.display(), "image cache unavailable");
            return (StatusCode::INTERNAL_SERVER_ERROR, "image cache unavailable").into_response();
        }
    };
    let source_path = PathBuf::from(&image.path);
    let source_roots = match image_source_roots(storage, target, cache_root.path()).await {
        Ok(roots) => roots,
        Err(status) => return status.into_response(),
    };
    let source = match open_from_roots(&source_roots, &source_path).await {
        Ok(source) => source,
        Err(error) => {
            tracing::warn!(%error, path = %source_path.display(), "rejected image source");
            return (StatusCode::NOT_FOUND, "image not found").into_response();
        }
    };
    let source_mtime = source.metadata().modified().ok();

    let w = query.w.map(|v| v.clamp(1, MAX_DIMENSION));
    let h = query.h.map(|v| v.clamp(1, MAX_DIMENSION));
    // Center-crop fill only makes sense with a full target box; a
    // one-sided request falls back to aspect-fit.
    let fill = query.fill.unwrap_or(false) && w.is_some() && h.is_some();
    let top = fill && query.anchor.as_deref() == Some("top");

    let opened = if w.is_none() && h.is_none() {
        source
    } else {
        // The source is part of the key: switching the effective source
        // must not serve the other source's render.
        let geometry = format!(
            "{}-{}-{}x{}{}{}",
            kind.as_str(),
            image.source.as_str(),
            w.map_or_else(|| "auto".to_string(), |v| v.to_string()),
            h.map_or_else(|| "auto".to_string(), |v| v.to_string()),
            if fill { "-fill" } else { "" },
            if top { "-top" } else { "" },
        );
        let ext = source_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png")
            .to_string();
        let cached = cache_dir
            .join(target.kind_str())
            .join(target.id().to_string())
            .join(format!("{geometry}.{ext}"));
        if let Some(opened) = cache_fresh(&cache_root, &cached, source_mtime).await {
            opened
        } else {
            if let Err(resp) = render_resize(source, &source_path, &cached, w, h, fill, top).await {
                return *resp;
            }
            match cache_root.open(&cached).await {
                Ok(opened) => opened,
                Err(error) => {
                    tracing::error!(%error, path = %cached.display(), "rejected rendered image");
                    return (StatusCode::INTERNAL_SERVER_ERROR, "cache read failed")
                        .into_response();
                }
            }
        }
    };

    serve_file(
        opened,
        None,
        ServeOpts {
            content_disposition: None,
            cache_control: Some("private, max-age=86400"),
            content_type: None,
        },
    )
    .await
}

async fn image_source_roots(
    storage: &Arc<dyn Storage>,
    target: ImageTarget,
    cache_root: &Path,
) -> Result<Vec<String>, StatusCode> {
    let mut roots = vec![cache_root.to_string_lossy().into_owned()];
    let work = match target {
        ImageTarget::Work(id) => storage
            .get_work(id)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        ImageTarget::Edition(id) => {
            let edition = storage
                .get_edition(id)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            match edition {
                Some(edition) => storage
                    .get_work(edition.work_id)
                    .await
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
                None => None,
            }
        }
        ImageTarget::Tag(_) => None,
    };
    if let Some(work) = work
        && let Some(library) = storage
            .get_library(work.library_id)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        roots.extend(library.paths);
    }
    Ok(roots)
}

/// A cached render is reusable only when it's at least as new as the
/// source — a replaced source file must re-render every geometry.
async fn cache_fresh(
    root: &RootCapability,
    cached: &Path,
    source_mtime: Option<std::time::SystemTime>,
) -> Option<OpenedFile> {
    let opened = root.open(cached).await.ok()?;
    match (opened.metadata().modified().ok(), source_mtime) {
        (Some(cached_mtime), Some(source_mtime)) if cached_mtime >= source_mtime => Some(opened),
        (Some(_), None) => Some(opened),
        _ => None,
    }
}

async fn render_resize(
    source: OpenedFile,
    source_path: &Path,
    dest: &Path,
    w: Option<u32>,
    h: Option<u32>,
    fill: bool,
    top: bool,
) -> Result<(), Box<Response>> {
    if let Some(parent) = dest.parent()
        && let Err(e) = tokio::fs::create_dir_all(parent).await
    {
        tracing::error!(error = %e, path = %parent.display(), "image cache dir create failed");
        return Err(Box::new(
            (StatusCode::INTERNAL_SERVER_ERROR, "cache write failed").into_response(),
        ));
    }

    let source_path = source_path.to_path_buf();
    let source = source.into_file().into_std().await;
    let dest = dest.to_path_buf();
    let result = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let reader = image::ImageReader::new(std::io::BufReader::new(source))
            .with_guessed_format()
            .map_err(|e| format!("detect {}: {e}", source_path.display()))?;
        let img = reader
            .decode()
            .map_err(|e| format!("decode {}: {e}", source_path.display()))?;
        let resized = match (fill, w, h) {
            (true, Some(w), Some(h)) if top => fill_from_top(&img, w, h),
            (true, Some(w), Some(h)) => {
                img.resize_to_fill(w, h, image::imageops::FilterType::Lanczos3)
            }
            _ => img.resize(
                w.unwrap_or(u32::MAX),
                h.unwrap_or(u32::MAX),
                image::imageops::FilterType::Lanczos3,
            ),
        };
        let format = match source_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("jpg" | "jpeg") => image::ImageFormat::Jpeg,
            Some("webp") => image::ImageFormat::WebP,
            _ => image::ImageFormat::Png,
        };
        // Temp sibling + rename: two concurrent renders of the same
        // geometry must never publish a partial file. The uuid keeps
        // the temp names from colliding with each other.
        let tmp = dest.with_file_name(format!(
            ".{}.{}.tmp",
            dest.file_name().and_then(|n| n.to_str()).unwrap_or("image"),
            uuid::Uuid::now_v7()
        ));
        if format == image::ImageFormat::Jpeg {
            let rgb = resized.into_rgb8();
            let jpeg = noflex_core::jpeg::encode_rgb(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                JPEG_QUALITY,
            )
            .map_err(|e| format!("encode {}: {e}", tmp.display()))?;
            std::fs::write(&tmp, jpeg).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        } else {
            resized
                .save_with_format(&tmp, format)
                .map_err(|e| format!("encode {}: {e}", tmp.display()))?;
        }
        std::fs::rename(&tmp, &dest).map_err(|e| format!("rename {}: {e}", dest.display()))?;
        Ok(())
    })
    .await;

    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => {
            tracing::error!(error = %e, "image resize failed");
            Err(Box::new(
                (StatusCode::INTERNAL_SERVER_ERROR, "resize failed").into_response(),
            ))
        }
        Err(e) => {
            tracing::error!(error = %e, "image resize task panicked");
            Err(Box::new(
                (StatusCode::INTERNAL_SERVER_ERROR, "resize failed").into_response(),
            ))
        }
    }
}

/// [`image::DynamicImage::resize_to_fill`] that keeps the top edge rather than
/// the middle: across, it still takes the centre.
fn fill_from_top(img: &image::DynamicImage, w: u32, h: u32) -> image::DynamicImage {
    let (width, height) = (
        u64::from(img.width().max(1)),
        u64::from(img.height().max(1)),
    );
    let (w64, h64) = (u64::from(w), u64::from(h));
    // The largest box of the target's shape inside the source.
    let (crop_w, crop_h) = if width * h64 > height * w64 {
        ((height * w64 / h64).max(1), height)
    } else {
        (width, (width * h64 / w64).max(1))
    };
    let x = (width - crop_w) / 2;
    img.crop_imm(x as u32, 0, crop_w as u32, crop_h as u32)
        .resize_exact(w, h, image::imageops::FilterType::Lanczos3)
}

/// How wide a playlist's cover is unless asked otherwise, and at most.
const COVER_SIZE: u32 = 600;
const COVER_MAX: u32 = 2048;

/// `playlist`'s cover for `user` (its owner or an administrator; anyone else
/// gets `404`): the covers of the first four albums its tracks come from,
/// two by two, square, or the one album's cover as stored or resized when
/// they come from fewer. A mosaic is made once per albums, images and size,
/// and kept in the image cache.
pub async fn serve_playlist_cover(
    storage: &Arc<dyn Storage>,
    cache_dir: &Path,
    playlist: noflex_core::PlaylistId,
    user: noflex_storage::RequestUser,
    query: ImageQuery,
) -> Response {
    let not_found = || (StatusCode::NOT_FOUND, "image not found").into_response();
    let failed = |error: String| {
        tracing::error!(%error, "playlist cover failed");
        (StatusCode::INTERNAL_SERVER_ERROR, "cover failed").into_response()
    };
    let playlist = match storage.get_playlist(playlist).await {
        Ok(Some(p)) => p,
        Ok(None) => return not_found(),
        Err(e) => return failed(e.to_string()),
    };
    match playlist.access_for(storage.as_ref(), user).await {
        Ok(Some(_)) => {}
        Ok(None) => return not_found(),
        Err(e) => return failed(e.to_string()),
    }
    let albums = match playlist.cover_albums(storage.as_ref(), user).await {
        Ok(albums) => albums,
        Err(e) => return failed(e.message),
    };
    let mut covers = Vec::new();
    for album in albums {
        let target = ImageTarget::Work(album);
        let order = match target.source_order(storage.as_ref()).await {
            Ok(order) => order,
            Err(e) => return failed(e.to_string()),
        };
        match storage.image(target, ImageKind::Primary, order).await {
            Ok(Some(image)) => covers.push(image),
            Ok(None) => {}
            Err(e) => return failed(e.to_string()),
        }
        if covers.len() == 4 {
            break;
        }
    }
    if covers.len() < 4 {
        let Some(first) = covers.first() else {
            return not_found();
        };
        return serve_image(storage, cache_dir, first.target, ImageKind::Primary, query).await;
    }
    let size = query
        .w
        .or(query.h)
        .unwrap_or(COVER_SIZE)
        .clamp(64, COVER_MAX);
    let cache_root = match RootCapability::new(cache_dir).await {
        Ok(root) => root,
        Err(error) => return failed(error.to_string()),
    };
    // The images' paths name what's drawn: provider art is replaced under
    // a new name, and a file's own cover moves with its album.
    let key = covers
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, image| {
            image.path.bytes().fold(hash, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            })
        });
    let cached = cache_dir
        .join("playlist")
        .join(playlist.id.to_string())
        .join(format!("{key:016x}-{size}.jpg"));
    if let Ok(opened) = cache_root.open(&cached).await {
        return serve_cover(opened).await;
    }
    let mut sources = Vec::with_capacity(4);
    for image in &covers {
        let roots = match image_source_roots(storage, image.target, cache_root.path()).await {
            Ok(roots) => roots,
            Err(status) => return status.into_response(),
        };
        match open_from_roots(&roots, Path::new(&image.path)).await {
            Ok(opened) => sources.push(opened.into_file().into_std().await),
            Err(error) => {
                tracing::warn!(%error, path = %image.path, "rejected playlist cover source");
                return not_found();
            }
        }
    }
    let dest = cached.clone();
    let made = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let tile = size / 2;
        let mut canvas = image::RgbImage::new(tile * 2, tile * 2);
        for (n, source) in sources.into_iter().enumerate() {
            let decoded = image::ImageReader::new(std::io::BufReader::new(source))
                .with_guessed_format()
                .map_err(|e| e.to_string())?
                .decode()
                .map_err(|e| e.to_string())?
                .resize_to_fill(tile, tile, image::imageops::FilterType::Lanczos3)
                .into_rgb8();
            let (x, y) = ((n as u32 % 2) * tile, (n as u32 / 2) * tile);
            image::imageops::replace(&mut canvas, &decoded, i64::from(x), i64::from(y));
        }
        let jpeg = noflex_core::jpeg::encode_rgb(
            canvas.as_raw(),
            canvas.width(),
            canvas.height(),
            JPEG_QUALITY,
        )
        .map_err(|e| e.to_string())?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = dest.with_extension(format!("{}.tmp", uuid::Uuid::now_v7()));
        std::fs::write(&tmp, jpeg).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())
    })
    .await;
    match made {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return failed(error),
        Err(error) => return failed(error.to_string()),
    }
    match cache_root.open(&cached).await {
        Ok(opened) => serve_cover(opened).await,
        Err(error) => failed(error.to_string()),
    }
}

async fn serve_cover(opened: OpenedFile) -> Response {
    serve_file(
        opened,
        None,
        ServeOpts {
            content_disposition: None,
            cache_control: Some("private, max-age=86400"),
            content_type: Some("image/jpeg"),
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A portrait whose top third is red and the rest blue.
    fn portrait() -> image::DynamicImage {
        image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(20, 60, |_, y| {
            if y < 20 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        }))
    }

    #[test]
    fn a_fill_from_the_top_keeps_the_top() {
        let square = fill_from_top(&portrait(), 10, 10).into_rgb8();
        assert_eq!(square.dimensions(), (10, 10));
        assert!(square.get_pixel(5, 1)[0] > 200, "the top survives");
        let centred = portrait()
            .resize_to_fill(10, 10, image::imageops::FilterType::Lanczos3)
            .into_rgb8();
        assert!(centred.get_pixel(5, 1)[0] < 50, "the middle crop loses it");
    }

    #[test]
    fn a_fill_from_the_top_centres_a_wide_image() {
        let wide = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(60, 20, |x, _| {
            if (20..40).contains(&x) {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        }));
        let square = fill_from_top(&wide, 10, 10).into_rgb8();
        assert!(square.get_pixel(5, 5)[0] > 200);
    }
}
