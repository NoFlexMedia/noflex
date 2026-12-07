// SPDX-License-Identifier: AGPL-3.0-only

//! Opening and writing a Photos file, sealed or plain.
//!
//! A file's path says how it's kept ([`FileForm`]): ending `.sealed` it's
//! sealed under its library's data key, `.locked` under its Locked
//! Folder's, and otherwise it's plain. Everything that reads or writes one
//! goes through [`FileKey`], which holds whatever key the asset's files
//! need and says how new ones are written, so nothing else asks whether a
//! library is encrypted, and a library part way through converting is read
//! a file at a time.

use std::{
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use noflex_crypto::{DecryptingReader, EncryptingWriter, HEADER_LEN, SecretKey};
pub use noflex_storage::FileForm;
use noflex_storage::SealedUnder;

/// What opens an asset's files, and how new ones are written.
#[derive(Clone)]
pub struct FileKey {
    /// Opens the sealed ones: the library's data key, or its Locked
    /// Folder's. `None` for a library that isn't encrypted and has nothing
    /// sealed left.
    key: Option<SecretKey>,
    writes: FileForm,
}

impl std::fmt::Debug for FileKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileKey")
            .field("writes", &self.writes)
            .finish_non_exhaustive()
    }
}

impl FileKey {
    /// For a library that isn't encrypted: new files are plain, and `key`,
    /// while it has one, opens what's still sealed.
    pub fn plain(key: Option<SecretKey>) -> Self {
        Self {
            key,
            writes: FileForm::Plain,
        }
    }

    /// For an encrypted library: new files are sealed under `key`.
    pub fn library(key: SecretKey) -> Self {
        Self {
            key: Some(key),
            writes: FileForm::Sealed,
        }
    }

    /// For a Locked Folder: every file is sealed under `key`.
    pub fn folder(key: SecretKey) -> Self {
        Self {
            key: Some(key),
            writes: FileForm::Locked,
        }
    }

    /// How a new file is written.
    pub fn writes(&self) -> FileForm {
        self.writes
    }

    /// What the store is told files written with this key are kept as.
    pub fn sealed_under(&self) -> SealedUnder {
        match (self.writes, &self.key) {
            (FileForm::Locked, Some(key)) => SealedUnder::Folder(key.check_value()),
            (FileForm::Sealed, Some(key)) => SealedUnder::Library(key.check_value()),
            _ => SealedUnder::Plain,
        }
    }

    /// Where a new file whose name, plain, is `base` is written.
    pub fn place(&self, base: PathBuf) -> PathBuf {
        place(base, self.writes)
    }

    /// The key a file of `form` opens under, if this is that file's side
    /// of the Locked Folder and holds it.
    fn key_for(&self, form: FileForm) -> io::Result<Option<&SecretKey>> {
        let locked = self.writes == FileForm::Locked;
        match form {
            FileForm::Plain => Ok(None),
            FileForm::Locked if !locked => Err(wrong_side()),
            FileForm::Sealed if locked => Err(wrong_side()),
            _ => self.key.as_ref().map(Some).ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "no key opens this sealed file")
            }),
        }
    }

    /// Open the file at `path`, named `file_id`, for reading as its
    /// plaintext.
    pub fn open(&self, path: &Path, file_id: &[u8]) -> io::Result<Reader> {
        let key = self.key_for(form_of(path))?;
        Reader::new(std::fs::File::open(path)?, key, file_id)
    }

    /// Read plaintext from a confined descriptor opened at a name of `form`.
    #[cfg(any(unix, windows))]
    pub(super) fn open_descriptor(
        &self,
        file: std::fs::File,
        form: FileForm,
        file_id: &[u8],
    ) -> io::Result<Reader> {
        Reader::new(file, self.key_for(form)?, file_id)
    }

    /// Start writing a new file at `path`, named `file_id`, which must be
    /// named as this key writes.
    pub fn create(&self, path: &Path, file_id: &[u8]) -> io::Result<Writer> {
        let form = form_of(path);
        if form != self.writes {
            return Err(io::Error::other("a new file's name must say how it's kept"));
        }
        let file = std::fs::File::create(path)?;
        match self.key_for(form)? {
            Some(key) => Ok(Writer::Sealed(EncryptingWriter::new(key, file_id, file)?)),
            None => Ok(Writer::Plain(file)),
        }
    }
}

fn wrong_side() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "the file is on the other side of the Locked Folder",
    )
}

/// How the file at `path` is kept.
pub fn form_of(path: &Path) -> FileForm {
    FileForm::of(&path.to_string_lossy())
}

