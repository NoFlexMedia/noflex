// SPDX-License-Identifier: AGPL-3.0-only

//! The sealed file format.
//!
//! ```text
//! header   magic "NFXE" | version 1 | log2 segment length | salt[16]
//! segment  AES-256-GCM(plaintext[..SEGMENT_LEN]) | tag[16]   (repeated)
//! ```
//!
//! Every segment holds [`SEGMENT_LEN`] bytes of plaintext but the last,
//! which holds the rest (none, for an empty file). A segment's nonce is its
//! index and whether it's the last, and every tag covers the header, so
//! segments can't be reordered, dropped from the end, or moved between
//! files. The file key is derived from the data key, the file's id and the
//! header's random salt, so rewriting a file never reuses a nonce.
//!
//! A stream that stops part way carries on after its last whole segment
//! ([`EncryptingWriter::resume`]). Bytes on disk past that segment, a torn
//! write or a finished last segment, were sealed under the nonce the next
//! segment takes, so sealing different plaintext there would reuse it: a
//! stream holding any starts over under a new salt instead
//! ([`clean_resume_point`]).

use std::io::{self, Read, Seek, SeekFrom, Write};

use aes_gcm::{Aes256Gcm, KeyInit as _, Nonce, Tag, aead::AeadInPlace as _};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize as _;

use crate::{CryptoError, SecretKey, random};

const MAGIC: &[u8; 4] = b"NFXE";
const VERSION: u8 = 1;
const SEGMENT_SHIFT: u8 = 16;
const SALT_LEN: usize = 16;

/// Bytes of plaintext in every segment but the last.
pub const SEGMENT_LEN: usize = 1 << SEGMENT_SHIFT;
/// Bytes of authentication tag after each segment.
pub const TAG_LEN: usize = 16;
/// Bytes of header before the first segment.
pub const HEADER_LEN: usize = MAGIC.len() + 2 + SALT_LEN;

const SEALED_SEGMENT_LEN: u64 = (SEGMENT_LEN + TAG_LEN) as u64;

fn file_cipher(key: &SecretKey, file_id: &[u8], salt: &[u8]) -> Aes256Gcm {
    let mut info = b"noflex/file/v1\0".to_vec();
    info.extend_from_slice(file_id);
    let mut okm = [0u8; SecretKey::LEN];
    // Expanding to one hash length can't fail.
    let _ = Hkdf::<Sha256>::new(Some(salt), key.as_bytes()).expand(&info, &mut okm);
    let cipher = Aes256Gcm::new((&okm).into());
    okm.zeroize();
    cipher
}

fn nonce(index: u64, last: bool) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[3..11].copy_from_slice(&index.to_be_bytes());
    nonce[11] = u8::from(last);
    nonce
}

/// How many segments a sealed body of `sealed_len` bytes holds, and the
/// plaintext length, or `None` when no sealed body is that long.
fn layout(sealed_len: u64) -> Option<(u64, u64)> {
    if sealed_len < TAG_LEN as u64 {
        return None;
    }
    let segments = sealed_len.div_ceil(SEALED_SEGMENT_LEN);
    let last = sealed_len - (segments - 1) * SEALED_SEGMENT_LEN;
    // A last segment holding nothing but a tag is only the whole of an
    // empty file; anywhere else the segment before it would have been last.
    if last < TAG_LEN as u64 || (last == TAG_LEN as u64 && segments > 1) {
        return None;
    }
    Some((segments, sealed_len - segments * TAG_LEN as u64))
}

/// The plaintext length of a sealed file `file_len` bytes long.
///
/// # Errors
/// [`CryptoError::Corrupt`] when no sealed file is that long.
pub fn plaintext_len(file_len: u64) -> Result<u64, CryptoError> {
    file_len
        .checked_sub(HEADER_LEN as u64)
        .and_then(layout)
        .map(|(_, len)| len)
        .ok_or(CryptoError::Corrupt)
}

