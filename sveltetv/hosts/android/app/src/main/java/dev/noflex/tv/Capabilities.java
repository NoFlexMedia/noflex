// SPDX-License-Identifier: AGPL-3.0-only
//
// What this box decodes and its display shows, as facts in the page's terms:
// the platform's constants are named here, and src/lib/player/android.ts turns
// the facts into the server's ClientCapabilities.

package dev.noflex.tv;

import android.app.Activity;
import android.content.Context;
import android.media.MediaCodecInfo;
import android.media.MediaCodecInfo.CodecCapabilities;
import android.media.MediaCodecInfo.CodecProfileLevel;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.os.Build;
import android.view.Display;
import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.audio.AudioCapabilities;
import java.util.LinkedHashSet;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

@OptIn(markerClass = UnstableApi.class)
final class Capabilities {
    private Capabilities() {}

    // Mime types MediaFormat names only from later APIs.
    private static final String AV1 = "video/av01";
    private static final String DOLBY_VISION = "video/dolby-vision";
    private static final String TRUEHD = "audio/true-hd";
    private static final String DTS = "audio/vnd.dts";

    private static final String[][] VIDEO = {
        {"H264", MediaFormat.MIMETYPE_VIDEO_AVC},
        {"H265", MediaFormat.MIMETYPE_VIDEO_HEVC},
        {"AV1", AV1},
        {"VP9", MediaFormat.MIMETYPE_VIDEO_VP9},
        {"VP8", MediaFormat.MIMETYPE_VIDEO_VP8},
    };

    private static final String[][] AUDIO = {
        {"AAC", MediaFormat.MIMETYPE_AUDIO_AAC},
        {"AC3", "audio/ac3"},
        {"EAC3", "audio/eac3"},
        {"TRUEHD", TRUEHD},
        {"DTS", DTS},
        {"MP3", MediaFormat.MIMETYPE_AUDIO_MPEG},
        {"OPUS", MediaFormat.MIMETYPE_AUDIO_OPUS},
        {"FLAC", MediaFormat.MIMETYPE_AUDIO_FLAC},
        {"VORBIS", MediaFormat.MIMETYPE_AUDIO_VORBIS},
    };

