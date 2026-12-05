// SPDX-License-Identifier: AGPL-3.0-only

//! Whether a still is really an animation: a GIF of more than one frame, an
//! animated WebP or PNG, or an AVIF image sequence.

/// Whether `bytes` hold an animation a browser plays.
pub(crate) fn is_animated(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return gif_frames(bytes) > 1;
    }
    if bytes.len() >= 21 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        // An extended WebP's flags say whether it carries animation.
        return &bytes[12..16] == b"VP8X" && bytes[20] & 0x02 != 0;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png_has_actl(bytes);
    }
    avif_is_sequence(bytes)
}

/// Frames in a GIF, counting no further than two.
fn gif_frames(bytes: &[u8]) -> usize {
    let Some(&packed) = bytes.get(10) else {
        return 0;
    };
    let mut at = 13;
    if packed & 0x80 != 0 {
        at += 3 << ((packed & 0x07) + 1);
    }
    let mut frames = 0;
    // Skips data sub-blocks, each a length then that many bytes, to the
    // empty one ending them.
    let skip_blocks = |mut at: usize| -> Option<usize> {
        loop {
            let len = usize::from(*bytes.get(at)?);
            at += 1 + len;
            if len == 0 {
                return Some(at);
            }
        }
    };
    while let Some(&block) = bytes.get(at) {
        match block {
            0x21 => match skip_blocks(at + 2) {
                Some(next) => at = next,
                None => break,
            },
            0x2C => {
                frames += 1;
                if frames > 1 {
                    break;
                }
                let Some(&local) = bytes.get(at + 9) else {
                    break;
                };
                at += 10;
                if local & 0x80 != 0 {
                    at += 3 << ((local & 0x07) + 1);
                }
                // The LZW code size, then the image data.
                match skip_blocks(at + 1) {
                    Some(next) => at = next,
                    None => break,
                }
            }
            _ => break,
        }
    }
    frames
}

/// Whether a PNG has an animation control chunk before its image data.
fn png_has_actl(bytes: &[u8]) -> bool {
    let mut at = 8;
    while at + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        match &bytes[at + 4..at + 8] {
            b"acTL" => return true,
            b"IDAT" | b"IEND" => return false,
            _ => {}
        }
        at = at.saturating_add(12).saturating_add(len as usize);
    }
    false
}

/// Whether an ISO-BMFF file's `ftyp` names it an AVIF image sequence.
fn avif_is_sequence(bytes: &[u8]) -> bool {
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let end = size.clamp(16, bytes.len());
    // The major brand, then the compatible ones after the minor version.
    let (compatible, _) = bytes[16..end].as_chunks::<4>();
    bytes[8..12] == *b"avis" || compatible.iter().any(|brand| brand == b"avis")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1×1 GIF of `frames` frames, with a global colour table and a
    /// graphic control extension before each.
    fn gif(frames: usize) -> Vec<u8> {
        let mut out = b"GIF89a\x01\x00\x01\x00\x80\x00\x00".to_vec();
        out.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        out.extend_from_slice(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\x00\x00\x00");
        for _ in 0..frames {
            out.extend_from_slice(b"\x21\xF9\x04\x00\x0A\x00\x00\x00");
            out.extend_from_slice(b"\x2C\x00\x00\x00\x00\x01\x00\x01\x00\x00");
            out.extend_from_slice(b"\x02\x02\x44\x01\x00");
        }
        out.push(0x3B);
        out
    }

    #[test]
    fn tells_animations_from_stills() {
        assert!(!is_animated(&gif(1)));
        assert!(is_animated(&gif(3)));

        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0A\0\0\0".to_vec();
        webp.extend_from_slice(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(is_animated(&webp));
        webp[20] = 0x10;
        assert!(!is_animated(&webp), "alpha alone");

        let png = |chunk: &[u8; 4]| {
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            out.extend_from_slice(&[0, 0, 0, 0]);
            out.extend_from_slice(chunk);
            out.extend_from_slice(&[0; 4]);
            out
        };
        assert!(is_animated(&png(b"acTL")));
        assert!(!is_animated(&png(b"IDAT")));

        let ftyp = |major: &[u8; 4], compatible: &[u8; 4]| {
            let mut out = vec![0, 0, 0, 20];
            out.extend_from_slice(b"ftyp");
            out.extend_from_slice(major);
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(compatible);
            out
        };
        assert!(is_animated(&ftyp(b"avis", b"msf1")));
        assert!(is_animated(&ftyp(b"avif", b"avis")));
        assert!(!is_animated(&ftyp(b"avif", b"mif1")));
        assert!(!is_animated(b"\xFF\xD8\xFF\xE0"));
    }
}
