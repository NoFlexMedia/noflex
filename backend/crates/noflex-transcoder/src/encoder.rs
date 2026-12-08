// SPDX-License-Identifier: AGPL-3.0-only

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The hardware family an [`Encoder`] runs on. The server resolves
/// a single one of these at startup from runtime detection, then
/// `stream` maps it onto a concrete encoder per transcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HwBackend {
    Software,
    Vaapi,
    VideoToolbox,
    Mf,
    Nvenc,
    Qsv,
    Amf,
}

/// Which ffmpeg video encoder (`-c:v`) a re-encode runs. Audio encoders
/// are chosen per codec in `ffmpeg_argv::audio_encoder_flag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "encoder", rename_all = "snake_case")]
pub enum Encoder {
    /// Software x264/x265/svt-av1.
    Software264,
    Software265,
    SoftwareAv1,
    /// Linux VAAPI.
    Vaapi264,
    Vaapi265,
    VaapiAv1,
    /// macOS VideoToolbox.
    VideoToolbox264,
    VideoToolbox265,
    /// Windows MediaFoundation.
    Mf264,
    Mf265,
    /// NVIDIA NVENC.
    Nvenc264,
    Nvenc265,
    NvencAv1,
    /// Intel QSV.
    Qsv264,
    Qsv265,
    QsvAv1,
    /// AMD AMF.
    Amf264,
    Amf265,
    AmfAv1,
}

impl Encoder {
    pub fn backend(self) -> HwBackend {
        match self {
            Encoder::Software264 | Encoder::Software265 | Encoder::SoftwareAv1 => {
                HwBackend::Software
            }
            Encoder::Vaapi264 | Encoder::Vaapi265 | Encoder::VaapiAv1 => HwBackend::Vaapi,
            Encoder::VideoToolbox264 | Encoder::VideoToolbox265 => HwBackend::VideoToolbox,
            Encoder::Mf264 | Encoder::Mf265 => HwBackend::Mf,
            Encoder::Nvenc264 | Encoder::Nvenc265 | Encoder::NvencAv1 => HwBackend::Nvenc,
            Encoder::Qsv264 | Encoder::Qsv265 | Encoder::QsvAv1 => HwBackend::Qsv,
            Encoder::Amf264 | Encoder::Amf265 | Encoder::AmfAv1 => HwBackend::Amf,
        }
    }

