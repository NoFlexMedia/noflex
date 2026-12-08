// SPDX-License-Identifier: AGPL-3.0-only
//
// What the viewer shows of a capture with more than one picture in it: a
// motion photo's clip, played while toggled on or while the picture is held,
// and a burst's or Top Shot's other frames, one of which can stand in for
// the cover. As the web's viewer does.

import 'package:flutter/foundation.dart';
import 'package:signals_flutter/signals_flutter.dart';

/// One picture in the viewer's strip of a capture's frames.
@immutable
class StripFrame {
  const StripFrame({
    required this.key,
    required this.label,
    this.thumbUrl,
    this.thumbhash,
    this.pictureUrl,
    this.isFile = false,
    this.cover = false,
  });

  final String key;
  final String label;

  /// Small, for the strip; null draws [pictureUrl] small instead.
  final String? thumbUrl;
  final String? thumbhash;

  /// Screen-sized, for showing in place of the cover.
  final String? pictureUrl;

  /// [pictureUrl] is the frame's own file, full size and in the format it
  /// was taken (`photoStill` draws it), not a picture the server made.
  final bool isFile;

  /// The capture's own picture, which picking puts back.
  final bool cover;
}

/// A burst's frames, cover first, then Top Shot's other frames of the
/// moment; empty when there's only the one picture.
///
/// [burst] is `burstFrames` (the cover among them), [frames] the `FRAME`
/// files. Frames that aren't a still the app decodes are left out.
List<StripFrame> stripFramesOf({
  required String coverId,
  required List<
    ({String workId, String? thumbUrl, String? thumbhash, String? previewUrl})
  >
  burst,
  required List<({String id, String url, String mime})> frames,
}) {
  final drawable = [
    for (final frame in frames)
      if (_decodable(frame.mime)) frame,
  ];
  final strip = <StripFrame>[];
  if (burst.length > 1) {
    for (final (i, frame) in burst.indexed) {
      strip.add(
        StripFrame(
          key: frame.workId,
          label: 'Frame ${i + 1} of ${burst.length}',
          thumbUrl: frame.thumbUrl,
          thumbhash: frame.thumbhash,
          pictureUrl: frame.previewUrl,
          cover: frame.workId == coverId,
        ),
      );
    }
  }
  if (drawable.isEmpty) return strip;
  if (strip.isEmpty) {
    strip.add(StripFrame(key: coverId, label: 'As taken', cover: true));
  }
  for (final (i, frame) in drawable.indexed) {
    strip.add(
      StripFrame(
        key: frame.id,
        label: 'Another shot of the moment, ${i + 1} of ${drawable.length}',
        pictureUrl: frame.url,
        isFile: true,
      ),
    );
  }
  return strip;
}

/// Flutter's formats, and libmpv's stills (`utils/stills/`).
bool _decodable(String mime) => const {
  'image/jpeg',
  'image/png',
  'image/webp',
  'image/gif',
  'image/bmp',
  'image/avif',
  'image/heic',
  'image/heif',
  'image/jxl',
  'image/tiff',
}.contains(mime);

/// Whether a still's clip is playing, and which frame of its strip shows.
class CaptureState {
  /// Whether the one shown has a clip, once its details are read.
  final hasMotion = signal(false);

  /// Toggled on: the clip loops until it's toggled off.
  final motionOn = signal(false);

  /// Held: the clip plays once while the picture is pressed.
  final holding = signal(false);

  /// The strip's frame shown in place of the cover; null is the cover.
  final picked = signal<String?>(null);

  late final playing = computed(
    () =>
        hasMotion.value &&
        (motionOn.value || holding.value) &&
        picked.value == null,
  );

  /// The clip loops while toggled on, and plays through once while held.
  late final looping = computed(() => motionOn.value);

  void toggleMotion() => batch(() {
    motionOn.value = !motionOn.value;
    // Playing the clip is playing the capture as taken.
    if (motionOn.value) picked.value = null;
  });

  /// A press held on the picture; nothing plays without a clip.
  void hold() {
    if (hasMotion.value && picked.value == null) holding.value = true;
  }

  void release() => holding.value = false;

  /// A clip played through once while held stops at its end.
  void ended() {
    if (!motionOn.value) holding.value = false;
  }

  void pick(StripFrame frame) => batch(() {
    picked.value = frame.cover ? null : frame.key;
    holding.value = false;
    motionOn.value = false;
  });

  /// Another photo is shown.
  void reset({bool hasMotion = false}) => batch(() {
    this.hasMotion.value = hasMotion;
    motionOn.value = false;
    holding.value = false;
    picked.value = null;
  });
}