/// Where an unfinished stream `file_len` bytes long can carry on: how many
/// whole segments it holds, the plaintext bytes they hold, and the length to
/// cut it back to, dropping a segment it was partway through writing.
/// `None` when it's too short to hold a header.
pub fn resume_point(file_len: u64) -> Option<(u64, u64, u64)> {
    let body = file_len.checked_sub(HEADER_LEN as u64)?;
    let segments = body / SEALED_SEGMENT_LEN;
    Some((
        segments,
        segments * SEGMENT_LEN as u64,
        HEADER_LEN as u64 + segments * SEALED_SEGMENT_LEN,
    ))
}

/// [`resume_point`], for a stream that may carry on: `None` also when
/// anything lies past its last whole segment, which was sealed under the
/// nonce the next segment would take, so it must start over under a new
/// salt instead.
pub fn clean_resume_point(file_len: u64) -> Option<(u64, u64, u64)> {
    resume_point(file_len).filter(|(_, _, keep)| *keep == file_len)
}

/// Seals what's written to it into `inner`, a segment at a time.
///
/// Nothing is complete until [`finish`](Self::finish): dropping the writer
/// leaves a file that won't open.
pub struct EncryptingWriter<W: Write> {
    inner: W,
    cipher: Aes256Gcm,
    header: [u8; HEADER_LEN],
    buffer: Vec<u8>,
    index: u64,
}

impl<W: Write> EncryptingWriter<W> {
    /// Start sealing a file named `file_id` under `key`, writing the header
    /// to `inner` at once.
    ///
    /// # Errors
    /// Writing the header failed, or the OS had no randomness for the salt.
    pub fn new(key: &SecretKey, file_id: &[u8], mut inner: W) -> io::Result<Self> {
        let salt = random::<SALT_LEN>()?;
        let mut header = [0u8; HEADER_LEN];
        header[..4].copy_from_slice(MAGIC);
        header[4] = VERSION;
        header[5] = SEGMENT_SHIFT;
        header[6..].copy_from_slice(&salt);
        inner.write_all(&header)?;
        Ok(Self {
            inner,
            cipher: file_cipher(key, file_id, &salt),
            header,
            buffer: Vec::with_capacity(SEGMENT_LEN + TAG_LEN),
            index: 0,
        })
    }

    /// Carry on sealing a stream that stopped before
    /// [`finish`](Self::finish), whose first `segments` segments `inner`
    /// already holds and is positioned after; [`resume_point`] says how many
    /// a partial file has and where to cut it. `header` is the file's first
    /// [`HEADER_LEN`] bytes. Never carry on over bytes past the last whole
    /// segment with plaintext that may differ from what they sealed; see
    /// [`clean_resume_point`].
    ///
    /// # Errors
    /// `header` isn't a sealed file's header ([`io::ErrorKind::InvalidData`]).
    pub fn resume(
        key: &SecretKey,
        file_id: &[u8],
        header: &[u8],
        segments: u64,
        inner: W,
    ) -> io::Result<Self> {
        let header: [u8; HEADER_LEN] = header.try_into().map_err(|_| CryptoError::Corrupt)?;
        if &header[..4] != MAGIC || header[4] != VERSION || header[5] != SEGMENT_SHIFT {
            return Err(CryptoError::Corrupt.into());
        }
        Ok(Self {
            inner,
            cipher: file_cipher(key, file_id, &header[6..]),
            header,
            buffer: Vec::with_capacity(SEGMENT_LEN + TAG_LEN),
            index: segments,
        })
    }

    /// Plaintext bytes sealed into `inner` so far: what a stream that stops
    /// now will [`resume`](Self::resume) after, since a segment is sealed
    /// only once the next byte arrives.
    pub fn sealed_len(&self) -> u64 {
        self.index * SEGMENT_LEN as u64
    }