    // Levels in the server's (ffprobe's) units: H.264 and VP9 level × 10, HEVC
    // level × 30, AV1 seq_level_idx. HEVC's high tier counts as its level.
    private static final int[][] AVC_LEVELS = {
        {CodecProfileLevel.AVCLevel1, 10}, {CodecProfileLevel.AVCLevel1b, 9}, {CodecProfileLevel.AVCLevel11, 11},
        {CodecProfileLevel.AVCLevel12, 12}, {CodecProfileLevel.AVCLevel13, 13}, {CodecProfileLevel.AVCLevel2, 20},
        {CodecProfileLevel.AVCLevel21, 21}, {CodecProfileLevel.AVCLevel22, 22}, {CodecProfileLevel.AVCLevel3, 30},
        {CodecProfileLevel.AVCLevel31, 31}, {CodecProfileLevel.AVCLevel32, 32}, {CodecProfileLevel.AVCLevel4, 40},
        {CodecProfileLevel.AVCLevel41, 41}, {CodecProfileLevel.AVCLevel42, 42}, {CodecProfileLevel.AVCLevel5, 50},
        {CodecProfileLevel.AVCLevel51, 51}, {CodecProfileLevel.AVCLevel52, 52}, {CodecProfileLevel.AVCLevel6, 60},
        {CodecProfileLevel.AVCLevel61, 61}, {CodecProfileLevel.AVCLevel62, 62},
    };
    private static final int[][] HEVC_LEVELS = {
        {CodecProfileLevel.HEVCMainTierLevel1, 30}, {CodecProfileLevel.HEVCHighTierLevel1, 30},
        {CodecProfileLevel.HEVCMainTierLevel2, 60}, {CodecProfileLevel.HEVCHighTierLevel2, 60},
        {CodecProfileLevel.HEVCMainTierLevel21, 63}, {CodecProfileLevel.HEVCHighTierLevel21, 63},
        {CodecProfileLevel.HEVCMainTierLevel3, 90}, {CodecProfileLevel.HEVCHighTierLevel3, 90},
        {CodecProfileLevel.HEVCMainTierLevel31, 93}, {CodecProfileLevel.HEVCHighTierLevel31, 93},
        {CodecProfileLevel.HEVCMainTierLevel4, 120}, {CodecProfileLevel.HEVCHighTierLevel4, 120},
        {CodecProfileLevel.HEVCMainTierLevel41, 123}, {CodecProfileLevel.HEVCHighTierLevel41, 123},
        {CodecProfileLevel.HEVCMainTierLevel5, 150}, {CodecProfileLevel.HEVCHighTierLevel5, 150},
        {CodecProfileLevel.HEVCMainTierLevel51, 153}, {CodecProfileLevel.HEVCHighTierLevel51, 153},
        {CodecProfileLevel.HEVCMainTierLevel52, 156}, {CodecProfileLevel.HEVCHighTierLevel52, 156},
        {CodecProfileLevel.HEVCMainTierLevel6, 180}, {CodecProfileLevel.HEVCHighTierLevel6, 180},
        {CodecProfileLevel.HEVCMainTierLevel61, 183}, {CodecProfileLevel.HEVCHighTierLevel61, 183},
        {CodecProfileLevel.HEVCMainTierLevel62, 186}, {CodecProfileLevel.HEVCHighTierLevel62, 186},
    };
    private static final int[][] AV1_LEVELS = {
        {CodecProfileLevel.AV1Level2, 0}, {CodecProfileLevel.AV1Level21, 1}, {CodecProfileLevel.AV1Level22, 2},
        {CodecProfileLevel.AV1Level23, 3}, {CodecProfileLevel.AV1Level3, 4}, {CodecProfileLevel.AV1Level31, 5},
        {CodecProfileLevel.AV1Level32, 6}, {CodecProfileLevel.AV1Level33, 7}, {CodecProfileLevel.AV1Level4, 8},
        {CodecProfileLevel.AV1Level41, 9}, {CodecProfileLevel.AV1Level42, 10}, {CodecProfileLevel.AV1Level43, 11},
        {CodecProfileLevel.AV1Level5, 12}, {CodecProfileLevel.AV1Level51, 13}, {CodecProfileLevel.AV1Level52, 14},
        {CodecProfileLevel.AV1Level53, 15}, {CodecProfileLevel.AV1Level6, 16}, {CodecProfileLevel.AV1Level61, 17},
        {CodecProfileLevel.AV1Level62, 18}, {CodecProfileLevel.AV1Level63, 19},
    };
    private static final int[][] VP9_LEVELS = {
        {CodecProfileLevel.VP9Level1, 10}, {CodecProfileLevel.VP9Level11, 11}, {CodecProfileLevel.VP9Level2, 20},
        {CodecProfileLevel.VP9Level21, 21}, {CodecProfileLevel.VP9Level3, 30}, {CodecProfileLevel.VP9Level31, 31},
        {CodecProfileLevel.VP9Level4, 40}, {CodecProfileLevel.VP9Level41, 41}, {CodecProfileLevel.VP9Level5, 50},
        {CodecProfileLevel.VP9Level51, 51}, {CodecProfileLevel.VP9Level52, 52}, {CodecProfileLevel.VP9Level6, 60},
        {CodecProfileLevel.VP9Level61, 61}, {CodecProfileLevel.VP9Level62, 62},
    };

    private static final int[][] DOLBY_VISION_PROFILES = {
        {CodecProfileLevel.DolbyVisionProfileDvheStn, 5},
        {CodecProfileLevel.DolbyVisionProfileDvheDtb, 7},
        {CodecProfileLevel.DolbyVisionProfileDvheSt, 8},
        {CodecProfileLevel.DolbyVisionProfileDvavSe, 9},
        {CodecProfileLevel.DolbyVisionProfileDvav110, 10},
    };

    // The sizes a decoder is asked about, largest first, as the web's probe does.
    private static final int[][] SIZES = {{7680, 4320}, {3840, 2160}, {2560, 1440}, {1920, 1080}, {1280, 720}};

