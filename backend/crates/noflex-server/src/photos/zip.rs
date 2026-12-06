// SPDX-License-Identifier: AGPL-3.0-only

//! Downloading many photos at once, as a zip streamed while it's written.
//!
//! Photos and videos are compressed already, so entries are stored as they
//! are. Each entry's size is known up front but not its CRC, so an entry is
//! followed by a data descriptor (as `zip -` writes to a pipe), and the
//! archive turns ZIP64 only where a size, an offset or the count needs it.
//! Nothing is held but the central directory, a few dozen bytes an entry.
//! As the sizes and names settle every byte's place, the archive's length
//! is known before it's written ([`zip_len`]), and sent as `Content-Length`
//! so a browser shows how far a download has got.

use std::{
    collections::{HashMap, HashSet},
    io::{self, Read, Write},
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use noflex_auth::Principal;
use noflex_core::{SessionId, UserId, WorkId};
use noflex_photos::strip::StripLevel;
use noflex_storage::{PhotoAsset, PhotoDerivativeKind, PhotoImageFormat, PhotoMedia};
use time::{OffsetDateTime, UtcOffset};

use super::{
    files::FileKey,
    ingest::{IngestError, derivative_file_id, media_file_id},
    vault::PhotoVault,
};
use crate::stream::{TokenQuery, byte_route_principal};

/// How long a download's URL works.
pub const DOWNLOAD_TTL: Duration = Duration::from_secs(10 * 60);

/// The most photos one download takes, but a whole library's export.
pub const MAX_DOWNLOAD: usize = 10_000;

const LOCAL_HEADER: u32 = 0x0403_4b50;
const DATA_DESCRIPTOR: u32 = 0x0807_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const ZIP64_END: u32 = 0x0606_4b50;
const ZIP64_LOCATOR: u32 = 0x0706_4b50;
const END: u32 = 0x0605_4b50;
/// Sizes and CRC follow the data; names are UTF-8.
const FLAGS: u16 = 0x0008 | 0x0800;
const VERSION_ZIP64: u16 = 45;
const VERSION_PLAIN: u16 = 20;
/// Made on Unix, so the mode in the external attributes is read.
const MADE_BY_UNIX: u16 = 3 << 8;

struct Entry {
    name: Vec<u8>,
    crc: u32,
    size: u64,
    offset: u64,
    time: u16,
    date: u16,
}

/// Writes a zip of stored entries to `W`, which needn't seek.
pub struct ZipWriter<W: Write> {
    out: W,
    written: u64,
    entries: Vec<Entry>,
    /// Write every ZIP64 field whether it's needed or not, to test readers
    /// against archives too large to make in a test.
    force_zip64: bool,
}

impl<W: Write> ZipWriter<W> {
    pub fn new(out: W) -> Self {
        Self {
            out,
            written: 0,
            entries: Vec::new(),
            force_zip64: false,
        }
    }

    #[cfg(test)]
    fn always_zip64(mut self) -> Self {
        self.force_zip64 = true;
        self
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.out.write_all(bytes)?;
        self.written += bytes.len() as u64;
        Ok(())
    }

    fn wide(&self, value: u64) -> bool {
        self.force_zip64 || value >= u64::from(u32::MAX)
    }

    /// Store `reader`'s bytes as `name`, modified at `modified`, returning
    /// how many there were.
    ///
    /// # Errors
    /// Reading or writing failed; the archive is unusable after.
    pub fn add(
        &mut self,
        name: &str,
        modified: OffsetDateTime,
        reader: &mut impl Read,
    ) -> io::Result<u64> {
        let (time, date) = dos_time(modified);
        let offset = self.written;
        let name = name.as_bytes().to_vec();
        let mut header = Vec::with_capacity(30 + name.len());
        header.extend_from_slice(&LOCAL_HEADER.to_le_bytes());
        header.extend_from_slice(&VERSION_ZIP64.to_le_bytes());
        header.extend_from_slice(&FLAGS.to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes()); // stored
        header.extend_from_slice(&time.to_le_bytes());
        header.extend_from_slice(&date.to_le_bytes());
        // CRC and sizes are in the data descriptor.
        header.extend_from_slice(&[0; 12]);
        header.extend_from_slice(&u16::try_from(name.len()).unwrap_or(u16::MAX).to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes());
        header.extend_from_slice(&name);
        self.put(&header)?;

        let mut hasher = crc32fast::Hasher::new();
        let mut size = 0u64;
        let mut buffer = vec![0u8; 256 << 10];
        loop {
            let n = reader.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hasher.update(&buffer[..n]);
            self.put(&buffer[..n])?;
            size += n as u64;
        }
        let crc = hasher.finalize();
        let mut descriptor = Vec::with_capacity(24);
        descriptor.extend_from_slice(&DATA_DESCRIPTOR.to_le_bytes());
        descriptor.extend_from_slice(&crc.to_le_bytes());
        if self.wide(size) {
            descriptor.extend_from_slice(&size.to_le_bytes());
            descriptor.extend_from_slice(&size.to_le_bytes());
        } else {
            descriptor.extend_from_slice(&(size as u32).to_le_bytes());
            descriptor.extend_from_slice(&(size as u32).to_le_bytes());
        }
        self.put(&descriptor)?;
        self.entries.push(Entry {
            name,
            crc,
            size,
            offset,
            time,
            date,
        });
        Ok(size)
    }

    /// Write the central directory and the end records, returning `W`.
    ///
    /// # Errors
    /// Writing failed.
    pub fn finish(mut self) -> io::Result<W> {
        let directory_start = self.written;
        let entries = std::mem::take(&mut self.entries);
        for entry in &entries {
            let wide_size = self.wide(entry.size);
            let wide_offset = self.wide(entry.offset);
            let mut extra = Vec::new();
            if wide_size || wide_offset {
                let mut fields = Vec::new();
                if wide_size {
                    fields.extend_from_slice(&entry.size.to_le_bytes());
                    fields.extend_from_slice(&entry.size.to_le_bytes());
                }
                if wide_offset {
                    fields.extend_from_slice(&entry.offset.to_le_bytes());
                }
                extra.extend_from_slice(&1u16.to_le_bytes());
                extra.extend_from_slice(&(fields.len() as u16).to_le_bytes());
                extra.extend_from_slice(&fields);
            }
            let version = if extra.is_empty() {
                VERSION_PLAIN
            } else {
                VERSION_ZIP64
            };
            let narrow = |wide: bool, value: u64| if wide { u32::MAX } else { value as u32 };
            let mut header = Vec::with_capacity(46 + entry.name.len() + extra.len());
            header.extend_from_slice(&CENTRAL_HEADER.to_le_bytes());
            header.extend_from_slice(&(MADE_BY_UNIX | VERSION_ZIP64).to_le_bytes());
            header.extend_from_slice(&version.to_le_bytes());
            header.extend_from_slice(&FLAGS.to_le_bytes());
            header.extend_from_slice(&0u16.to_le_bytes());
            header.extend_from_slice(&entry.time.to_le_bytes());
            header.extend_from_slice(&entry.date.to_le_bytes());
            header.extend_from_slice(&entry.crc.to_le_bytes());
            header.extend_from_slice(&narrow(wide_size, entry.size).to_le_bytes());
            header.extend_from_slice(&narrow(wide_size, entry.size).to_le_bytes());
            header.extend_from_slice(
                &u16::try_from(entry.name.len())
                    .unwrap_or(u16::MAX)
                    .to_le_bytes(),
            );
            header.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            header.extend_from_slice(&0u16.to_le_bytes()); // comment
            header.extend_from_slice(&0u16.to_le_bytes()); // disk
            header.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
            header.extend_from_slice(&(0o100_644u32 << 16).to_le_bytes());
            header.extend_from_slice(&narrow(wide_offset, entry.offset).to_le_bytes());
            header.extend_from_slice(&entry.name);
            header.extend_from_slice(&extra);
            self.put(&header)?;
        }
        let directory_len = self.written - directory_start;
        let count = entries.len() as u64;
        let zip64 = self.force_zip64
            || count >= u64::from(u16::MAX)
            || self.wide(directory_start)
            || self.wide(directory_len);
        if zip64 {
            let record_start = self.written;
            let mut record = Vec::with_capacity(56 + 20);
            record.extend_from_slice(&ZIP64_END.to_le_bytes());
            record.extend_from_slice(&44u64.to_le_bytes());
            record.extend_from_slice(&(MADE_BY_UNIX | VERSION_ZIP64).to_le_bytes());
            record.extend_from_slice(&VERSION_ZIP64.to_le_bytes());
            record.extend_from_slice(&0u32.to_le_bytes());
            record.extend_from_slice(&0u32.to_le_bytes());
            record.extend_from_slice(&count.to_le_bytes());
            record.extend_from_slice(&count.to_le_bytes());
            record.extend_from_slice(&directory_len.to_le_bytes());
            record.extend_from_slice(&directory_start.to_le_bytes());
            record.extend_from_slice(&ZIP64_LOCATOR.to_le_bytes());
            record.extend_from_slice(&0u32.to_le_bytes());
            record.extend_from_slice(&record_start.to_le_bytes());
            record.extend_from_slice(&1u32.to_le_bytes());
            self.put(&record)?;
        }
        let small = |value: u64, max: u64| if zip64 { max } else { value.min(max) };
        let mut end = Vec::with_capacity(22);
        end.extend_from_slice(&END.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&(small(count, 0xFFFF) as u16).to_le_bytes());
        end.extend_from_slice(&(small(count, 0xFFFF) as u16).to_le_bytes());
        end.extend_from_slice(&(small(directory_len, 0xFFFF_FFFF) as u32).to_le_bytes());
        end.extend_from_slice(&(small(directory_start, 0xFFFF_FFFF) as u32).to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        self.put(&end)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

/// The length of the archive [`ZipWriter`] writes of entries with these
/// names' lengths in bytes and these sizes, in order.
pub fn zip_len(entries: impl IntoIterator<Item = (usize, u64)>) -> u64 {
    layout_len(entries, false)
}

/// [`zip_len`], every ZIP64 field written if `force_zip64`.
fn layout_len(entries: impl IntoIterator<Item = (usize, u64)>, force_zip64: bool) -> u64 {
    let wide = |value: u64| force_zip64 || value >= u64::from(u32::MAX);
    let mut written = 0u64;
    let mut directory = 0u64;
    let mut count = 0u64;
    for (name, size) in entries {
        let (name, offset) = (name as u64, written);
        written += 30 + name + size + if wide(size) { 24 } else { 16 };
        let extra = match (wide(size), wide(offset)) {
            (false, false) => 0,
            (size, offset) => 4 + if size { 16 } else { 0 } + if offset { 8 } else { 0 },
        };
        directory += 46 + name + extra;
        count += 1;
    }
    let zip64 = force_zip64 || count >= u64::from(u16::MAX) || wide(written) || wide(directory);
    written + directory + if zip64 { 56 + 20 } else { 0 } + 22
}

/// MS-DOS time and date, which zips keep in local time to two seconds.
/// Before 1980 there's no such date, so 1980 it is.
fn dos_time(at: OffsetDateTime) -> (u16, u16) {
    if at.year() < 1980 {
        return (0, (1 << 5) | 1);
    }
    let time =
        (u16::from(at.hour()) << 11) | (u16::from(at.minute()) << 5) | u16::from(at.second() / 2);
    let year = u16::try_from((at.year() - 1980).min(127)).unwrap_or(127);
    let date = (year << 9) | (u16::from(u8::from(at.month())) << 5) | u16::from(at.day());
    (time, date)
}

/// `name`, or `name (1)`, `name (2)`… before its extension, whichever no
/// earlier entry took. Case-insensitively, as most file systems it lands on
/// are.
pub(super) fn unique_name(taken: &mut HashSet<String>, name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | '\0') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = if clean.trim().is_empty() || clean == "." || clean == ".." {
        "photo".to_string()
    } else {
        clean
    };
    let (stem, extension) = match clean.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_string(), format!(".{extension}")),
        _ => (clean.clone(), String::new()),
    };
    let mut candidate = clean;
    let mut n = 1;
    while !taken.insert(candidate.to_lowercase()) {
        candidate = format!("{stem} ({n}){extension}");
        n += 1;
    }
    candidate
}

/// A download prepared by `preparePhotoDownload`: who it's for, what's in
/// it and how it's put together, checked again when it's fetched.
#[derive(Clone)]
pub(super) struct Ticket {
    pub(super) user: UserId,
    pub(super) session: Option<SessionId>,
    pub(super) works: Vec<WorkId>,
    pub(super) name: String,
    /// What to leave out of every file, beyond what a share holds back.
    pub(super) strip: Option<StripLevel>,
    /// A full export's layout, rather than the files side by side.
    pub(super) export: bool,
    until: Instant,
}

/// Downloads prepared and not yet run out.
#[derive(Default)]
pub struct Downloads {
    tickets: Mutex<HashMap<String, Ticket>>,
}

impl Downloads {
    /// Prepare a download of `works` as `name`, returning its ticket.
    #[allow(clippy::too_many_arguments)] // One ticket's fields, each its own.
    pub fn prepare(
        &self,
        user: UserId,
        session: Option<SessionId>,
        works: Vec<WorkId>,
        name: String,
        strip: Option<StripLevel>,
        export: bool,
    ) -> io::Result<String> {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| io::Error::other(e.to_string()))?;
        let ticket: String = id.iter().map(|b| format!("{b:02x}")).collect();
        let mut tickets = self.tickets.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        tickets.retain(|_, ticket| ticket.until > now);
        tickets.insert(
            ticket.clone(),
            Ticket {
                user,
                session,
                works,
                name,
                strip,
                export,
                until: now + DOWNLOAD_TTL,
            },
        );
        Ok(ticket)
    }

    fn get(&self, ticket: &str) -> Option<Ticket> {
        let tickets = self.tickets.lock().unwrap_or_else(|p| p.into_inner());
        tickets
            .get(ticket)
            .filter(|t| t.until > Instant::now())
            .cloned()
    }
}

