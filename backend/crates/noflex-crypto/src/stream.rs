// SPDX-License-Identifier: AGPL-3.0-only

//! The sealed file format.
//!
//! ```text
//! header   magic "NFXE" | version 1 | log2 segment length | salt[16]
//! segment  nonce[24] | XChaCha20-Poly1305(plaintext[..SEGMENT_LEN]) | tag[16]   (repeated)
//! ```
//!
//! Every segment holds [`SEGMENT_LEN`] bytes of plaintext but the last,
//! which holds the rest (none, for an empty file), so segment `i` starts at
//! a fixed offset and a read opens only the segments it covers.
//!
//! Each segment is sealed under a fresh random nonce, stored before it, and
//! authenticates the header, its index and whether it's the last. So
//! segments can't be reordered or duplicated (the index), dropped from the
//! end or cut short (the last flag), or moved between files (the header's
//! salt, and the file key). The file key is derived from the data key, the
//! file's id and that salt.
//!
//! A stream that stops part way carries on after its last whole segment
//! that authenticates as one more follows ([`resume_point_in`],
//! [`EncryptingWriter::resume`]). What lies past it, a torn write or a
//! finished last segment, is cut away and sealed again under new nonces,
//! which a 192-bit random nonce makes safe without remembering which were
//! used.

use std::io::{self, Read, Seek, SeekFrom, Write};

