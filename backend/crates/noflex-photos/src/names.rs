// SPDX-License-Identifier: AGPL-3.0-only

//! Pairing files the way cameras name them, for when the files arrive
//! without the phone to say what belongs together: a folder import, a
//! Google Takeout.

/// What a file is in a Live Photo pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveRole {
    Still,
    Clip,
}

const STILL_EXTENSIONS: [&str; 4] = ["heic", "heif", "jpg", "jpeg"];
const CLIP_EXTENSIONS: [&str; 2] = ["mov", "mp4"];

/// The key a Live Photo's still and clip share, and which of the two
/// `file_name` is: `IMG_1234.HEIC` and `IMG_1234.MOV` both key to
/// `img_1234`. Files in the same folder with the same key, taken within a
/// few seconds, are one Live Photo.
pub fn live_pair_key(file_name: &str) -> Option<(String, LiveRole)> {
    let (stem, extension) = file_name.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    let role = if STILL_EXTENSIONS.contains(&extension.as_str()) {
        LiveRole::Still
    } else if CLIP_EXTENSIONS.contains(&extension.as_str()) {
        LiveRole::Clip
    } else {
        return None;
    };
    (!stem.is_empty()).then(|| (stem.to_lowercase(), role))
}

/// A frame of a burst, as its file name tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurstFrame {
    /// What every frame of the burst shares.
    pub burst: String,
    /// Whether the camera picked this frame to stand for the burst.
    pub cover: bool,
}

/// The burst `file_name` belongs to, for cameras that name bursts: Pixel's
/// `00001IMG_00001_BURST20200722120509153.jpg`, with `_COVER` on the frame
/// it picked.
pub fn burst_frame(file_name: &str) -> Option<BurstFrame> {
    let upper = file_name.to_ascii_uppercase();
    let start = upper.find("_BURST")? + 1;
    let digits = upper[start + "BURST".len()..]
        .chars()
        .take_while(char::is_ascii_digit)
        .count();
    if digits < 14 {
        return None;
    }
    Some(BurstFrame {
        burst: upper[start..start + "BURST".len() + digits].to_string(),
        cover: upper.contains("_COVER"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_live_photo_stills_and_clips() {
        assert_eq!(
            live_pair_key("IMG_1234.HEIC"),
            Some(("img_1234".into(), LiveRole::Still))
        );
        assert_eq!(
            live_pair_key("IMG_1234.mov"),
            Some(("img_1234".into(), LiveRole::Clip))
        );
        assert_eq!(live_pair_key("notes.txt"), None);
        assert_eq!(live_pair_key(".mov"), None);
    }

    #[test]
    fn reads_pixel_bursts() {
        assert_eq!(
            burst_frame("00000IMG_00000_BURST20200722120509153_COVER.jpg"),
            Some(BurstFrame {
                burst: "BURST20200722120509153".into(),
                cover: true,
            })
        );
        assert_eq!(
            burst_frame("00001IMG_00001_BURST20200722120509153.jpg").map(|f| f.cover),
            Some(false)
        );
        assert_eq!(burst_frame("PXL_20240101_120000000.jpg"), None);
        assert_eq!(burst_frame("my_BURST1.jpg"), None);
    }
}
