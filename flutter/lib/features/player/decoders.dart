// SPDX-License-Identifier: AGPL-3.0-only
//
// What this device decodes, as the player measured it, and the two decisions
// that follow: which version of a title to prefer, and what to tell the server.
// Pure, so the policy is testable without a device.

import '../../models/media_probe.dart';

/// How a device would decode a picture, best first.
enum DecodeTier {
  /// Needs the server to transcode, or can't keep up.
  server,
  software,
  hardware,
}

/// A picture size and depth that decoded.
class DecodeCeiling {
  const DecodeCeiling(this.pixels, this.bitDepth);

  factory DecodeCeiling.fromJson(List<dynamic> json) =>
      DecodeCeiling(json[0] as int, json[1] as int);

  final int pixels;
  final int bitDepth;

  bool covers(int pixels, int bitDepth) =>
      pixels <= this.pixels && bitDepth <= this.bitDepth;

  List<int> toJson() => [pixels, bitDepth];
}

const pixels720p = 1280 * 720;
const pixels1080p = 1920 * 1080;
const pixels2160p = 3840 * 2160;
const pixels4320p = 7680 * 4320;

/// Frames a second software has to decode a size at to be trusted with it: a
/// 24 fps film with half again in hand, for the rest of the player and for a
/// phone that warms up.
const softwareFps = 36.0;

/// The largest picture software keeps up with, from how many frames a second
/// it decoded of the 4K speed clip. dav1d's work grows with the picture (8K
/// takes 3.7 times as long as 4K), so one measurement places every size.
DecodeCeiling softwareCeilingFrom(double fps2160p) {
  for (final pixels in const [pixels4320p, pixels2160p, pixels1080p]) {
    if (fps2160p * pixels2160p / pixels >= softwareFps) {
      return DecodeCeiling(pixels, 10);
    }
  }
  return const DecodeCeiling(pixels720p, 10);
}

/// The server's video codec names, in the spelling the probe report uses.
const measuredCodecs = ['h264', 'h265', 'av1', 'vp9'];

class DecoderProfile {
  const DecoderProfile({
    this.hardware = const {},
    required this.softwareCeiling,
    this.audioDecoders = const {},
    this.hwdecApi,
  });

  factory DecoderProfile.fromJson(Map<String, dynamic> json) => DecoderProfile(
    hardware: (json['hardware'] as Map).cast<String, dynamic>().map(
      (codec, list) => MapEntry(codec, [
        for (final entry in list as List) DecodeCeiling.fromJson(entry as List),
      ]),
    ),
    softwareCeiling: DecodeCeiling.fromJson(json['software'] as List),
    audioDecoders: Set<String>.from(json['audio'] as List),
    hwdecApi: json['api'] as String?,
  );

  /// Per codec, every size and depth that decoded in hardware.
  final Map<String, List<DecodeCeiling>> hardware;

  /// The most software can do in real time here, measured on AV1, the costliest
  /// codec it decodes, with a clip that has a film's detail and grain: black
  /// frames would say nothing about a film. The other codecs cost less.
  final DecodeCeiling softwareCeiling;

  /// libmpv's audio decoders by codec name, as this build of it says: a
  /// system's libmpv on Linux, or an older one, can lack some.
  final Set<String> audioDecoders;

  /// libmpv's name for what it used, such as `mediacodec-copy`.
  final String? hwdecApi;

  Map<String, dynamic> toJson() => {
    'hardware': hardware.map(
      (codec, list) => MapEntry(codec, [for (final c in list) c.toJson()]),
    ),
    'software': softwareCeiling.toJson(),
    'audio': audioDecoders.toList(),
    'api': hwdecApi,
  };

  DecodeTier tierOf(VideoProbe video) {
    final depth = video.bitDepth ?? 8;
    final ceilings = hardware[video.codec] ?? const [];
    if (ceilings.any((c) => c.covers(video.pixels, depth))) {
      return DecodeTier.hardware;
    }
    return softwareCeiling.covers(video.pixels, depth)
        ? DecodeTier.software
        : DecodeTier.server;
  }