use chacha20poly1305::{AeadInOut as _, Key, KeyInit as _, Tag, XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize as _;

use crate::{CryptoError, SecretKey, random};

const MAGIC: &[u8; 4] = b"NFXE";
const VERSION: u8 = 1;
const SEGMENT_SHIFT: u8 = 16;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;

/// Bytes of plaintext in every segment but the last.
pub const SEGMENT_LEN: usize = 1 << SEGMENT_SHIFT;
/// Bytes of authentication tag after each segment.
pub const TAG_LEN: usize = 16;
/// Bytes of header before the first segment.
pub const HEADER_LEN: usize = MAGIC.len() + 2 + SALT_LEN;

/// Bytes a segment adds to its plaintext: its nonce and tag.
const OVERHEAD: usize = NONCE_LEN + TAG_LEN;
const SEALED_SEGMENT_LEN: u64 = (SEGMENT_LEN + OVERHEAD) as u64;

fn check_header(header: &[u8]) -> Result<[u8; HEADER_LEN], CryptoError> {
    let header: [u8; HEADER_LEN] = header.try_into().map_err(|_| CryptoError::Corrupt)?;
    if &header[..4] != MAGIC || header[4] != VERSION || header[5] != SEGMENT_SHIFT {
        return Err(CryptoError::Corrupt);
    }
    Ok(header)
}

/// A file's cipher, and the header every segment authenticates.
struct FileCipher {
    cipher: XChaCha20Poly1305,
    header: [u8; HEADER_LEN],
}

impl FileCipher {
    fn new(key: &SecretKey, file_id: &[u8], header: &[u8; HEADER_LEN]) -> Self {
        let mut info = b"noflex/file/v1\0".to_vec();
        info.extend_from_slice(file_id);
        let mut okm = Key::default();
        // Expanding to one hash length can't fail.
        let _ = Hkdf::<Sha256>::new(Some(&header[6..]), key.as_bytes()).expand(&info, &mut okm);
        let cipher = XChaCha20Poly1305::new(&okm);
        okm.as_mut_slice().zeroize();
        Self {
            cipher,
            header: *header,
        }
    }

    /// What a segment authenticates besides itself: the header, its index
    /// and whether it's the last.
    fn aad(&self, index: u64, last: bool) -> [u8; HEADER_LEN + 9] {
        let mut aad = [0u8; HEADER_LEN + 9];
        aad[..HEADER_LEN].copy_from_slice(&self.header);
        aad[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&index.to_be_bytes());
        aad[HEADER_LEN + 8] = u8::from(last);
        aad
    }

    /// Seal `segment`'s plaintext, between room for its nonce and tag, in
    /// place.
    fn seal(&self, index: u64, last: bool, segment: &mut Vec<u8>) -> Result<(), CryptoError> {
        let nonce = random::<NONCE_LEN>()?;
        segment[..NONCE_LEN].copy_from_slice(&nonce);
        let tag = self
            .cipher
            .encrypt_inout_detached(
                &XNonce::from(nonce),
                &self.aad(index, last),
                (&mut segment[NONCE_LEN..]).into(),
            )
            .map_err(|_| CryptoError::Corrupt)?;
        segment.extend_from_slice(&tag);
        Ok(())
    }

    /// Open a sealed segment in place, leaving its plaintext at
    /// `segment[NONCE_LEN..segment.len() - TAG_LEN]`.
    fn open(&self, index: u64, last: bool, segment: &mut [u8]) -> Result<(), CryptoError> {
        if segment.len() < OVERHEAD {
            return Err(CryptoError::Corrupt);
        }
        let (nonce, rest) = segment.split_at_mut(NONCE_LEN);
        let (body, tag) = rest.split_at_mut(rest.len() - TAG_LEN);
        let nonce = XNonce::try_from(&*nonce).map_err(|_| CryptoError::Corrupt)?;
        let tag = Tag::try_from(&*tag).map_err(|_| CryptoError::Corrupt)?;
        self.cipher
            .decrypt_inout_detached(&nonce, &self.aad(index, last), body.into(), &tag)
            .map_err(|_| CryptoError::Corrupt)
    }
}

/// How many segments a sealed body of `sealed_len` bytes holds, and the
/// plaintext length, or `None` when no sealed body is that long.
fn layout(sealed_len: u64) -> Option<(u64, u64)> {
    if sealed_len < OVERHEAD as u64 {
        return None;
    }
    let segments = sealed_len.div_ceil(SEALED_SEGMENT_LEN);
    let last = sealed_len - (segments - 1) * SEALED_SEGMENT_LEN;
    // A last segment holding no plaintext is only the whole of an empty
    // file; anywhere else the segment before it would have been last.
    if last < OVERHEAD as u64 || (last == OVERHEAD as u64 && segments > 1) {
        return None;
    }
    Some((segments, sealed_len - segments * OVERHEAD as u64))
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

/// Where an unfinished stream `file_len` bytes long can carry on, going by
/// its length alone: how many whole segments it holds, the plaintext bytes
/// they hold, and the length to cut it back to, dropping whatever follows
/// them. `None` when it's too short to hold a header.
///
/// It doesn't open anything, so it's an upper bound: what to tell a client
/// that asks how far a stream got. [`resume_point_in`] is the point to
/// carry on from.
pub fn resume_point(file_len: u64) -> Option<(u64, u64, u64)> {
    let body = file_len.checked_sub(HEADER_LEN as u64)?;
    let segments = body / SEALED_SEGMENT_LEN;
    Some((
        segments,
        segments * SEGMENT_LEN as u64,
        HEADER_LEN as u64 + segments * SEALED_SEGMENT_LEN,
    ))
}

/// [`resume_point`], authenticated: the whole segments of the stream
/// `file`, named `file_id` and sealed under `key`, up to the last that
/// opens as one more follows it.
///
/// A finished last segment doesn't, nor does one a crash left torn, so
/// either is dropped and its bytes are sealed again under a fresh nonce.
/// `None` when there's no header, or none in this format, to carry on
/// under: start a new stream instead.
///
/// # Errors
/// Reading `file` failed.
pub fn resume_point_in<R: Read + Seek>(
    key: &SecretKey,
    file_id: &[u8],
    file: &mut R,
) -> io::Result<Option<(u64, u64, u64)>> {
    let Some((mut segments, _, _)) = resume_point(file.seek(SeekFrom::End(0))?) else {
        return Ok(None);
    };
    let mut header = [0u8; HEADER_LEN];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut header)?;
    let Ok(header) = check_header(&header) else {
        return Ok(None);
    };
    let cipher = FileCipher::new(key, file_id, &header);
    let mut segment = vec![0u8; SEALED_SEGMENT_LEN as usize];
    while segments > 0 {
        let index = segments - 1;
        file.seek(SeekFrom::Start(
            HEADER_LEN as u64 + index * SEALED_SEGMENT_LEN,
        ))?;
        file.read_exact(&mut segment)?;
        if cipher.open(index, false, &mut segment).is_ok() {
            break;
        }
        segments = index;
    }
    Ok(resume_point(
        HEADER_LEN as u64 + segments * SEALED_SEGMENT_LEN,
    ))
}

/// Seals what's written to it into `inner`, a segment at a time.
///
/// Nothing is complete until [`finish`](Self::finish): dropping the writer
/// leaves a file that won't open.
pub struct EncryptingWriter<W: Write> {
    inner: W,
    cipher: FileCipher,
    /// Room for a nonce, then the plaintext of the segment being filled.
    buffer: Vec<u8>,
    index: u64,
}

impl<W: Write> EncryptingWriter<W> {
    fn with(
        key: &SecretKey,
        file_id: &[u8],
        header: &[u8; HEADER_LEN],
        inner: W,
        index: u64,
    ) -> Self {
        let mut buffer = Vec::with_capacity(SEALED_SEGMENT_LEN as usize);
        buffer.resize(NONCE_LEN, 0);
        Self {
            inner,
            cipher: FileCipher::new(key, file_id, header),
            buffer,
            index,
        }
    }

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
        Ok(Self::with(key, file_id, &header, inner, 0))
    }

    /// Carry on sealing a stream that stopped before
    /// [`finish`](Self::finish), whose first `segments` segments `inner`
    /// already holds and is positioned after, with nothing past them.
    /// [`resume_point_in`] says how many a partial file has and where to cut
    /// it. `header` is the file's first [`HEADER_LEN`] bytes.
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
        let header = check_header(header)?;
        Ok(Self::with(key, file_id, &header, inner, segments))
    }

    /// Plaintext bytes sealed into `inner` so far: what a stream that stops
    /// now will [`resume`](Self::resume) after, since a segment is sealed
    /// only once the next byte arrives.
    pub fn sealed_len(&self) -> u64 {
        self.index * SEGMENT_LEN as u64
    }

    fn seal(&mut self, last: bool) -> io::Result<()> {
        self.cipher.seal(self.index, last, &mut self.buffer)?;
        self.inner.write_all(&self.buffer)?;
        self.buffer.truncate(NONCE_LEN);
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
        let full = NONCE_LEN + SEGMENT_LEN;
        while !data.is_empty() {
            // A full segment waits for more data before it's sealed: only
            // then is it known not to be the last.
            if self.buffer.len() == full {
                self.seal(false)?;
            }
            let take = (full - self.buffer.len()).min(data.len());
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
    cipher: FileCipher,
    segments: u64,
    len: u64,
    pos: u64,
    /// The segment last opened, by index, sealed as it's stored: its
    /// plaintext sits between the nonce and the tag.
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
        let header = check_header(&header)?;
        let (segments, len) = layout(file_len - HEADER_LEN as u64).ok_or(CryptoError::Corrupt)?;
        Ok(Self {
            cipher: FileCipher::new(key, file_id, &header),
            inner,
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
            buffer.resize(plain as usize + OVERHEAD, 0);
            self.inner.seek(SeekFrom::Start(
                HEADER_LEN as u64 + index * SEALED_SEGMENT_LEN,
            ))?;
            self.inner.read_exact(&mut buffer)?;
            self.cipher.open(index, last, &mut buffer)?;
            self.open = Some((index, buffer));
        }
        Ok(self
            .open
            .as_ref()
            .map(|(_, b)| &b[NONCE_LEN..b.len() - TAG_LEN])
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

    const SEALED: usize = SEALED_SEGMENT_LEN as usize;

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

    fn refused(result: io::Result<Vec<u8>>) -> bool {
        result.is_err_and(|e| e.kind() == io::ErrorKind::InvalidData)
    }

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    /// The sealed bytes of segment `i`.
    fn segment(sealed: &[u8], i: usize) -> &[u8] {
        let start = HEADER_LEN + i * SEALED;
        &sealed[start..(start + SEALED).min(sealed.len())]
    }

    /// A file made of `sealed`'s header and the given segments, in order.
    fn assemble(header: &[u8], segments: &[&[u8]]) -> Vec<u8> {
        let mut out = header[..HEADER_LEN].to_vec();
        for segment in segments {
            out.extend_from_slice(segment);
        }
        out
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
    fn every_segment_takes_a_fresh_nonce() {
        let key = SecretKey::generate().unwrap();
        let plain = vec![0u8; 3 * SEGMENT_LEN + 1];
        let sealed = seal(&key, b"file", &plain);
        let nonces: std::collections::HashSet<_> = (0..4)
            .map(|i| segment(&sealed, i)[..NONCE_LEN].to_vec())
            .collect();
        assert_eq!(nonces.len(), 4);
        assert_ne!(seal(&key, b"file", &plain), sealed);
    }

    #[test]
    fn opens_only_under_its_key_and_id() {
        let key = SecretKey::generate().unwrap();
        let sealed = seal(&key, b"file", &sample(5000));
        assert!(refused(open(&key, b"other", sealed.clone())));
        assert!(refused(open(
            &SecretKey::generate().unwrap(),
            b"file",
            sealed
        )));
    }

    #[test]
    fn refuses_an_altered_header_or_segment() {
        let key = SecretKey::generate().unwrap();
        let sealed = seal(&key, b"file", &sample(3 * SEGMENT_LEN + 100));
        for at in [
            10,                          // the salt
            HEADER_LEN + 3,              // a nonce
            HEADER_LEN + SEALED + 100,   // ciphertext
            HEADER_LEN + 2 * SEALED - 1, // a tag
        ] {
            let mut altered = sealed.clone();
            altered[at] ^= 1;
            assert!(refused(open(&key, b"file", altered)), "byte {at}");
        }
        let mut versioned = sealed.clone();
        versioned[4] = 9;
        assert!(refused(open(&key, b"file", versioned)));
        assert!(refused(open(
            &key,
            b"file",
            sealed[..HEADER_LEN - 1].to_vec()
        )));
        assert!(refused(open(
            &key,
            b"file",
            b"not sealed at all, not even close".to_vec()
        )));
    }

    #[test]
    fn refuses_swapped_segments() {
        let key = SecretKey::generate().unwrap();
        let sealed = seal(&key, b"file", &sample(3 * SEGMENT_LEN + 100));
        let s = |i| segment(&sealed, i);
        let swapped = assemble(&sealed, &[s(1), s(0), s(2), s(3)]);
        assert!(refused(open(&key, b"file", swapped)));
    }

    #[test]
    fn refuses_a_duplicated_segment() {
        let key = SecretKey::generate().unwrap();
        let sealed = seal(&key, b"file", &sample(3 * SEGMENT_LEN + 100));
        let s = |i| segment(&sealed, i);
        // In place of the one after it, and inserted, pushing the rest on.
        assert!(refused(open(
            &key,
            b"file",
            assemble(&sealed, &[s(0), s(0), s(2), s(3)])
        )));
        assert!(refused(open(
            &key,
            b"file",
            assemble(&sealed, &[s(0), s(1), s(1), s(2), s(3)])
        )));
    }

    #[test]
    fn refuses_a_dropped_last_segment() {
        let key = SecretKey::generate().unwrap();
        let sealed = seal(&key, b"file", &sample(3 * SEGMENT_LEN + 100));
        // Cut back to whole segments: the new last one was sealed as a
        // middle one.
        assert!(refused(open(
            &key,
            b"file",
            sealed[..HEADER_LEN + 3 * SEALED].to_vec()
        )));
        assert!(refused(open(
            &key,
            b"file",
            sealed[..HEADER_LEN + SEALED].to_vec()
        )));
    }

    #[test]
    fn refuses_a_segment_out_of_its_place_as_last() {
        let key = SecretKey::generate().unwrap();
        // Two full segments, the second sealed as the last.
        let sealed = seal(&key, b"file", &sample(2 * SEGMENT_LEN));
        let s = |i| segment(&sealed, i);
        // Something appended makes the last one a middle one: reading just
        // it fails, though its index and header are right.
        let extended = assemble(&sealed, &[s(0), s(1), s(1)]);
        let mut reader = DecryptingReader::new(&key, b"file", Cursor::new(extended)).unwrap();
        reader.seek(SeekFrom::Start(SEGMENT_LEN as u64)).unwrap();
        assert_eq!(
            reader.read(&mut [0u8; 10]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        // The first segment still reads: the damage is found where it is.
        reader.seek(SeekFrom::Start(0)).unwrap();
        reader.read_exact(&mut [0u8; 10]).unwrap();
    }

    #[test]
    fn refuses_a_segment_spliced_from_another_file() {
        let key = SecretKey::generate().unwrap();
        let plain = sample(3 * SEGMENT_LEN + 100);
        let sealed = seal(&key, b"file", &plain);
        // The same plaintext, key and id, but its own salt.
        let again = seal(&key, b"file", &plain);
        let other = seal(&key, b"other", &plain);
        for donor in [&again, &other] {
            let s = |i| segment(&sealed, i);
            let spliced = assemble(&sealed, &[s(0), segment(donor, 1), s(2), s(3)]);
            assert!(refused(open(&key, b"file", spliced)));
        }
        // Or a whole body under another file's header.
        let rehomed = assemble(&again, &[&sealed[HEADER_LEN..]]);
        assert!(refused(open(&key, b"file", rehomed)));
    }

    #[test]
    fn refuses_a_file_cut_mid_segment() {
        let key = SecretKey::generate().unwrap();
        let sealed = seal(&key, b"file", &sample(3 * SEGMENT_LEN + 100));
        for cut in [
            sealed.len() - 1,
            sealed.len() - 50,
            HEADER_LEN + 2 * SEALED + SEALED / 2,
            HEADER_LEN + 2 * SEALED + OVERHEAD,
            HEADER_LEN + 2 * SEALED + OVERHEAD - 1,
            HEADER_LEN + 1,
            HEADER_LEN,
        ] {
            assert!(
                refused(open(&key, b"file", sealed[..cut].to_vec())),
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn an_unfinished_writer_leaves_a_file_that_wont_open() {
        let key = SecretKey::generate().unwrap();
        let mut sealed = Vec::new();
        {
            let mut writer = EncryptingWriter::new(&key, b"file", &mut sealed).unwrap();
            writer.write_all(&sample(2 * SEGMENT_LEN + 10)).unwrap();
        }
        assert!(refused(open(&key, b"file", sealed)));
    }

    /// Carry on sealing `partial` where it authenticates, from `plain`.
    fn resume(key: &SecretKey, id: &[u8], mut partial: Vec<u8>, plain: &[u8]) -> Vec<u8> {
        let (segments, offset, keep) = resume_point_in(key, id, &mut Cursor::new(&partial))
            .unwrap()
            .unwrap();
        partial.truncate(keep as usize);
        let header = partial[..HEADER_LEN].to_vec();
        let mut writer = EncryptingWriter::resume(key, id, &header, segments, partial).unwrap();
        writer.write_all(&plain[offset as usize..]).unwrap();
        writer.finish().unwrap()
    }

    #[test]
    fn an_interrupted_stream_resumes_past_a_torn_write() {
        let key = SecretKey::generate().unwrap();
        let plain = sample(3 * SEGMENT_LEN + 4321);
        let mut writer = EncryptingWriter::new(&key, b"up", Vec::new()).unwrap();
        // Two and a half segments arrive, then the connection drops.
        writer
            .write_all(&plain[..2 * SEGMENT_LEN + SEGMENT_LEN / 2])
            .unwrap();
        assert_eq!(writer.sealed_len(), 2 * SEGMENT_LEN as u64);
        let mut partial = writer.inner;
        let whole = partial.len();
        // A torn write: the next segment, sealed then cut off.
        partial.extend_from_slice(&[0xEE; SEALED + 100]);
        assert_eq!(resume_point(partial.len() as u64).unwrap().0, 3);
        assert_eq!(
            resume_point_in(&key, b"up", &mut Cursor::new(&partial)).unwrap(),
            Some((2, 2 * SEGMENT_LEN as u64, whole as u64)),
            "the torn segment doesn't authenticate"
        );
        let resumed = resume(&key, b"up", partial, &plain);
        assert_eq!(open(&key, b"up", resumed).unwrap(), plain);
    }

    #[test]
    fn a_finished_stream_resumes_before_its_last_segment() {
        let key = SecretKey::generate().unwrap();
        let plain = sample(3 * SEGMENT_LEN + 10);
        // Finished at two whole segments, the second sealed as the last.
        let finished = seal(&key, b"up", &plain[..2 * SEGMENT_LEN]);
        let (segments, offset, keep) = resume_point_in(&key, b"up", &mut Cursor::new(&finished))
            .unwrap()
            .unwrap();
        assert_eq!((segments, offset), (1, SEGMENT_LEN as u64));
        let old = segment(&finished, 1)[..NONCE_LEN].to_vec();
        let resumed = resume(&key, b"up", finished.clone(), &plain);
        assert_eq!(keep as usize, HEADER_LEN + SEALED);
        assert_ne!(
            segment(&resumed, 1)[..NONCE_LEN],
            old[..],
            "the segment is sealed again under a new nonce"
        );
        assert_eq!(open(&key, b"up", resumed).unwrap(), plain);
    }

    #[test]
    fn a_stream_with_nothing_to_carry_on_from_starts_over() {
        let key = SecretKey::generate().unwrap();
        let sealed = seal(&key, b"up", &sample(2 * SEGMENT_LEN + 5));
        let at =
            |bytes: &[u8], id: &[u8]| resume_point_in(&key, id, &mut Cursor::new(bytes)).unwrap();
        assert_eq!(at(&sealed[..3], b"up"), None, "no header");
        let mut foreign = sealed.clone();
        foreign[4] = 9;
        assert_eq!(at(&foreign, b"up"), None, "not this format");
        assert_eq!(
            at(&sealed, b"other"),
            Some((0, 0, HEADER_LEN as u64)),
            "nothing opens under another id"
        );
        assert_eq!(
            at(&sealed[..HEADER_LEN], b"up"),
            Some((0, 0, HEADER_LEN as u64))
        );
        assert!(EncryptingWriter::resume(&key, b"up", &[0; HEADER_LEN], 0, Vec::new()).is_err());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn any_length_round_trips(
            len in prop_oneof![
                0usize..(3 * SEGMENT_LEN + 999),
                (1usize..4).prop_flat_map(|n| (n * SEGMENT_LEN - 2)..(n * SEGMENT_LEN + 2)),
            ],
        ) {
            let key = SecretKey::from_bytes([3; SecretKey::LEN]);
            let plain = sample(len);
            let sealed = seal(&key, b"any", &plain);
            prop_assert_eq!(plaintext_len(sealed.len() as u64).unwrap(), len as u64);
            prop_assert_eq!(open(&key, b"any", sealed).unwrap(), plain);
        }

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

        #[test]
        fn a_stream_cut_anywhere_resumes_whole(
            len in 1usize..(3 * SEGMENT_LEN + 999),
            stop_frac in 0.0f64..1.0,
            tail in 0usize..(SEALED + 10),
            finish in any::<bool>(),
        ) {
            let key = SecretKey::from_bytes([5; SecretKey::LEN]);
            let plain = sample(len);
            let stop = (len as f64 * stop_frac) as usize;
            let mut writer = EncryptingWriter::new(&key, b"cut", Vec::new()).unwrap();
            writer.write_all(&plain[..stop]).unwrap();
            let mut partial = if finish { writer.finish().unwrap() } else { writer.inner };
            partial.extend(std::iter::repeat_n(0xA5, tail));
            let resumed = resume(&key, b"cut", partial, &plain);
            prop_assert_eq!(open(&key, b"cut", resumed).unwrap(), plain);
        }
    }
}