/// `base`, a plain file's name, named as `form` keeps it.
pub fn place(base: PathBuf, form: FileForm) -> PathBuf {
    let text = base.to_string_lossy();
    let plain = FileForm::strip(&text);
    PathBuf::from(format!("{plain}{}", form.suffix()))
}

/// A file open for reading as its plaintext.
pub enum Reader {
    Sealed(DecryptingReader<std::fs::File>),
    Plain { file: std::fs::File, len: u64 },
}

impl Reader {
    fn new(file: std::fs::File, key: Option<&SecretKey>, file_id: &[u8]) -> io::Result<Self> {
        match key {
            Some(key) => Ok(Self::Sealed(DecryptingReader::new(key, file_id, file)?)),
            None => Self::plain(file),
        }
    }

    fn plain(mut file: std::fs::File) -> io::Result<Self> {
        let len = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(0))?;
        Ok(Self::Plain { file, len })
    }

    /// The plaintext length.
    pub fn len(&self) -> u64 {
        match self {
            Self::Sealed(reader) => reader.len(),
            Self::Plain { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Read for Reader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Sealed(reader) => reader.read(out),
            Self::Plain { file, .. } => file.read(out),
        }
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Sealed(reader) => reader.seek(to),
            Self::Plain { file, .. } => file.seek(to),
        }
    }
}

/// A new file being written. Nothing is complete until
/// [`finish`](Self::finish).
pub enum Writer {
    Sealed(EncryptingWriter<std::fs::File>),
    Plain(std::fs::File),
}

impl Writer {
    /// Write what's left and hand back the file, unsynced.
    pub fn finish(self) -> io::Result<std::fs::File> {
        match self {
            Self::Sealed(writer) => writer.finish(),
            Self::Plain(file) => Ok(file),
        }
    }
}

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Sealed(writer) => writer.write(bytes),
            Self::Plain(file) => file.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Sealed(writer) => writer.flush(),
            Self::Plain(file) => file.flush(),
        }
    }
}

