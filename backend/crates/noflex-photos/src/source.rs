// SPDX-License-Identifier: AGPL-3.0-only

//! Reading parts of a file without holding it whole.
//!
//! An upload can be a gigapixel panorama, and what's read of it here is
//! metadata: a few segments at its head, a HEIF's `meta` box, a gain map.
//! [`Source`] reads ranges, from a buffer or from anything seekable (a
//! sealed file decrypted as it's read), and every reader caps how much it
//! takes.

use std::io::{Read, Seek, SeekFrom};

/// A file read by ranges.
pub trait Source {
    /// The file's length in bytes.
    fn len(&self) -> u64;

    /// Whether the file is empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Up to `len` bytes from `offset`: fewer only where the file ends.
    ///
    /// # Errors
    /// Whatever reading the file fails with.
    fn read_at(&mut self, offset: u64, len: usize) -> std::io::Result<Vec<u8>>;
}

impl Source for &[u8] {
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }

    fn read_at(&mut self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(<[u8]>::len(self));
        let end = start.saturating_add(len).min(<[u8]>::len(self));
        Ok(self[start..end].to_vec())
    }
}

/// A [`Source`] over a reader that seeks.
pub struct Seekable<R> {
    inner: R,
    len: u64,
}

impl<R: Read + Seek> Seekable<R> {
    /// # Errors
    /// Seeking to find the length failed.
    pub fn new(mut inner: R) -> std::io::Result<Self> {
        let len = inner.seek(SeekFrom::End(0))?;
        Ok(Self { inner, len })
    }

    pub fn into_inner(self) -> R {
        self.inner
    }
}

impl<R: Read + Seek> Source for Seekable<R> {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        let len = usize::try_from(self.len.saturating_sub(offset))
            .unwrap_or(usize::MAX)
            .min(len);
        self.inner.seek(SeekFrom::Start(offset))?;
        let mut out = vec![0; len];
        self.inner.read_exact(&mut out)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ranges_and_stops_at_the_end() {
        let bytes: &[u8] = b"0123456789";
        let mut buffer = bytes;
        let mut seekable = Seekable::new(std::io::Cursor::new(bytes.to_vec())).expect("seek");
        for source in [&mut buffer as &mut dyn Source, &mut seekable] {
            assert_eq!(source.len(), 10);
            assert_eq!(source.read_at(2, 3).expect("read"), b"234");
            assert_eq!(source.read_at(8, 5).expect("read"), b"89");
            assert!(source.read_at(12, 5).expect("read").is_empty());
        }
    }
}
