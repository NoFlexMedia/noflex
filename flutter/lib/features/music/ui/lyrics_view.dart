// SPDX-License-Identifier: AGPL-3.0-only
//
// The playing track's lyrics, its files' own or found online. Timed ones
// follow along: the current line in full white, the rest dimmed, the page
// easing to keep it a third of the way down; a tap on a line seeks there.
// Untimed lyrics are a plain page. Lyrics found online end crediting where
// they're from.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/track_lyrics.data.gql.dart';
import '../../../graphql/queries/__generated__/track_lyrics.req.gql.dart';
import '../../../graphql/queries/__generated__/track_lyrics.var.gql.dart';
import '../../../graphql/query.dart';
import '../../../services/graphql.dart';
import '../../../theme.dart';
import '../../../widgets/source_credit.dart';
import '../music_service.dart';
import 'music_motion.dart';

/// The line sung at [positionMs]: the last one started, or -1 before the
/// first.
int lyricLineAt(List<int?> starts, int positionMs) {
  var at = -1;
  for (var i = 0; i < starts.length; i++) {
    final start = starts[i];
    if (start == null) continue;
    if (start > positionMs) break;
    at = i;
  }
  return at;
}

/// Asks for [trackId]'s lyrics before they're opened. The first ask of a
/// track without lyrics of its own looks online, which takes seconds; the
/// answer then waits in the cache for [LyricsView].
Future<void> askLyrics(String trackId) async {
  try {
    await getIt<GraphqlService>().run(
      GTrackLyricsReq(
        (b) => b
          ..vars.id = trackId
          ..fetchPolicy = FetchPolicy.NetworkOnly,
      ),
    );
  } on Exception {
    // The pane asks again when it's opened.
  }
}

class LyricsView extends StatelessWidget {
  const LyricsView({super.key});

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final track = getIt<MusicService>().currentTrack.value;
      if (track == null) return const SizedBox.shrink();
      return _Lyrics(key: ValueKey(track.id), trackId: track.id);
    },
  );
}

class _Lyrics extends StatefulWidget {
  const _Lyrics({super.key, required this.trackId});
  final String trackId;

  @override
  State<_Lyrics> createState() => _LyricsState();
}

class _LyricsState extends State<_Lyrics> {
  late final Query<GTrackLyricsData, GTrackLyricsVars> _query = Query(
    getIt<GraphqlService>().client,
    GTrackLyricsReq((b) => b..vars.id = widget.trackId),
  );
  final _keys = <GlobalKey>[];
  var _shown = -2;

  /// A listener's own scroll holds the page still for a moment.
  DateTime _heldUntil = DateTime.fromMillisecondsSinceEpoch(0);

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  void _follow(int line) {
    if (line == _shown || line < 0 || line >= _keys.length) return;
    _shown = line;
    if (DateTime.now().isBefore(_heldUntil)) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final target = _keys[line].currentContext;
      if (target == null || !mounted) return;
      final still = MediaQuery.disableAnimationsOf(context);
      unawaited(
        Scrollable.ensureVisible(
          target,
          alignment: 0.33,
          duration: still ? Duration.zero : NfMotion.slow,
          curve: NfMotion.easeOut,
        ),
      );
    });
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final lyrics = _query.data.value?.trackLyrics;
      if (lyrics == null || lyrics.lines.isEmpty) {
        if (_query.waiting.value) {
          return const LyricsSkeleton();
        }
        return const _NoLyrics();
      }
      final lines = lyrics.lines.toList();
      final credit = switch (lyrics.credit) {
        final credit? => Padding(
          padding: const EdgeInsets.only(top: 20),
          child: SourceCredit(
            lead: 'Lyrics from',
            source: QuotedSource(
              name: credit.name,
              url: credit.url,
              license: credit.license,
              licenseUrl: credit.licenseUrl,
            ),
          ),
        ),
        null => null,
      };
      if (!lyrics.synced) {
        return SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(24, 16, 24, 48),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                [for (final line in lines) line.text].join('\n'),
                style: nfText(
                  18,
                  weight: 550,
                  height: 1.6,
                  color: NfColors.text2,
                ),
              ),
              ?credit,
            ],
          ),
        );
      }
      while (_keys.length < lines.length) {
        _keys.add(GlobalKey());
      }
      final music = getIt<MusicService>();
      final current = lyricLineAt([
        for (final line in lines) line.startMs,
      ], music.position.value);
      _follow(current);
      return NotificationListener<UserScrollNotification>(
        onNotification: (_) {
          _heldUntil = DateTime.now().add(const Duration(seconds: 4));
          return false;
        },
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(24, 120, 24, 240),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (final (index, line) in lines.indexed)
                KeyedSubtree(
                  key: _keys[index],
                  child: InkWell(
                    borderRadius: BorderRadius.circular(NfRadii.s),
                    onTap: line.startMs == null
                        ? null
                        : () {
                            _heldUntil = DateTime.fromMillisecondsSinceEpoch(0);
                            unawaited(music.seek(line.startMs!));
                          },
                    child: Padding(
                      padding: const EdgeInsets.symmetric(vertical: 8),
                      child: AnimatedDefaultTextStyle(
                        duration: NfMotion.base,
                        curve: NfMotion.easeOut,
                        style: nfText(
                          22,
                          weight: 700,
                          height: 1.3,
                          color: index == current
                              ? NfColors.text
                              : NfColors.text3,
                        ),
                        child: Text(line.text.isEmpty ? '♪' : line.text),
                      ),
                    ),
                  ),
                ),
              ?credit,
            ],
          ),
        ),
      );
    },
  );
}

class _NoLyrics extends StatelessWidget {
  const _NoLyrics();

  @override
  Widget build(BuildContext context) => Center(
    child: Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        const Icon(
          PhosphorIconsRegular.quotes,
          size: 30,
          color: NfColors.text3,
        ),
        const SizedBox(height: 8),
        Text('No lyrics for this track', style: NfType.small),
      ],
    ),
  );
}
