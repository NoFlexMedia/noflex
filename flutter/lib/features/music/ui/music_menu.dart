// SPDX-License-Identifier: AGPL-3.0-only
//
// The one menu every track, album and artist opens (a long press, a right
// click): play it, line it up, go to where it's from, keep it.

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../models/work.dart';
import '../../../services/watch_state.dart';
import '../../../widgets/nf_overlays.dart';
import '../../detail/work_actions.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_widgets.dart';

enum _Act { play, shuffle, next, queue, album, artist, favorite, playlist }

GPlayQueueSourceInput sourceOf(WorkSummary work) => switch (work.kind) {
  'ALBUM' => albumSource(work.id),
  'ARTIST' => artistSource(work.id),
  _ => worksSource([work.id]),
};

/// [work]'s menu. A track's [track] names its artists, for Go to artist.
Future<void> openMusicMenu(WorkSummary work, {MusicTrack? track}) async {
  final watch = getIt<WatchStateService>().of(work);
  final isTrack = work.kind == GWorkKind.TRACK.name;
  final isArtist = work.kind == GWorkKind.ARTIST.name;
  final artist = isTrack
      ? track?.leadArtist?.id
      : isArtist
      ? null
      : work.parentId;
  Icon icon(IconData data) => Icon(data, size: 18);
  final choice = await pickOption<_Act>(
    title: work.title,
    subtitle: track?.artistCredit,
    options: [
      NfOption(_Act.play, 'Play', leading: icon(PhosphorIconsFill.play)),
      if (!isTrack)
        NfOption(
          _Act.shuffle,
          'Shuffle',
          leading: icon(PhosphorIconsRegular.shuffle),
        ),
      NfOption(
        _Act.next,
        'Play next',
        leading: icon(PhosphorIconsRegular.queue),
      ),
      NfOption(
        _Act.queue,
        'Add to queue',
        leading: icon(PhosphorIconsRegular.listPlus),
      ),
      if (isTrack && work.parentId != null)
        NfOption(
          _Act.album,
          'Go to album',
          leading: icon(PhosphorIconsRegular.vinylRecord),
        ),
      if (artist != null)
        NfOption(
          _Act.artist,
          'Go to artist',
          leading: icon(PhosphorIconsRegular.userSound),
        ),
      NfOption(
        _Act.favorite,
        watch.favorite ? 'Remove from favorites' : 'Add to favorites',
        leading: icon(
          watch.favorite ? PhosphorIconsFill.heart : PhosphorIconsRegular.heart,
        ),
      ),
      NfOption(
        _Act.playlist,
        'Add to playlist',
        leading: icon(PhosphorIconsRegular.cardsThree),
      ),
    ],
  );
  final music = getIt<MusicService>();
  switch (choice) {
    case null:
      return;
    case _Act.play:
      await music.playWork(work);
    case _Act.shuffle:
      await music.playWork(work, shuffle: true);
    case _Act.next:
      await music.add(sourceOf(work), next: true);
    case _Act.queue:
      await music.add(sourceOf(work), next: false);
    case _Act.album:
      openAlbum(work.parentId!);
    case _Act.artist:
      openArtist(artist!);
    case _Act.favorite:
      await setFavorite(work, !watch.favorite);
    case _Act.playlist:
      await addToPlaylist(work);
  }
}