    pub fn video_flag(self) -> &'static str {
        match self {
            Encoder::Software264 => "libx264",
            Encoder::Software265 => "libx265",
            Encoder::SoftwareAv1 => "libsvtav1",
            Encoder::Vaapi264 => "h264_vaapi",
            Encoder::Vaapi265 => "hevc_vaapi",
            Encoder::VaapiAv1 => "av1_vaapi",
            Encoder::VideoToolbox264 => "h264_videotoolbox",
            Encoder::VideoToolbox265 => "hevc_videotoolbox",
            Encoder::Mf264 => "h264_mf",
            Encoder::Mf265 => "hevc_mf",
            Encoder::Nvenc264 => "h264_nvenc",
            Encoder::Nvenc265 => "hevc_nvenc",
            Encoder::NvencAv1 => "av1_nvenc",
            Encoder::Qsv264 => "h264_qsv",
            Encoder::Qsv265 => "hevc_qsv",
            Encoder::QsvAv1 => "av1_qsv",
            Encoder::Amf264 => "h264_amf",
            Encoder::Amf265 => "hevc_amf",
            Encoder::AmfAv1 => "av1_amf",
        }
    }

    pub fn is_hardware(self) -> bool {
        self.backend() != HwBackend::Software
    }

    /// What makes `-force_key_frames` cut a segment: NVENC, QSV and AMF
    /// turn a forced frame into a plain I-frame unless told to make it an
    /// IDR, and the HLS muxer only cuts on IDRs, leaving the encoder's own
    /// GOP (250 frames on NVENC) as the segment length. VAAPI and
    /// VideoToolbox make a forced frame an IDR already.
    pub fn forced_keyframe_args(self) -> &'static [&'static str] {
        match self.backend() {
            HwBackend::Nvenc => &["-forced-idr", "1"],
            HwBackend::Qsv | HwBackend::Amf => &["-forced_idr", "1"],
            _ => &[],
        }
    }

    /// Options before the first input opening the device the encoder
    /// works on. VAAPI encodes on `vaapi_device`, the detected render node
    /// or the canonical default. Quick Sync opens a session of its own, on
    /// that node under Linux and on Direct3D 11 under Windows, and makes it
    /// the filters' device: `hwupload` needs one to make its frames, or the
    /// encode fails before its first frame. The rest need nothing.
    pub fn extra_args(self, vaapi_device: Option<&Path>) -> Vec<String> {
        match self.backend() {
            HwBackend::Vaapi => vec![
                "-vaapi_device".to_string(),
                crate::hwdecode::vaapi_device(vaapi_device),
            ],
            HwBackend::Qsv => {
                let device = if cfg!(windows) {
                    "qsv=qs:hw_any".to_string()
                } else {
                    format!(
                        "qsv=qs:hw_any,child_device={}",
                        crate::hwdecode::vaapi_device(vaapi_device)
                    )
                };
                ["-init_hw_device", &device, "-filter_hw_device", "qs"]
                    .map(String::from)
                    .to_vec()
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_encoders_use_libavcodec_names() {
        assert_eq!(Encoder::Software264.video_flag(), "libx264");
        assert_eq!(Encoder::Software265.video_flag(), "libx265");
        assert_eq!(Encoder::SoftwareAv1.video_flag(), "libsvtav1");
    }

    #[test]
    fn vaapi_carries_device_path() {
        // No explicit device: canonical default.
        let args = Encoder::Vaapi264.extra_args(None);
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], "-vaapi_device");
        assert_eq!(args[1], "/dev/dri/renderD128");

        // Detected render node overrides the default.
        let args = Encoder::Vaapi265.extra_args(Some(std::path::Path::new("/dev/dri/renderD129")));
        assert_eq!(args[1], "/dev/dri/renderD129");
    }

    #[test]
    fn forced_keyframes_are_idrs_on_every_backend() {
        assert_eq!(
            Encoder::NvencAv1.forced_keyframe_args(),
            ["-forced-idr", "1"]
        );
        assert_eq!(Encoder::Qsv265.forced_keyframe_args(), ["-forced_idr", "1"]);
        assert!(Encoder::Software264.forced_keyframe_args().is_empty());
    }

    #[test]
    fn quick_sync_opens_its_own_device_for_the_filters() {
        let node = std::path::Path::new("/dev/dri/renderD129");
        let args = Encoder::QsvAv1.extra_args(Some(node));
        let device = if cfg!(windows) {
            "qsv=qs:hw_any"
        } else {
            "qsv=qs:hw_any,child_device=/dev/dri/renderD129"
        };
        assert_eq!(args, ["-init_hw_device", device, "-filter_hw_device", "qs"]);
    }

    #[test]
    fn other_encoders_have_no_extra_args() {
        assert!(Encoder::Software264.extra_args(None).is_empty());
        assert!(Encoder::VideoToolbox264.extra_args(None).is_empty());
        assert!(Encoder::Nvenc264.extra_args(None).is_empty());
        assert!(Encoder::Amf264.extra_args(None).is_empty());
    }

    #[test]
    fn backend_groups_encoders_by_family() {
        assert_eq!(Encoder::Software264.backend(), HwBackend::Software);
        assert_eq!(Encoder::VaapiAv1.backend(), HwBackend::Vaapi);
        assert_eq!(Encoder::VideoToolbox265.backend(), HwBackend::VideoToolbox);
        assert_eq!(Encoder::Mf264.backend(), HwBackend::Mf);
        assert_eq!(Encoder::NvencAv1.backend(), HwBackend::Nvenc);
        assert_eq!(Encoder::Qsv265.backend(), HwBackend::Qsv);
        assert_eq!(Encoder::AmfAv1.backend(), HwBackend::Amf);
    }

    #[test]
    fn hardware_is_everything_but_software() {
        assert!(!Encoder::Software265.is_hardware());
        assert!(Encoder::Vaapi264.is_hardware());
        assert!(Encoder::NvencAv1.is_hardware());
    }
}