/// Token target for a prepared download.
pub fn download_token_target(ticket: &str) -> String {
    format!("photo-download:{ticket}")
}

/// A file to put in a zip, opened only as its entry is written, so a zip
/// of thousands holds one file open at a time.
pub(super) struct Item {
    pub(super) name: String,
    pub(super) modified: OffsetDateTime,
    /// Its length, as recorded: a stripped file keeps its length.
    pub(super) size: u64,
    pub(super) source: Source,
}

/// Where an entry's bytes come from.
pub(super) enum Source {
    /// A library's file, sealed or plain, with what to leave out of it.
    Sealed {
        key: FileKey,
        path: PathBuf,
        file_id: Vec<u8>,
        strip: Option<StripLevel>,
    },
    /// Written for the zip, such as an export's JSON.
    Memory(Vec<u8>),
}

impl Item {
    /// The file at `path`, `size` bytes of plaintext opened with `key` as
    /// `file_id`, which must be under the photos folder.
    pub(super) fn sealed(
        vault: &PhotoVault,
        name: String,
        modified: OffsetDateTime,
        key: &FileKey,
        (path, size, file_id): (&str, u64, Vec<u8>),
        strip: Option<StripLevel>,
    ) -> Result<Self, IngestError> {
        let path = PathBuf::from(path);
        if !path.starts_with(vault.ingest.root()) {
            return Err(IngestError::NotFound);
        }
        Ok(Self {
            name,
            modified,
            size,
            source: Source::Sealed {
                key: key.clone(),
                path,
                file_id,
                strip,
            },
        })
    }

