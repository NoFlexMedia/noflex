// SPDX-License-Identifier: AGPL-3.0-only
//
// How the storage saver makes a library's video copies, as the web's
// `lib/photos/videoEncoding.ts` and `VideoEncodingChoice.svelte` say it: one
// card per way the administrator allows and the server runs, best first.

import 'package:material_ui/material_ui.dart';

import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../theme.dart';
import '../../widgets/nf_chip.dart';

/// What an encoding is, in words, and what it saves and how fast it is out
/// of 4 (null for keeping originals).
typedef EncodingInfo = ({
  String title,
  String Function(String? hardware) hint,
  int? saves,
  int? speed,
});

String _on(String? hardware) => hardware == null ? '' : ' on $hardware';

EncodingInfo encodingInfo(GPhotoVideoEncoding encoding) => switch (encoding) {
  GPhotoVideoEncoding.AV1_HARDWARE => (
    title: 'AV1 · graphics card',
    hint: (hardware) => 'Small copies, made quickly${_on(hardware)}.',
    saves: 3,
    speed: 4,
  ),
  GPhotoVideoEncoding.AV1_SOFTWARE => (
    title: 'AV1 · processor',
    hint: (_) => 'The smallest copies. Slow: a long 4K video can take hours.',
    saves: 4,
    speed: 1,
  ),
  GPhotoVideoEncoding.H264_HARDWARE => (
    title: 'H.264 · graphics card',
    hint: (hardware) =>
        'Plays on anything, made quickly${_on(hardware)}. Shrinks only large '
        'files from older cameras.',
    saves: 1,
    speed: 4,
  ),
  GPhotoVideoEncoding.H264_SOFTWARE => (
    title: 'H.264 · processor',
    hint: (_) =>
        'Plays on anything, with the processor’s smaller copies. Shrinks '
        'only large files from older cameras.',
    saves: 2,
    speed: 2,
  ),
  _ => (
    title: 'Keep originals',
    hint: (_) => 'Videos stay exactly as uploaded and take their full size.',
    saves: null,
    speed: null,
  ),
};

const videoEfforts = [
  (GPhotoVideoEffort.QUICK, 'Quick'),
  (GPhotoVideoEffort.BALANCED, 'Balanced'),
  (GPhotoVideoEffort.THOROUGH, 'Thorough'),
];

/// The efforts up to [most], in order.
List<(GPhotoVideoEffort, String)> effortsUpTo(GPhotoVideoEffort most) =>
    videoEfforts.sublist(0, videoEfforts.indexWhere((e) => e.$1 == most) + 1);

bool isSoftware(GPhotoVideoEncoding encoding) =>
    encoding == GPhotoVideoEncoding.AV1_SOFTWARE ||
    encoding == GPhotoVideoEncoding.H264_SOFTWARE;

/// What an effort costs and saves, against Balanced.
String effortHint(GPhotoVideoEncoding encoding, GPhotoVideoEffort effort) {
  final av1 = encoding == GPhotoVideoEncoding.AV1_SOFTWARE;
  return switch (effort) {
    GPhotoVideoEffort.QUICK =>
      av1
          ? 'About twice as fast; copies about a tenth larger.'
          : 'About twice as fast; copies a little larger.',
    GPhotoVideoEffort.THOROUGH =>
      av1
          ? 'Copies about 7% smaller, for half again the time.'
          : 'Copies a little smaller, for about three times the time.',
    _ => 'The usual trade-off between time and size.',
  };
}

/// Which videos get a copy at all under [encoding]; null when none do.
String? whichVideos(GPhotoVideoEncoding encoding) => switch (encoding) {
  GPhotoVideoEncoding.AV1_HARDWARE || GPhotoVideoEncoding.AV1_SOFTWARE =>
    'HEVC, which many browsers can’t play, and older formats are converted '
        'whenever the copy is smaller. H.264 and VP9 are copied only when that '
        'saves a third, which most phone videos don’t.',
  GPhotoVideoEncoding.H264_HARDWARE || GPhotoVideoEncoding.H264_SOFTWARE =>
    'Only older formats (MJPEG, MPEG-2, DV) and generously recorded H.264 are '
        're-encoded. HEVC, VP9, AV1 and HDR videos keep their originals, which '
        'an H.264 copy would make larger or flatten.',
  _ => null,
};