  /// A file played in software despite the measurement: trust what happened.
  /// A real film at a higher level or profile can miss where a probe clip hit.
  DecoderProfile withoutHardware(VideoProbe video) {
    final depth = video.bitDepth ?? 8;
    final remaining = [
      for (final ceiling in hardware[video.codec] ?? const <DecodeCeiling>[])
        if (ceiling.pixels < video.pixels || ceiling.bitDepth < depth) ceiling,
    ];
    return DecoderProfile(
      hardware: {...hardware, video.codec: remaining},
      softwareCeiling: softwareCeiling,
      audioDecoders: audioDecoders,
      hwdecApi: hwdecApi,
    );
  }
}

/// One file of an edition, as version selection sees it.
class MediaVersion {
  const MediaVersion({
    required this.id,
    required this.editionId,
    required this.partIndex,
    required this.sizeBytes,
    required this.probe,
    this.path = '',
    this.container,
  });

  final String id;
  final String editionId;

  /// Files sharing a part index are alternate versions; distinct indexes are
  /// parts of one long cut.
  final int partIndex;
  final int sizeBytes;
  final MediaProbe probe;
  final String path;
  final String? container;

  String? get label => probe.versionLabel;
  String get fileName => path.split(RegExp(r'[/\\]')).last;
}

/// The versions of one part, best for this device first: what decodes in
/// hardware, then the most picture the display can show, then SDR over an HDR
/// master (the player has to tone-map that), then whatever costs less.
List<MediaVersion> rankVersions(
  List<MediaVersion> versions,
  DecoderProfile profile, {
  required int displayPixels,
}) {
  int tier(MediaVersion v) => v.probe.video == null
      ? DecodeTier.software.index
      : profile.tierOf(v.probe.video!).index;
  int shown(MediaVersion v) {
    final pixels = v.probe.video?.pixels ?? 0;
    return pixels < displayPixels ? pixels : displayPixels;
  }

  final ranked = [...versions];
  ranked.sort((a, b) {
    final byTier = tier(b).compareTo(tier(a));
    if (byTier != 0) return byTier;
    final byPicture = shown(b).compareTo(shown(a));
    if (byPicture != 0) return byPicture;
    final byHdr = (a.probe.video?.isHdr == true ? 1 : 0).compareTo(
      b.probe.video?.isHdr == true ? 1 : 0,
    );
    if (byHdr != 0) return byHdr;
    final byPixels = (a.probe.video?.pixels ?? 0).compareTo(
      b.probe.video?.pixels ?? 0,
    );
    if (byPixels != 0) return byPixels;
    return a.sizeBytes.compareTo(b.sizeBytes);
  });
  return ranked;
}

/// The edition to open and its first part's best version.
class EditionChoice {
  const EditionChoice(this.editionId, this.best);
  final String editionId;
  final MediaVersion? best;
}

/// Which edition to open when the viewer hasn't said: the first in the server's
/// order with anything on disk, at its first part's best version. An edition is
/// a different cut, often of a different length, so how well its versions play
/// never moves the viewer to another one; only versions of one cut are ranked.
EditionChoice? pickEdition(
  List<(String editionId, List<MediaVersion> versions)> editions,
  DecoderProfile profile, {
  required int displayPixels,
}) {
  for (final (editionId, versions) in editions) {
    final firstPart = firstPartOf(versions);
    if (firstPart.isEmpty) continue;
    final ranked = rankVersions(
      firstPart,
      profile,
      displayPixels: displayPixels,
    );
    return EditionChoice(editionId, ranked.first);
  }
  return null;
}

List<MediaVersion> firstPartOf(List<MediaVersion> versions) {
  if (versions.isEmpty) return const [];
  final first = versions
      .map((v) => v.partIndex)
      .reduce((a, b) => a < b ? a : b);
  return [
    for (final version in versions)
      if (version.partIndex == first) version,
  ];
}