    pub(super) fn memory(name: String, modified: OffsetDateTime, bytes: Vec<u8>) -> Self {
        Self {
            name,
            modified,
            size: bytes.len() as u64,
            source: Source::Memory(bytes),
        }
    }

    /// Its bytes, as they go in the zip. Blocking.
    fn open(&self) -> io::Result<Box<dyn Read + Send>> {
        match &self.source {
            Source::Sealed {
                key,
                path,
                file_id,
                strip,
            } => {
                let reader = key.open(path, file_id)?;
                match strip {
                    None => Ok(Box::new(reader)),
                    Some(level) => super::privacy::clean_once(*level, reader)
                        .map(|patched| Box::new(patched) as Box<dyn Read + Send>)
                        .map_err(io::Error::other),
                }
            }
            Source::Memory(bytes) => Ok(Box::new(io::Cursor::new(bytes.clone()))),
        }
    }

    /// Whether what it leaves out can be left out of it in place. Blocking.
    fn cleans(&self) -> bool {
        match &self.source {
            Source::Sealed { strip: Some(_), .. } => self.open().is_ok(),
            _ => true,
        }
    }
}

/// `GET /photos/downloads/{ticket}`: the zip, streamed. Each photo is
/// checked as its own URL would be: the caller's to see, or in their Locked
/// Folder while their session has it unlocked. Any that aren't are left out.
pub(super) async fn download(
    State(vault): State<std::sync::Arc<PhotoVault>>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path(ticket): Path<String>,
    Query(query): Query<TokenQuery>,
) -> Response {
    let (principal, _) = match byte_route_principal(
        vault.storage.as_ref(),
        &principal,
        &vault.jwt,
        query.token.as_deref(),
        &download_token_target(&ticket),
    )
    .await
    {
        Ok(found) => found,
        Err(status) => return status.into_response(),
    };
    let Some(ticket) = vault.downloads.get(&ticket) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if ticket.user != principal.user_id
        || (ticket.session.is_some() && ticket.session != principal.session_id)
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let name = ticket.name.clone();
    let items = if ticket.export {
        super::export::export_items(&vault, principal, &ticket).await
    } else {
        open_items(&vault, principal, &ticket.works, ticket.strip).await
    };
    let items = match items {
        Ok(items) if !items.is_empty() => items,
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%error, "photos: opening a download failed");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from(zip_len(
            items.iter().map(|item| (item.name.len(), item.size)),
        )),
    );
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " -_.()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let disposition = format!(
        "attachment; filename=\"{ascii}\"; filename*=UTF-8''{}",
        noflex_storage::domain::percent_encode(&name)
    );
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    let (tx, rx) = tokio::sync::mpsc::channel::<io::Result<Bytes>>(4);
    tokio::task::spawn_blocking(move || {
        let mut zip = ZipWriter::new(ChannelWriter::new(tx.clone()));
        for item in items {
            let size = item.size;
            // The length sent counts on each file being the size it said.
            let added = item
                .open()
                .and_then(|mut reader| zip.add(&item.name, item.modified, &mut reader))
                .and_then(|stored| match stored == size {
                    true => Ok(()),
                    false => Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{} read {stored} bytes of {size}", item.name),
                    )),
                });
            if let Err(error) = added {
                if error.kind() != io::ErrorKind::BrokenPipe {
                    tracing::error!(%error, "photos: writing a download failed");
                    let _ = tx.blocking_send(Err(error));
                }
                return;
            }
        }
        if let Err(error) = zip.finish().and_then(ChannelWriter::flush_out)
            && error.kind() != io::ErrorKind::BrokenPipe
        {
            let _ = tx.blocking_send(Err(error));
        }
    });
    let body = Body::from_stream(futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }));
    (StatusCode::OK, headers, body).into_response()
}