/// One offered encoding: what it is and the GPU it runs on.
typedef VideoOption = ({GPhotoVideoEncoding encoding, String? hardware});

/// The cards to pick a library's video encoding from, with the effort under
/// a processor's card once it's picked.
class VideoEncodingChoice extends StatelessWidget {
  const VideoEncodingChoice({
    super.key,
    required this.offered,
    required this.recommended,
    required this.maxEffort,
    required this.value,
    required this.effort,
    required this.onChanged,
    required this.onEffort,
  });

  final List<VideoOption> offered;
  final GPhotoVideoEncoding recommended;
  final GPhotoVideoEffort maxEffort;
  final GPhotoVideoEncoding value;
  final GPhotoVideoEffort effort;
  final ValueChanged<GPhotoVideoEncoding> onChanged;
  final ValueChanged<GPhotoVideoEffort> onEffort;

  @override
  Widget build(BuildContext context) {
    final efforts = effortsUpTo(maxEffort);
    final which = whichVideos(value);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final option in offered) ...[
          _Card(
            option: option,
            on: option.encoding == value,
            recommended: option.encoding == recommended,
            onTap: () => onChanged(option.encoding),
            effort:
                option.encoding == value &&
                    isSoftware(value) &&
                    efforts.length > 1
                ? Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      const SizedBox(height: 8),
                      Wrap(
                        spacing: 6,
                        children: [
                          for (final (choice, label) in efforts)
                            NfChip(
                              label,
                              selected: effort == choice,
                              onTap: () => onEffort(choice),
                            ),
                        ],
                      ),
                      const SizedBox(height: 4),
                      Text(effortHint(value, effort), style: NfType.caption),
                    ],
                  )
                : null,
          ),
          const SizedBox(height: 8),
        ],
        if (which != null) Text(which, style: NfType.caption),
      ],
    );
  }
}

class _Card extends StatelessWidget {
  const _Card({
    required this.option,
    required this.on,
    required this.recommended,
    required this.onTap,
    this.effort,
  });

  final VideoOption option;
  final bool on;
  final bool recommended;
  final VoidCallback onTap;
  final Widget? effort;

  @override
  Widget build(BuildContext context) {
    final info = encodingInfo(option.encoding);
    return Semantics(
      inMutuallyExclusiveGroup: true,
      checked: on,
      child: Material(
        color: on ? NfColors.accentSoft : NfColors.surface,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(NfRadii.m),
          side: BorderSide(
            color: on ? NfColors.accent.withValues(alpha: 0.5) : NfColors.line,
          ),
        ),
        child: InkWell(
          borderRadius: BorderRadius.circular(NfRadii.m),
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Flexible(
                      child: Text(
                        info.title,
                        style: NfType.label.copyWith(
                          color: on ? NfColors.accent : null,
                        ),
                      ),
                    ),
                    if (recommended) ...[
                      const SizedBox(width: 8),
                      const NfChip('Recommended', tone: ChipTone.success),
                    ],
                  ],
                ),
                const SizedBox(height: 2),
                Text(info.hint(option.hardware), style: NfType.caption),
                if (info.saves case final saves?) ...[
                  const SizedBox(height: 6),
                  Wrap(
                    spacing: 16,
                    runSpacing: 4,
                    children: [
                      _Rating('Space saved', saves, on: on),
                      _Rating('Speed', info.speed ?? 0, on: on),
                    ],
                  ),
                ],
                ?effort,
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// "Speed ●●○○": a score out of four.
class _Rating extends StatelessWidget {
  const _Rating(this.label, this.score, {required this.on});
  final String label;
  final int score;
  final bool on;

  @override
  Widget build(BuildContext context) => Semantics(
    label: '$label: $score of 4',
    excludeSemantics: true,
    child: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(label, style: NfType.caption),
        const SizedBox(width: 6),
        for (var n = 1; n <= 4; n++)
          Container(
            width: 6,
            height: 6,
            margin: const EdgeInsets.only(right: 3),
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: n > score
                  ? NfColors.surface3
                  : on
                  ? NfColors.accent
                  : NfColors.text2,
            ),
          ),
      ],
    ),
  );
}