    fn seal(&mut self, last: bool) -> io::Result<()> {
        let tag = self
            .cipher
            .encrypt_in_place_detached(
                Nonce::from_slice(&nonce(self.index, last)),
                &self.header,
                &mut self.buffer,
            )
            .map_err(|_| CryptoError::Corrupt)?;
        self.buffer.extend_from_slice(&tag);
        self.inner.write_all(&self.buffer)?;
        self.buffer.clear();
        self.index += 1;
        Ok(())
    }

    /// Seal the last segment and hand back the writer underneath, unflushed.
    ///
    /// # Errors
    /// Writing to `inner` failed.
    pub fn finish(mut self) -> io::Result<W> {
        self.seal(true)?;
        Ok(self.inner)
    }
}

impl<W: Write> Write for EncryptingWriter<W> {
    fn write(&mut self, mut data: &[u8]) -> io::Result<usize> {
        let written = data.len();
        while !data.is_empty() {
            // A full segment waits for more data before it's sealed: only
            // then is it known not to be the last.
            if self.buffer.len() == SEGMENT_LEN {
                self.seal(false)?;
            }
            let take = (SEGMENT_LEN - self.buffer.len()).min(data.len());
            self.buffer.extend_from_slice(&data[..take]);
            data = &data[take..];
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Reads and seeks a sealed file as its plaintext, opening only the
/// segments a read touches.
///
/// Every read is authenticated before it's returned; one that meets a
/// damaged segment fails with [`io::ErrorKind::InvalidData`].
pub struct DecryptingReader<R: Read + Seek> {
    inner: R,
    cipher: Aes256Gcm,
    header: [u8; HEADER_LEN],
    segments: u64,
    len: u64,
    pos: u64,
    /// The segment last opened, by index.
    open: Option<(u64, Vec<u8>)>,
}

impl<R: Read + Seek> DecryptingReader<R> {
    /// Open the file named `file_id` sealed under `key`.
    ///
    /// # Errors
    /// Reading `inner` failed, or it isn't a sealed file
    /// ([`io::ErrorKind::InvalidData`]). A file sealed under another key or
    /// id opens, and fails at its first read.
    pub fn new(key: &SecretKey, file_id: &[u8], mut inner: R) -> io::Result<Self> {
        let file_len = inner.seek(SeekFrom::End(0))?;
        inner.seek(SeekFrom::Start(0))?;
        let mut header = [0u8; HEADER_LEN];
        inner.read_exact(&mut header).map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => CryptoError::Corrupt.into(),
            _ => e,
        })?;
        if &header[..4] != MAGIC || header[4] != VERSION || header[5] != SEGMENT_SHIFT {
            return Err(CryptoError::Corrupt.into());
        }
        let (segments, len) = layout(file_len - HEADER_LEN as u64).ok_or(CryptoError::Corrupt)?;
        Ok(Self {
            cipher: file_cipher(key, file_id, &header[6..]),
            inner,
            header,
            segments,
            len,
            pos: 0,
            open: None,
        })
    }

    /// The plaintext length.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn open_segment(&mut self, index: u64) -> io::Result<&[u8]> {
        if self.open.as_ref().is_none_or(|(open, _)| *open != index) {
            let last = index + 1 == self.segments;
            let plain = if last {
                self.len - index * SEGMENT_LEN as u64
            } else {
                SEGMENT_LEN as u64
            };
            let mut buffer = self.open.take().map(|(_, b)| b).unwrap_or_default();
            buffer.resize(plain as usize + TAG_LEN, 0);
            self.inner.seek(SeekFrom::Start(
                HEADER_LEN as u64 + index * SEALED_SEGMENT_LEN,
            ))?;
            self.inner.read_exact(&mut buffer)?;
            let tag = Tag::clone_from_slice(&buffer[plain as usize..]);
            buffer.truncate(plain as usize);
            self.cipher
                .decrypt_in_place_detached(
                    Nonce::from_slice(&nonce(index, last)),
                    &self.header,
                    &mut buffer,
                    &tag,
                )
                .map_err(|_| CryptoError::Corrupt)?;
            self.open = Some((index, buffer));
        }
        Ok(self
            .open
            .as_ref()
            .map(|(_, b)| b.as_slice())
            .unwrap_or_default())
    }
}