/// What to leave out of `asset`'s files for `principal`: what they asked
/// for, and at least location where it's shared with them without.
pub(super) async fn strip_for(
    vault: &PhotoVault,
    principal: Principal,
    asset: &PhotoAsset,
    asked: Option<StripLevel>,
) -> Result<Option<StripLevel>, IngestError> {
    Ok(super::privacy::level_for(vault.storage.as_ref(), principal.user_id, asset, asked).await?)
}

/// `item`, or when what it leaves out can't be left out of it in place,
/// `asset`'s preview in its stead: a JPEG made from its pixels alone, named
/// `stem.jpg`. A video that can't be cleaned is left out, as only a remux
/// could clean it and a remux has no length to count on.
pub(super) async fn cleanable(
    vault: &PhotoVault,
    asset: &PhotoAsset,
    key: &FileKey,
    item: Item,
    taken: &mut HashSet<String>,
) -> Result<Option<Item>, IngestError> {
    if matches!(
        item.source,
        Source::Sealed { strip: None, .. } | Source::Memory(_)
    ) {
        return Ok(Some(item));
    }
    let (item, cleans) = tokio::task::spawn_blocking(move || {
        let cleans = item.cleans();
        (item, cleans)
    })
    .await
    .map_err(io::Error::other)?;
    if cleans {
        return Ok(Some(item));
    }
    if asset.media == PhotoMedia::Video {
        tracing::warn!(work = %asset.work_id, "photos: a video that can't be cleaned is left out of a zip");
        return Ok(None);
    }
    let kind = if asset.edit.as_ref().is_some_and(|e| e.rendition.is_some()) {
        PhotoDerivativeKind::EditedPreview
    } else {
        PhotoDerivativeKind::Preview
    };
    let Some(preview) = vault
        .storage
        .photo_derivative(asset.work_id, kind, PhotoImageFormat::Jpeg)
        .await?
    else {
        tracing::warn!(work = %asset.work_id, "photos: a photo that can't be cleaned has no preview to send instead");
        return Ok(None);
    };
    let file_id = derivative_file_id(asset.work_id, kind, PhotoImageFormat::Jpeg);
    let size = {
        let (key, path, file_id) = (key.clone(), preview.path.clone(), file_id.clone());
        tokio::task::spawn_blocking(move || {
            key.open(std::path::Path::new(&path), &file_id)
                .map(|r| r.len())
        })
        .await
        .map_err(io::Error::other)??
    };
    let stem = item
        .name
        .rsplit_once('.')
        .map_or(item.name.as_str(), |(stem, _)| stem);
    taken.remove(&item.name.to_lowercase());
    let name = unique_name(taken, &format!("{stem}.jpg"));
    Item::sealed(
        vault,
        name,
        item.modified,
        key,
        (&preview.path, size, file_id),
        None,
    )
    .map(Some)
}