/// How many plaintext bytes the unfinished file at `path` holds that a
/// writer carries on after, by its length: what a client is told to carry
/// on from. [`Sink::open`] can find fewer, should a sealed file's last
/// segment not authenticate.
pub async fn arrived_so_far(path: &Path) -> io::Result<u64> {
    match tokio::fs::metadata(path).await {
        Ok(meta) if form_of(path) == FileForm::Plain => Ok(meta.len()),
        Ok(meta) => Ok(noflex_crypto::resume_point(meta.len()).map_or(0, |(_, offset, _)| offset)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

/// An upload's or archive's file, open for carrying on.
pub struct Sink {
    writer: SinkWriter,
}

enum SinkWriter {
    Sealed(EncryptingWriter<std::fs::File>),
    Plain { file: std::fs::File, len: u64 },
}

impl Sink {
    /// Open the file at `path` to carry on: a sealed one after its last
    /// whole segment that authenticates, cutting away what follows, a plain
    /// one at its end; or start it afresh. Says how many plaintext bytes it
    /// holds.
    pub fn open(path: &Path, key: &FileKey, file_id: &[u8]) -> io::Result<(Self, u64)> {
        let form = form_of(path);
        if form != key.writes {
            return Err(io::Error::other("the file isn't named as its key writes"));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let Some(key) = key.key_for(form)? else {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)?;
            let len = file.seek(SeekFrom::End(0))?;
            return Ok((
                Self {
                    writer: SinkWriter::Plain { file, len },
                },
                len,
            ));
        };
        let existing = match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
        {
            Ok(mut file) => noflex_crypto::resume_point_in(key, file_id, &mut file)?
                .filter(|(segments, _, _)| *segments > 0)
                .map(|point| (file, point)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let Some((mut file, (segments, offset, keep))) = existing else {
            let file = std::fs::File::create(path)?;
            let writer = EncryptingWriter::new(key, file_id, file)?;
            return Ok((
                Self {
                    writer: SinkWriter::Sealed(writer),
                },
                0,
            ));
        };
        let mut header = [0u8; HEADER_LEN];
        file.seek(SeekFrom::Start(0))?;
        file.read_exact(&mut header)?;
        file.set_len(keep)?;
        file.seek(SeekFrom::End(0))?;
        let writer = EncryptingWriter::resume(key, file_id, &header, segments, file)?;
        Ok((
            Self {
                writer: SinkWriter::Sealed(writer),
            },
            offset,
        ))
    }

    pub async fn write(mut self, batch: Vec<u8>) -> io::Result<Self> {
        tokio::task::spawn_blocking(move || {
            match &mut self.writer {
                SinkWriter::Sealed(writer) => writer.write_all(&batch)?,
                SinkWriter::Plain { file, len } => {
                    file.write_all(&batch)?;
                    *len += batch.len() as u64;
                }
            }
            Ok(self)
        })
        .await
        .map_err(io::Error::other)?
    }

    pub async fn finish(self) -> io::Result<()> {
        tokio::task::spawn_blocking(move || match self.writer {
            SinkWriter::Sealed(writer) => writer.finish()?.sync_all(),
            SinkWriter::Plain { file, .. } => file.sync_all(),
        })
        .await
        .map_err(io::Error::other)?
    }

    /// Make what's written so far durable, and say how far that is.
    pub async fn pause(self) -> io::Result<u64> {
        tokio::task::spawn_blocking(move || match self.writer {
            // The writer's unsealed tail is dropped: the client sends it again.
            SinkWriter::Sealed(mut writer) => {
                let sealed = writer.sealed_len();
                writer.flush()?;
                Ok(sealed)
            }
            SinkWriter::Plain { file, len } => {
                file.sync_data()?;
                Ok(len)
            }
        })
        .await
        .map_err(io::Error::other)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_all(key: &FileKey, path: &Path, id: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        key.open(path, id)
            .expect("open")
            .read_to_end(&mut bytes)
            .expect("read");
        bytes
    }

    fn write_all(key: &FileKey, path: &Path, id: &[u8], bytes: &[u8]) {
        let mut writer = key.create(path, id).expect("create");
        writer.write_all(bytes).expect("write");
        writer.finish().expect("finish");
    }

    #[test]
    fn each_file_opens_as_its_name_says() {
        let dir = tempfile::tempdir().expect("dir");
        let data = SecretKey::generate().expect("key");
        let folder = SecretKey::generate().expect("key");
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();

        let sealed = dir.path().join("a.jpg.sealed");
        write_all(&FileKey::library(data.clone()), &sealed, b"a", &bytes);
        let plain = dir.path().join("b.jpg");
        write_all(&FileKey::plain(None), &plain, b"b", &bytes);
        assert_eq!(std::fs::read(&plain).expect("on disk"), bytes);
        assert_ne!(std::fs::read(&sealed).expect("on disk")[..4], bytes[..4]);

        // A library part way through converting reads both.
        for key in [FileKey::plain(Some(data.clone())), FileKey::library(data)] {
            assert_eq!(read_all(&key, &sealed, b"a"), bytes);
            assert_eq!(read_all(&key, &plain, b"b"), bytes);
        }
        assert_eq!(
            FileKey::plain(None)
                .open(&sealed, b"a")
                .err()
                .map(|e| e.kind()),
            Some(io::ErrorKind::NotFound)
        );
        // A folder's key opens only the folder's files.
        assert!(FileKey::folder(folder).open(&sealed, b"a").is_err());

        let mut reader = FileKey::plain(None).open(&plain, b"b").expect("open");
        assert_eq!(reader.len(), bytes.len() as u64);
        reader.seek(SeekFrom::Start(70_000)).expect("seek");
        let mut part = [0u8; 10];
        reader.read_exact(&mut part).expect("read");
        assert_eq!(part, bytes[70_000..70_010]);

        // A new file's name must say how it's kept.
        assert!(FileKey::plain(None).create(&sealed, b"a").is_err());
    }

    #[tokio::test]
    async fn a_plain_upload_carries_on_from_its_length() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("up");
        let key = FileKey::plain(None);
        let (sink, offset) = Sink::open(&path, &key, b"u").expect("open");
        assert_eq!(offset, 0);
        let sink = sink.write(vec![1; 1000]).await.expect("write");
        assert_eq!(sink.pause().await.expect("pause"), 1000);
        assert_eq!(arrived_so_far(&path).await.expect("len"), 1000);
        let (sink, offset) = Sink::open(&path, &key, b"u").expect("open");
        assert_eq!(offset, 1000);
        sink.write(vec![2; 24]).await.expect("write");
        let on_disk = std::fs::read(&path).expect("read");
        assert_eq!(on_disk.len(), 1024);
        assert_eq!(on_disk[1000..], [2; 24]);
    }

    #[test]
    fn a_name_takes_its_forms_suffix() {
        let base = PathBuf::from("/p/l/2024/a.jpg");
        assert_eq!(
            place(base.clone(), FileForm::Sealed),
            PathBuf::from("/p/l/2024/a.jpg.sealed")
        );
        assert_eq!(
            place(PathBuf::from("/p/a.jpg.sealed"), FileForm::Plain),
            PathBuf::from("/p/a.jpg")
        );
        assert_eq!(
            place(PathBuf::from("/p/a.jpg.sealed"), FileForm::Locked),
            PathBuf::from("/p/a.jpg.locked")
        );
    }
}