    static String facts(Activity activity) throws JSONException {
        // As Media3 lists them, so the decoders counted are the ones it would pick from.
        MediaCodecInfo[] codecs = new MediaCodecList(MediaCodecList.ALL_CODECS).getCodecInfos();
        JSONArray video = new JSONArray();
        JSONArray audio = new JSONArray();
        Set<Integer> dolbyVision = new LinkedHashSet<>();
        for (MediaCodecInfo info : codecs) {
            if (info.isEncoder()) continue;
            for (String type : info.getSupportedTypes()) {
                for (String[] codec : VIDEO) {
                    if (codec[1].equalsIgnoreCase(type)) video.put(videoDecoder(codec[0], info, info.getCapabilitiesForType(type)));
                }
                for (String[] codec : AUDIO) {
                    if (codec[1].equalsIgnoreCase(type)) audio.put(audioDecoder(codec[0], info, info.getCapabilitiesForType(type)));
                }
                if (DOLBY_VISION.equalsIgnoreCase(type)) {
                    for (CodecProfileLevel level : info.getCapabilitiesForType(type).profileLevels) {
                        for (int[] profile : DOLBY_VISION_PROFILES) {
                            if (level.profile == profile[0]) dolbyVision.add(profile[1]);
                        }
                    }
                }
            }
        }
        return new JSONObject()
                .put("sdk", Build.VERSION.SDK_INT)
                .put("model", Build.MANUFACTURER + " " + Build.MODEL)
                .put("video", video)
                .put("dolbyVision", new JSONArray(dolbyVision))
                .put("hdr", hdr(activity))
                .put("audio", audio)
                .put("passthrough", passthrough(activity))
                .toString();
    }

    private static boolean hardware(MediaCodecInfo info) {
        if (Build.VERSION.SDK_INT >= 29) return info.isHardwareAccelerated();
        String name = info.getName().toLowerCase();
        return !name.startsWith("omx.google.") && !name.startsWith("c2.android.") && !name.contains(".sw.");
    }

    private static JSONObject videoDecoder(String codec, MediaCodecInfo info, CodecCapabilities capabilities) throws JSONException {
        Set<String> profiles = new LinkedHashSet<>();
        int level = -1;
        boolean tenBit = false;
        boolean hdr10Plus = false;
        for (CodecProfileLevel entry : capabilities.profileLevels) {
            String profile = profileName(codec, entry.profile);
            if (profile == null) continue;
            profiles.add(profile);
            level = Math.max(level, levelOf(codec, entry.level));
            tenBit |= isTenBit(codec, entry.profile);
            hdr10Plus |= entry.profile == CodecProfileLevel.HEVCProfileMain10HDR10Plus
                    || entry.profile == CodecProfileLevel.AV1ProfileMain10HDR10Plus
                    || entry.profile == CodecProfileLevel.VP9Profile2HDR10Plus
                    || entry.profile == CodecProfileLevel.VP9Profile3HDR10Plus;
        }
        JSONObject out = new JSONObject()
                .put("codec", codec)
                .put("name", info.getName())
                .put("hardware", hardware(info))
                .put("profiles", new JSONArray(profiles))
                .put("maxLevel", level < 0 ? JSONObject.NULL : level)
                .put("tenBit", tenBit)
                .put("hdr10Plus", hdr10Plus);
        MediaCodecInfo.VideoCapabilities sizes = capabilities.getVideoCapabilities();
        if (sizes != null) {
            out.put("maxWidth", sizes.getSupportedWidths().getUpper());
            out.put("maxHeight", sizes.getSupportedHeights().getUpper());
            for (int[] size : SIZES) {
                if (sizes.isSizeSupported(size[0], size[1])) {
                    out.put("maxPixels", size[0] * size[1]);
                    break;
                }
            }
        }
        return out;
    }

    private static String profileName(String codec, int profile) {
        switch (codec) {
            case "H264":
                if (profile == CodecProfileLevel.AVCProfileConstrainedBaseline) return "H264_CONSTRAINED_BASELINE";
                if (profile == CodecProfileLevel.AVCProfileBaseline) return "H264_BASELINE";
                if (profile == CodecProfileLevel.AVCProfileMain) return "H264_MAIN";
                if (profile == CodecProfileLevel.AVCProfileHigh || profile == CodecProfileLevel.AVCProfileConstrainedHigh) return "H264_HIGH";
                if (profile == CodecProfileLevel.AVCProfileHigh10) return "H264_HIGH10";
                return null;
            case "H265":
                if (profile == CodecProfileLevel.HEVCProfileMain) return "HEVC_MAIN";
                return isTenBit(codec, profile) ? "HEVC_MAIN10" : null;
            case "AV1":
                // Main carries 8 and 10 bits alike.
                return profile == CodecProfileLevel.AV1ProfileMain8 || isTenBit(codec, profile) ? "AV1_MAIN" : null;
            case "VP9":
                if (profile == CodecProfileLevel.VP9Profile0) return "VP9_PROFILE0";
                if (profile == CodecProfileLevel.VP9Profile1) return "VP9_PROFILE1";
                if (profile == CodecProfileLevel.VP9Profile2 || profile == CodecProfileLevel.VP9Profile2HDR || profile == CodecProfileLevel.VP9Profile2HDR10Plus) return "VP9_PROFILE2";
                if (profile == CodecProfileLevel.VP9Profile3 || profile == CodecProfileLevel.VP9Profile3HDR || profile == CodecProfileLevel.VP9Profile3HDR10Plus) return "VP9_PROFILE3";
                return null;
            default:
                // VP8 has no profiles the server tells apart.
                return null;
        }
    }

