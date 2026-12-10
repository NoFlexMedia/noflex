// SPDX-License-Identifier: AGPL-3.0-only
//
// Similar on Now playing: tracks that sound like the one playing, as the
// sonic analysis hears it. One picked plays them all from there.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/music_similar_tracks.data.gql.dart';
import '../../../graphql/queries/__generated__/music_similar_tracks.req.gql.dart';
import '../../../graphql/queries/__generated__/music_similar_tracks.var.gql.dart';
import '../../../graphql/query.dart';
import '../../../services/graphql.dart';
import '../../../theme.dart';
import '../../../widgets/nf_state.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_motion.dart';
import 'track_row.dart';

/// What sounds like the track playing; follows it as it changes.
class SimilarTracksView extends StatelessWidget {
  const SimilarTracksView({super.key});

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final track = getIt<MusicService>().currentTrack.value;
      if (track == null) return const SizedBox.shrink();
      return _SimilarTo(key: ValueKey(track.id), track: track);
    },
  );
}

class _SimilarTo extends StatefulWidget {
  const _SimilarTo({super.key, required this.track});
  final MusicTrack track;

  @override
  State<_SimilarTo> createState() => _SimilarToState();
}

class _SimilarToState extends State<_SimilarTo> {
  late final _query = Query<GMusicSimilarTracksData, GMusicSimilarTracksVars>(
    getIt<GraphqlService>().client,
    GMusicSimilarTracksReq((b) => b..vars.id = widget.track.id),
  );

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final data = _query.data.value;
      if (data == null) {
        return _query.waiting.value
            ? const SingleChildScrollView(child: TrackRowsSkeleton(art: true))
            : NfState.error(
                title: 'Couldn’t find similar tracks',
                message: _query.error.value?.toString(),
                retry: _query.refetch,
              );
      }
      final tracks = [
        for (final node in [...?data.work?.similar])
          if (node.id != widget.track.id) MusicTrack.of(node),
      ];
      if (tracks.isEmpty) {
        return Padding(
          padding: const EdgeInsets.all(28),
          child: Text(
            'Nothing sounds like this yet. Similar tracks show once the '
            'server has listened to your music.',
            textAlign: TextAlign.center,
            style: NfType.small,
          ),
        );
      }
      final music = getIt<MusicService>();
      return ListView.builder(
        padding: const EdgeInsets.only(bottom: 48),
        itemCount: tracks.length,
        itemBuilder: (context, index) {
          final track = tracks[index];
          return TrackRow(
            track: track,
            showArt: true,
            onTap: () => unawaited(
              music.playSource(
                worksSource([for (final each in tracks) each.id]),
                startWorkId: track.id,
                label: 'similar:${widget.track.id}',
              ),
            ),
          );
        },
      );
    },
  );
}
