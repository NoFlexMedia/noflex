// SPDX-License-Identifier: AGPL-3.0-only
//
// The tracks the listener hid ("Don't play this"), latest first, each with
// Play this again. Opened from Settings → Playback → Music.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/hidden_tracks.data.gql.dart';
import '../../../graphql/queries/__generated__/hidden_tracks.req.gql.dart';
import '../../../graphql/queries/__generated__/hidden_tracks.var.gql.dart';
import '../../../graphql/query.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_state.dart';
import '../music_models.dart';
import 'music_menu.dart';
import 'music_motion.dart';
import 'music_widgets.dart';

Future<void> openHiddenTracks() =>
    getIt<NavService>().openSheet<void>((context) => const _HiddenTracks());

class _HiddenTracks extends StatefulWidget {
  const _HiddenTracks();

  @override
  State<_HiddenTracks> createState() => _HiddenTracksState();
}

class _HiddenTracksState extends State<_HiddenTracks> {
  late final _query = Query<GHiddenTracksData, GHiddenTracksVars>(
    getIt<GraphqlService>().client,
    GHiddenTracksReq(),
  );

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  Future<void> _playAgain(MusicTrack track) async {
    await setTrackHidden(track.work, false);
    _query.refetch();
  }

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Padding(
        padding: const EdgeInsets.fromLTRB(22, 20, 22, 4),
        child: Text('Hidden tracks', style: nfText(17, weight: 700)),
      ),
      Padding(
        padding: const EdgeInsets.fromLTRB(22, 0, 22, 8),
        child: Text(
          'Radios, mixes, shuffles and autoplay never pick these, and a '
          'play-through passes over them. They still play when you pick one.',
          style: NfType.small,
        ),
      ),
      Flexible(
        child: SignalBuilder(
          builder: (context) {
            final data = _query.data.value;
            if (data == null) {
              return _query.waiting.value
                  ? const SingleChildScrollView(
                      child: TrackRowsSkeleton(art: true),
                    )
                  : NfState.error(
                      title: 'Couldn’t load hidden tracks',
                      message: _query.error.value?.toString(),
                      retry: _query.refetch,
                    );
            }
            final tracks = [
              for (final node in data.hiddenTracks) MusicTrack.of(node),
            ];
            if (tracks.isEmpty) {
              return Padding(
                padding: const EdgeInsets.fromLTRB(22, 16, 22, 32),
                child: Text(
                  'Nothing’s hidden. Choose Don’t play this in a track’s menu '
                  'to keep it out of what’s picked for you.',
                  style: NfType.small,
                ),
              );
            }
            return ListView.builder(
              shrinkWrap: true,
              padding: const EdgeInsets.fromLTRB(14, 4, 14, 24),
              itemCount: tracks.length,
              itemBuilder: (context, index) =>
                  _Row(track: tracks[index], onPlayAgain: _playAgain),
            );
          },
        ),
      ),
    ],
  );
}

class _Row extends StatelessWidget {
  const _Row({required this.track, required this.onPlayAgain});
  final MusicTrack track;
  final Future<void> Function(MusicTrack track) onPlayAgain;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 6, horizontal: 8),
    child: Row(
      children: [
        MusicArt(work: track.work, size: 44, radius: NfRadii.xs),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                track.title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: nfText(14.5, weight: 550),
              ),
              if (track.artistCredit.isNotEmpty)
                Text(
                  track.artistCredit,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: NfType.caption,
                ),
            ],
          ),
        ),
        const SizedBox(width: 8),
        NfButton(
          label: hideLabel(hidden: true),
          size: NfButtonSize.small,
          style: NfButtonStyle.ghost,
          icon: const Icon(PhosphorIconsRegular.eye, size: 15),
          semanticLabel: 'Play “${track.title}” again',
          onPressed: () => unawaited(onPlayAgain(track)),
        ),
      ],
    ),
  );
}