impl<R: Read + Seek> Read for DecryptingReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        let index = self.pos / SEGMENT_LEN as u64;
        let offset = (self.pos % SEGMENT_LEN as u64) as usize;
        let segment = self.open_segment(index)?;
        let n = (segment.len() - offset).min(out.len());
        out[..n].copy_from_slice(&segment[offset..offset + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for DecryptingReader<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(delta) => self.len.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.pos.checked_add_signed(delta),
        };
        self.pos = target
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use proptest::prelude::*;

    use super::*;

    fn seal(key: &SecretKey, id: &[u8], plain: &[u8]) -> Vec<u8> {
        let mut writer = EncryptingWriter::new(key, id, Vec::new()).unwrap();
        // Uneven writes, so segments straddle them.
        for chunk in plain.chunks(7919) {
            writer.write_all(chunk).unwrap();
        }
        writer.finish().unwrap()
    }

    fn open(key: &SecretKey, id: &[u8], sealed: Vec<u8>) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        DecryptingReader::new(key, id, Cursor::new(sealed))?.read_to_end(&mut out)?;
        Ok(out)
    }

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    #[test]
    fn round_trips_at_segment_boundaries() {
        let key = SecretKey::generate().unwrap();
        for len in [
            0,
            1,
            SEGMENT_LEN - 1,
            SEGMENT_LEN,
            SEGMENT_LEN + 1,
            3 * SEGMENT_LEN,
        ] {
            let plain = sample(len);
            let sealed = seal(&key, b"file", &plain);
            assert_eq!(plaintext_len(sealed.len() as u64).unwrap(), len as u64);
            assert_eq!(open(&key, b"file", sealed).unwrap(), plain, "length {len}");
        }
    }

    #[test]
    fn rewriting_a_file_never_repeats_its_ciphertext() {
        let key = SecretKey::generate().unwrap();
        let plain = sample(1000);
        assert_ne!(seal(&key, b"file", &plain), seal(&key, b"file", &plain));
    }

    #[test]
    fn opens_only_under_its_key_and_id() {
        let key = SecretKey::generate().unwrap();
        let sealed = seal(&key, b"file", &sample(5000));
        assert!(open(&key, b"other", sealed.clone()).is_err());
        assert!(open(&SecretKey::generate().unwrap(), b"file", sealed).is_err());
    }

    #[test]
    fn refuses_tampering_truncation_and_reordering() {
        let key = SecretKey::generate().unwrap();
        let plain = sample(3 * SEGMENT_LEN + 100);
        let sealed = seal(&key, b"file", &plain);

        let mut flipped = sealed.clone();
        flipped[HEADER_LEN + SEGMENT_LEN + 5] ^= 1;
        assert!(open(&key, b"file", flipped).is_err());

        let mut salted = sealed.clone();
        salted[10] ^= 1;
        assert!(
            open(&key, b"file", salted).is_err(),
            "the header is covered"
        );

        // Cut back to a whole number of segments: the new last one was
        // sealed as a middle one.
        let cut = HEADER_LEN + 2 * (SEGMENT_LEN + TAG_LEN);
        assert!(open(&key, b"file", sealed[..cut].to_vec()).is_err());

        let first = HEADER_LEN..HEADER_LEN + SEGMENT_LEN + TAG_LEN;
        let second = first.end..first.end + SEGMENT_LEN + TAG_LEN;
        let mut swapped = sealed[..HEADER_LEN].to_vec();
        swapped.extend_from_slice(&sealed[second.clone()]);
        swapped.extend_from_slice(&sealed[first]);
        swapped.extend_from_slice(&sealed[second.end..]);
        assert!(open(&key, b"file", swapped).is_err());

        assert!(open(&key, b"file", sealed[..HEADER_LEN - 1].to_vec()).is_err());
        assert!(open(&key, b"file", b"not sealed at all, not even close".to_vec()).is_err());
    }

    #[test]
    fn an_unfinished_writer_leaves_a_file_that_wont_open() {
        let key = SecretKey::generate().unwrap();
        let mut sealed = Vec::new();
        {
            let mut writer = EncryptingWriter::new(&key, b"file", &mut sealed).unwrap();
            writer.write_all(&sample(2 * SEGMENT_LEN + 10)).unwrap();
        }
        assert!(open(&key, b"file", sealed).is_err());
    }

    #[test]
    fn an_interrupted_stream_resumes_where_its_segments_end() {
        let key = SecretKey::generate().unwrap();
        let plain = sample(3 * SEGMENT_LEN + 4321);
        let mut writer = EncryptingWriter::new(&key, b"up", Vec::new()).unwrap();
        // Two and a half segments arrive, then the connection drops.
        writer
            .write_all(&plain[..2 * SEGMENT_LEN + SEGMENT_LEN / 2])
            .unwrap();
        assert_eq!(writer.sealed_len(), 2 * SEGMENT_LEN as u64);
        let mut partial = writer.inner;
        partial.extend_from_slice(&[0xEE; 100]); // a torn write
        let (segments, offset, keep) = resume_point(partial.len() as u64).unwrap();
        assert_eq!((segments, offset), (2, 2 * SEGMENT_LEN as u64));
        partial.truncate(keep as usize);
        let header = partial[..HEADER_LEN].to_vec();
        let mut writer = EncryptingWriter::resume(&key, b"up", &header, segments, partial).unwrap();
        writer.write_all(&plain[offset as usize..]).unwrap();
        assert_eq!(open(&key, b"up", writer.finish().unwrap()).unwrap(), plain);
        assert_eq!(resume_point(3), None);
        assert!(EncryptingWriter::resume(&key, b"up", &[0; HEADER_LEN], 0, Vec::new()).is_err());
    }

    #[test]
    fn a_stream_with_anything_past_its_segments_starts_over() {
        let whole = (HEADER_LEN + 2 * (SEGMENT_LEN + TAG_LEN)) as u64;
        assert_eq!(
            clean_resume_point(whole),
            Some((2, 2 * SEGMENT_LEN as u64, whole))
        );
        // A torn write, or a finished last segment, sealed the next nonce.
        assert_eq!(clean_resume_point(whole + 100), None);
        assert_eq!(clean_resume_point(whole + TAG_LEN as u64 + 1), None);
        assert_eq!(
            clean_resume_point(HEADER_LEN as u64),
            Some((0, 0, HEADER_LEN as u64))
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn any_range_reads_what_was_written(
            len in 0usize..(3 * SEGMENT_LEN + 999),
            start_frac in 0.0f64..1.0,
            take in 0usize..(2 * SEGMENT_LEN),
        ) {
            let key = SecretKey::from_bytes([9; SecretKey::LEN]);
            let plain = sample(len);
            let sealed = seal(&key, b"range", &plain);
            let mut reader = DecryptingReader::new(&key, b"range", Cursor::new(sealed)).unwrap();
            prop_assert_eq!(reader.len(), len as u64);
            let start = (len as f64 * start_frac) as usize;
            reader.seek(SeekFrom::Start(start as u64)).unwrap();
            let mut got = vec![0u8; take];
            let mut filled = 0;
            loop {
                let n = reader.read(&mut got[filled..]).unwrap();
                if n == 0 { break; }
                filled += n;
            }
            let end = (start + take).min(len);
            prop_assert_eq!(&got[..filled], &plain[start..end]);
        }
    }
}