async fn open_items(
    vault: &PhotoVault,
    principal: Principal,
    works: &[WorkId],
    asked: Option<StripLevel>,
) -> Result<Vec<Item>, IngestError> {
    let storage = &vault.storage;
    let mut taken = HashSet::new();
    let mut items = Vec::with_capacity(works.len());
    for &work in works {
        let Some(asset) = storage.get_photo_asset(work).await? else {
            continue;
        };
        let visible = if asset.locked {
            storage
                .get_photo_library(asset.library_id)
                .await?
                .is_some_and(|library| library.owner_id == principal.user_id)
        } else {
            storage
                .user_can_access_work(principal.user_id, work)
                .await?
        };
        if !visible {
            continue;
        }
        let key = match vault
            .ingest
            .asset_key(&asset, principal.user_id, principal.session_id)
            .await
        {
            Ok(key) => key,
            Err(IngestError::Locked) => continue,
            Err(error) => return Err(error),
        };
        let Some(media) = storage.photo_download_file(work).await? else {
            continue;
        };
        let strip = strip_for(vault, principal, &asset, asked).await?;
        let title = storage
            .get_work(work)
            .await?
            .map(|work| work.title)
            .unwrap_or_default();
        let original = storage
            .photo_original_file(work)
            .await?
            .is_some_and(|original| original.id == media.id);
        // A copy other than the original is named for what it is.
        let name = match (original, media.container.as_deref()) {
            (false, Some(extension)) => {
                let stem = title
                    .rsplit_once('.')
                    .map_or(title.as_str(), |(stem, _)| stem);
                format!("{stem}.{extension}")
            }
            _ => title,
        };
        let modified = taken_locally(&asset);
        // An edited photo comes as edited too, beside what's kept.
        let edited = match asset.edit.as_ref().and_then(|e| e.rendition.as_ref()) {
            Some(rendition) => storage.media_file_by_id(rendition.media_file_id).await?,
            None => None,
        };
        let stem = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem)
            .to_string();
        let item = Item::sealed(
            vault,
            unique_name(&mut taken, &name),
            modified,
            &key,
            (&media.path, media.size_bytes, media_file_id(media.id)),
            strip,
        )?;
        items.extend(cleanable(vault, &asset, &key, item, &mut taken).await?);
        if let Some(edited) = edited {
            let item = Item::sealed(
                vault,
                unique_name(&mut taken, &format!("{stem} (edited).jpg")),
                modified,
                &key,
                (&edited.path, edited.size_bytes, media_file_id(edited.id)),
                strip,
            )?;
            items.extend(cleanable(vault, &asset, &key, item, &mut taken).await?);
        }
    }
    Ok(items)
}