    private static boolean isTenBit(String codec, int profile) {
        switch (codec) {
            case "H264":
                return profile == CodecProfileLevel.AVCProfileHigh10;
            case "H265":
                return profile == CodecProfileLevel.HEVCProfileMain10
                        || profile == CodecProfileLevel.HEVCProfileMain10HDR10
                        || profile == CodecProfileLevel.HEVCProfileMain10HDR10Plus;
            case "AV1":
                return profile == CodecProfileLevel.AV1ProfileMain10
                        || profile == CodecProfileLevel.AV1ProfileMain10HDR10
                        || profile == CodecProfileLevel.AV1ProfileMain10HDR10Plus;
            case "VP9":
                return profile != CodecProfileLevel.VP9Profile0 && profile != CodecProfileLevel.VP9Profile1;
            default:
                return false;
        }
    }

    private static int levelOf(String codec, int level) {
        int[][] table;
        switch (codec) {
            case "H264": table = AVC_LEVELS; break;
            case "H265": table = HEVC_LEVELS; break;
            case "AV1": table = AV1_LEVELS; break;
            case "VP9": table = VP9_LEVELS; break;
            default: return -1;
        }
        for (int[] entry : table) {
            if (entry[0] == level) return entry[1];
        }
        return -1;
    }

    private static JSONObject audioDecoder(String codec, MediaCodecInfo info, CodecCapabilities capabilities) throws JSONException {
        MediaCodecInfo.AudioCapabilities audio = capabilities.getAudioCapabilities();
        return new JSONObject()
                .put("codec", codec)
                .put("name", info.getName())
                .put("maxChannels", audio == null ? 2 : audio.getMaxInputChannelCount());
    }

    /** The HDR formats the display shows, less any the viewer turned off in the system's settings. */
    @SuppressWarnings("deprecation")
    private static JSONArray hdr(Activity activity) {
        JSONArray out = new JSONArray();
        if (Build.VERSION.SDK_INT < 24) return out;
        Display display = Build.VERSION.SDK_INT >= 30 ? activity.getDisplay() : activity.getWindowManager().getDefaultDisplay();
        Display.HdrCapabilities capabilities = display == null ? null : display.getHdrCapabilities();
        if (capabilities == null) return out;
        for (int type : capabilities.getSupportedHdrTypes()) {
            if (type == Display.HdrCapabilities.HDR_TYPE_HDR10) out.put("HDR10");
            else if (type == Display.HdrCapabilities.HDR_TYPE_HLG) out.put("HLG");
            else if (type == Display.HdrCapabilities.HDR_TYPE_HDR10_PLUS) out.put("HDR10_PLUS");
            else if (type == Display.HdrCapabilities.HDR_TYPE_DOLBY_VISION) out.put("DOLBY_VISION");
        }
        return out;
    }

    /** What reaches the TV or a receiver over HDMI as it is, for it to decode. */
    private static JSONObject passthrough(Activity activity) throws JSONException {
        AudioCapabilities capabilities = AudioCapabilities.getCapabilities(activity);
        return new JSONObject()
                .put("codecs", passedThrough(capabilities))
                .put("atmos", capabilities.supportsEncoding(C.ENCODING_E_AC3_JOC))
                .put("maxChannels", capabilities.getMaxChannelCount());
    }

    /** Whether any sound reaches the TV or a receiver encoded, where nothing here can shape it. */
    static boolean passesThrough(Context context) {
        return passedThrough(AudioCapabilities.getCapabilities(context)).length() > 0;
    }

    private static JSONArray passedThrough(AudioCapabilities capabilities) {
        JSONArray codecs = new JSONArray();
        if (capabilities.supportsEncoding(C.ENCODING_AC3)) codecs.put("AC3");
        if (capabilities.supportsEncoding(C.ENCODING_E_AC3) || capabilities.supportsEncoding(C.ENCODING_E_AC3_JOC)) codecs.put("EAC3");
        if (capabilities.supportsEncoding(C.ENCODING_DOLBY_TRUEHD)) codecs.put("TRUEHD");
        if (capabilities.supportsEncoding(C.ENCODING_DTS) || capabilities.supportsEncoding(C.ENCODING_DTS_HD)) codecs.put("DTS");
        return codecs;
    }
}
