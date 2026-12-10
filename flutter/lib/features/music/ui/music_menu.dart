// SPDX-License-Identifier: AGPL-3.0-only
//
// The one menu every track, album and artist opens (a long press, a right
// click): play it, line it up, go to where it's from, keep it, and for an
// administrator, edit it.

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/set_track_hidden.req.gql.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../services/toast_service.dart';
import '../../../services/watch_state.dart';
import '../../../widgets/nf_overlays.dart';
import '../../detail/manage_sheet.dart';
import '../../detail/work_actions.dart';
import '../offline/music_offline.dart';
import 'mix_builder.dart';
import 'music_discovery.dart';
import 'music_playlists.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_widgets.dart';

enum _Act {
  play,
  shuffle,
  next,
  queue,
  radio,
  mix,
  adventure,
  album,
  artist,
  download,
  undownload,
  rate,
  favorite,
  playlist,
  hide,
  manage,
}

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
  final offline = getIt<MusicOffline>();
  final kept = offline.sourceFor(work.id) != null;
  final online = offline.online.peek();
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
      NfOption(
        _Act.radio,
        // With the server away, a station is made from the downloads.
        online ? 'Start radio' : 'Radio from downloads',
        leading: icon(PhosphorIconsRegular.radio),
      ),
      if (online)
        NfOption(
          _Act.mix,
          'Add to mix',
          leading: icon(PhosphorIconsRegular.circlesThreePlus),
        ),
      if (online && isTrack)
        NfOption(
          _Act.adventure,
          'Sonic Adventure from here',
          leading: icon(PhosphorIconsRegular.path),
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
      if (kept)
        NfOption(
          _Act.undownload,
          'Remove download',
          leading: icon(PhosphorIconsRegular.trash),
        )
      else if (online)
        NfOption(
          _Act.download,
          isArtist ? 'Download discography' : 'Download',
          leading: icon(PhosphorIconsRegular.downloadSimple),
        ),
      NfOption(
        _Act.rate,
        watch.rating == null ? 'Rate' : 'Rated ${stars(watch.rating!)}',
        leading: icon(PhosphorIconsRegular.star),
      ),
      NfOption(
        _Act.favorite,
        watch.favorite ? 'Remove from favorites' : 'Add to favorites',
        leading: icon(
          watch.favorite ? PhosphorIconsFill.heart : PhosphorIconsRegular.heart,
        ),
      ),
      if (online)
        NfOption(
          _Act.playlist,
          'Add to playlist',
          leading: icon(PhosphorIconsRegular.cardsThree),
        ),
      if (online && isTrack)
        NfOption(
          _Act.hide,
          hideLabel(hidden: watch.hidden),
          leading: icon(
            watch.hidden
                ? PhosphorIconsRegular.eye
                : PhosphorIconsRegular.eyeSlash,
          ),
        ),
      if (online && canManage(work))
        NfOption(
          _Act.manage,
          'Edit details…',
          leading: icon(PhosphorIconsRegular.pencilSimple),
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
    case _Act.radio:
      await music.startRadio(work);
    case _Act.mix:
      addToMix(work);
    case _Act.adventure:
      await openSonicAdventure(from: track ?? MusicTrack(work: work));
    case _Act.download:
      await offline.keepWork(work, track: track);
    case _Act.undownload:
      await offline.removeWork(work.id);
    case _Act.rate:
      await rateWork(work);
    case _Act.album:
      openAlbum(work.parentId!);
    case _Act.artist:
      openArtist(artist!);
    case _Act.favorite:
      await offline.setFavorite(work, !watch.favorite);
    case _Act.playlist:
      await addToMusicPlaylist([work]);
    case _Act.hide:
      await setTrackHidden(work, !watch.hidden);
    case _Act.manage:
      await openManageSheetFor(work.id);
  }
}

/// What the toggle reads for a track that's [hidden] or not.
String hideLabel({required bool hidden}) =>
    hidden ? 'Play this again' : 'Don’t play this';

/// Hides [track] from what's picked for the listener ("Don't play this"),
/// or lets it play again. Every row of it dims at once; a failure puts it
/// back.
Future<void> setTrackHidden(WorkSummary track, bool hidden) async {
  final watch = getIt<WatchStateService>();
  final before = watch.of(track);
  watch.set(track.id, before.copyWith(hidden: hidden));
  final done = await getIt<ToastService>().attempt(
    () => getIt<GraphqlService>().run(
      GSetTrackHiddenReq(
        (b) => b.vars
          ..id = track.id
          ..hidden = hidden,
      ),
      server: track.server,
    ),
  );
  if (done == null) watch.set(track.id, before);
}

/// Five stars out of a rating of ten.
String stars(double rating) {
  final whole = (rating / 2).round().clamp(0, 5);
  return '★' * whole + '☆' * (5 - whole);
}

/// Asks for one to five stars, or none.
Future<void> rateWork(WorkSummary work) async {
  final watch = getIt<WatchStateService>().of(work);
  final current = watch.rating == null ? null : (watch.rating! / 2).round();
  final choice = await pickOption<int>(
    title: 'Rate “${work.title}”',
    selected: current ?? 0,
    options: [
      for (var n = 5; n >= 1; n--) NfOption(n, stars(n * 2.0)),
      const NfOption(0, 'No rating'),
    ],
  );
  if (choice == null) return;
  await setStars(work, choice);
}

/// Rates [work] [count] stars out of five, or clears its rating with 0.
Future<void> setStars(WorkSummary work, int count) async {
  final rating = count == 0 ? null : count * 2.0;
  final service = getIt<WatchStateService>();
  service.set(work.id, service.of(work).copyWith(rating: () => rating));
  await getIt<MusicOffline>().rate(work, rating);
}