/// When `asset` was taken, at the offset it was taken at.
pub(super) fn taken_locally(asset: &PhotoAsset) -> OffsetDateTime {
    let offset = asset
        .taken_offset_minutes
        .and_then(|m| UtcOffset::from_whole_seconds(m * 60).ok())
        .unwrap_or(UtcOffset::UTC);
    asset.taken_at.to_offset(offset)
}

/// Hands what's written to the response body a chunk at a time.
struct ChannelWriter {
    tx: tokio::sync::mpsc::Sender<io::Result<Bytes>>,
    buffer: Vec<u8>,
}

const CHUNK: usize = 256 << 10;

impl ChannelWriter {
    fn new(tx: tokio::sync::mpsc::Sender<io::Result<Bytes>>) -> Self {
        Self {
            tx,
            buffer: Vec::with_capacity(CHUNK),
        }
    }

    fn send(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let chunk = Bytes::from(std::mem::replace(
            &mut self.buffer,
            Vec::with_capacity(CHUNK),
        ));
        self.tx
            .blocking_send(Ok(chunk))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
    }

    fn flush_out(mut self) -> io::Result<()> {
        self.send()
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(bytes);
        if self.buffer.len() >= CHUNK {
            self.send()?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.send()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use time::macros::datetime;

    use super::*;

    fn archive(force_zip64: bool, files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Vec::new());
        if force_zip64 {
            zip = zip.always_zip64();
        }
        for (name, bytes) in files {
            zip.add(
                name,
                datetime!(2024-07-04 21:15:31 UTC),
                &mut Cursor::new(bytes),
            )
            .unwrap();
        }
        zip.finish().unwrap()
    }

    #[test]
    fn a_reader_finds_every_entry_whole() {
        let big: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let files = [
            ("IMG_1.jpg", b"first".to_vec()),
            ("Ünïcode café.heic", big),
            ("empty.png", Vec::new()),
        ];
        for force_zip64 in [false, true] {
            let bytes = archive(force_zip64, &files);
            let mut zip = ::zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
            assert_eq!(zip.len(), files.len());
            for (name, expected) in &files {
                let mut entry = zip.by_name(name).unwrap();
                let mut read = Vec::new();
                entry.read_to_end(&mut read).unwrap();
                assert_eq!(&read, expected, "{name}, zip64 {force_zip64}");
                let modified = entry.last_modified().unwrap();
                assert_eq!(
                    (modified.year(), modified.month(), modified.day()),
                    (2024, 7, 4)
                );
                assert_eq!(
                    (modified.hour(), modified.minute(), modified.second()),
                    (21, 15, 30)
                );
            }
        }
    }

    #[test]
    fn the_length_is_known_before_writing() {
        let big: Vec<u8> = (0..70_000u32).map(|i| (i % 253) as u8).collect();
        let files = [
            ("IMG_1.jpg", b"first".to_vec()),
            ("Ünïcode café.heic", big),
            ("empty.png", Vec::new()),
        ];
        for force_zip64 in [false, true] {
            let sizes = files
                .iter()
                .map(|(name, bytes)| (name.len(), bytes.len() as u64));
            assert_eq!(
                layout_len(sizes, force_zip64),
                archive(force_zip64, &files).len() as u64,
                "zip64 {force_zip64}"
            );
        }
        assert_eq!(zip_len([]), archive(false, &[]).len() as u64);
        // Past 4 GiB a size and every later offset turn ZIP64.
        let huge = layout_len([(5, 5 << 30), (5, 10)], false);
        assert_eq!(
            huge,
            (30 + 5 + (5 << 30) + 24)
                + (30 + 5 + 10 + 16)
                + (46 + 5 + 20)
                + (46 + 5 + 12)
                + 76
                + 22
        );
    }

    #[test]
    fn names_are_made_unique_and_safe() {
        let mut taken = HashSet::new();
        assert_eq!(unique_name(&mut taken, "IMG_1.jpg"), "IMG_1.jpg");
        assert_eq!(unique_name(&mut taken, "img_1.JPG"), "img_1 (1).JPG");
        assert_eq!(unique_name(&mut taken, "IMG_1.jpg"), "IMG_1 (2).jpg");
        assert_eq!(unique_name(&mut taken, "../etc/passwd"), ".._etc_passwd");
        assert_eq!(unique_name(&mut taken, ""), "photo");
        assert_eq!(unique_name(&mut taken, "README"), "README");
        assert_eq!(unique_name(&mut taken, "README"), "README (1)");
    }

    #[test]
    fn dates_before_1980_clamp() {
        assert_eq!(dos_time(datetime!(1975-01-01 0:00 UTC)), (0, (1 << 5) | 1));
    }
}
