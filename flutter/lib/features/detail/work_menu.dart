// SPDX-License-Identifier: AGPL-3.0-only
//
// A card's menu: what the title's own page offers, without opening it. A long
// press on touch, a right click or the card's ⋮ with a pointer.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/media_files.req.gql.dart';
import '../../graphql/queries/__generated__/server_info.req.gql.dart';
import '../../graphql/queries/__generated__/work_detail.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../services/watch_state.dart';
import '../../utils/format.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/work_card.dart';
import '../downloads/download_models.dart';
import '../downloads/downloads_service.dart';
import '../downloads/series_download_sheet.dart';
import '../player/decoder_probe.dart';
import '../player/decoders.dart';
import '../player/playback_service.dart';
import 'work_actions.dart';
import '../books/book_files.dart';
import '../books/books.dart';
import '../discover/requests.dart';

enum _Act {
  play,
  fromStart,
  version,
  watched,
  unwatched,
  favorite,
  watchlist,
  download,
  seriesDownloads,
  keep,
  playlist,
  collection,
  room,
  smart,
  open,
  season,
  show,
  report,
}

Future<void> openWorkMenu(WorkSummary work) async {
  final watch = getIt<WatchStateService>().of(work);
  final resumeMs = !watch.played ? watch.positionMs ?? 0 : 0;
  final playable = !work.isContainer;
  final book = isBookKind(work.kind);
  final words = markWords(work.kind);
  final downloads = getIt<DownloadsService>();
  final placing = lookUpPlace(work);
  final canDownloadFile = playable && downloads.itemsFor(work.id).isEmpty;
  final allowed =
      (canDownloadFile || isHomeSeries(work)) && await _downloadsAllowed(work);
  final seriesDownloads = seriesDownloadLabel(work, downloadsAllowed: allowed);
  final completed = work.isEpisode && work.server == null
      ? downloads.completedFor(work.id)
      : null;
  final canKeep = completed?.origin == OfflineOrigin.subscription;
  final place = await placing;
  final requests = watchable(work) ? getIt<RequestsService>() : null;
  if (requests != null && !requests.watchlistLoaded.peek()) {
    await requests.loadWatchlist();
  }
  final saved = requests?.workSaved(work) ?? false;
  final reportable = await canReportProblem(work);
  Icon icon(IconData data) => Icon(data, size: 18);
  final line = [
    work.subtitle,
    work.episodeTitle,
  ].where((part) => part.isNotEmpty).join(' · ');
  final choice = await pickOption<_Act>(
    title: work.heading,
    subtitle: line.isEmpty ? null : line,
    options: [
      NfOption(
        _Act.play,
        book
            ? bookActionLabel(work, watch)
            : playable && resumeMs > 30000
            ? 'Resume from ${timecode(resumeMs)}'
            : 'Play',
        detail: playable ? null : 'Picks up where you are',
        leading: icon(
          isEbookKind(work.kind)
              ? PhosphorIconsFill.bookOpen
              : PhosphorIconsFill.play,
        ),
      ),
      if (playable && !book && resumeMs > 30000)
        NfOption(
          _Act.fromStart,
          'Play from the beginning',
          leading: icon(PhosphorIconsRegular.clockCounterClockwise),
        ),
      if (playable && !book)
        NfOption(
          _Act.version,
          'Play version…',
          detail: 'Choose an edition or file',
          leading: icon(PhosphorIconsRegular.filmStrip),
        ),
      if (touched(watch))
        NfOption(
          _Act.unwatched,
          words.undo,
          detail: watch.played ? null : 'Clears your progress',
          leading: icon(PhosphorIconsRegular.arrowCounterClockwise),
        ),
      if (!watch.played)
        NfOption(
          _Act.watched,
          words.done,
          leading: icon(PhosphorIconsRegular.check),
        ),
      NfOption(
        _Act.favorite,
        watch.favorite ? 'Remove from favorites' : 'Add to favorites',
        leading: icon(
          watch.favorite ? PhosphorIconsFill.heart : PhosphorIconsRegular.heart,
        ),
      ),
      if (requests != null)
        NfOption(
          _Act.watchlist,
          saved ? 'Remove from watchlist' : 'Add to watchlist',
          leading: icon(
            saved
                ? PhosphorIconsFill.bookmarkSimple
                : PhosphorIconsRegular.bookmarkSimple,
          ),
        ),
      if (canDownloadFile && allowed)
        NfOption(
          _Act.download,
          'Download',
          leading: icon(PhosphorIconsRegular.downloadSimple),
        ),
      if (seriesDownloads != null)
        NfOption(
          _Act.seriesDownloads,
          seriesDownloads,
          detail: 'On this device',
          leading: icon(PhosphorIconsRegular.downloadSimple),
        ),
      if (canKeep)
        NfOption(
          _Act.keep,
          'Keep on this device',
          leading: icon(PhosphorIconsRegular.pushPin),
        ),
      NfOption(
        _Act.playlist,
        'Add to playlist',
        leading: icon(PhosphorIconsRegular.cardsThree),
      ),
      if (canManage(work))
        NfOption(
          _Act.collection,
          'Add to collection',
          leading: icon(PhosphorIconsRegular.books),
        ),
      if (playable && !book && work.server == null)
        NfOption(
          _Act.room,
          'Start a watch room',
          leading: icon(PhosphorIconsRegular.broadcast),
        ),
      if (canMarkForSmartTranscoding(work))
        NfOption(
          _Act.smart,
          'Smart transcoding…',
          leading: icon(PhosphorIconsRegular.sparkle),
        ),
      NfOption(
        _Act.open,
        'Go to title',
        leading: icon(PhosphorIconsRegular.arrowRight),
      ),
      if (reportable)
        NfOption(
          _Act.report,
          'Report a problem',
          leading: icon(PhosphorIconsRegular.flag),
        ),
      if (place.season != null)
        NfOption(
          _Act.season,
          'Go to season',
          leading: icon(PhosphorIconsRegular.listNumbers),
        ),
      if (place.show != null)
        NfOption(
          _Act.show,
          'Go to show',
          leading: icon(PhosphorIconsRegular.television),
        ),
    ],
  );
  final playback = getIt<PlaybackService>();
  switch (choice) {
    case null:
      return;
    case _Act.play when playable:
      await playback.playWork(work);
    case _Act.play:
      await _playUpNext(work);
    case _Act.fromStart:
      await playback.playWork(work, fromStart: true);
    case _Act.version:
      await _playVersion(work);
    case _Act.watched:
      await setPlayed(work, true);
    case _Act.unwatched:
      await setPlayed(work, false);
    case _Act.favorite:
      await setFavorite(work, !watch.favorite);
    case _Act.watchlist:
      await requests?.toggleWork(work);
    case _Act.download when book:
      await downloadBook(work);
    case _Act.download:
      final best = await _best(work);
      if (best != null) {
        await downloadVersion(work, best.version, editionId: best.editionId);
      }
    case _Act.seriesDownloads:
      await openSeriesDownloadsFor(work);
    case _Act.keep:
      await keepSeriesDownload(completed!);
    case _Act.playlist:
      await addToPlaylist(work);
    case _Act.collection:
      await addToCollection(work);
    case _Act.room:
      final best = await _best(work);
      if (best != null) await createWatchRoom(best.version.id);
    case _Act.smart:
      await _smartTranscoding(work);
    case _Act.open:
      openWork(work);
    case _Act.season:
      openWorkById(place.season!, server: work.server);
    case _Act.show:
      openWorkById(place.show!, server: work.server);
    case _Act.report:
      await reportProblem(work);
  }
}

Future<bool> _downloadsAllowed(WorkSummary work) async {
  try {
    final data = await getIt<GraphqlService>().run(
      GServerInfoReq((b) => b..fetchPolicy = FetchPolicy.CacheFirst),
      server: work.server,
    );
    return data.serverInfo.downloadsAllowed;
  } on Exception {
    return false;
  }
}

Future<void> _playUpNext(WorkSummary container) async {
  final toasts = getIt<ToastService>();
  final groups = await toasts.attempt(() => episodeGroups(container));
  if (groups == null) return;
  final up = upNextIn(groups.expand((group) => group).toList());
  if (up == null) {
    toasts.show('Nothing to play here yet.');
    return;
  }
  await getIt<PlaybackService>().playWork(up.work);
}

/// One edition's files, as versions, best for this device first.
typedef _Edition = ({String id, String name, List<MediaVersion> versions});

Future<List<_Edition>?> _editions(WorkSummary work) async {
  final graphql = getIt<GraphqlService>();
  return getIt<ToastService>().attempt(() async {
    final detail = await graphql.run(
      GWorkDetailReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.CacheFirst
          ..vars.id = work.id,
      ),
      server: work.server,
    );
    final profile = await getIt<DecoderProbeService>().ready();
    return Future.wait(
      detail.editions.map((edition) async {
        final files = await graphql.run(
          GMediaFilesReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.CacheFirst
              ..vars.edition = edition.id,
          ),
          server: work.server,
        );
        // Playing starts at the first part, so its versions are the choice.
        final versions = firstPartOf([
          for (final file in files.mediaFiles) versionFromFile(file),
        ]);
        return (
          id: edition.id,
          name: edition.name,
          versions: versions.isEmpty
              ? versions
              : rankVersions(versions, profile, displayPixels: displayPixels()),
        );
      }),
    );
  });
}

/// What the title's page would start with: the first edition on disk, at its
/// best version here.
Future<({String editionId, MediaVersion version})?> _best(
  WorkSummary work,
) async {
  final editions = await _editions(work);
  for (final edition in editions ?? const <_Edition>[]) {
    if (edition.versions.isNotEmpty) {
      return (editionId: edition.id, version: edition.versions.first);
    }
  }
  if (editions != null) {
    getIt<ToastService>().show('No playable files are attached yet.');
  }
  return null;
}

Future<void> _playVersion(WorkSummary work) async {
  final editions = await _editions(work);
  if (editions == null) return;
  final profile = getIt<DecoderProbeService>().profile.value;
  final named = editions.length > 1;
  final options = [
    for (final edition in editions)
      for (final version in edition.versions)
        NfOption(
          (edition.id, version.id),
          [
            if (named) edition.name,
            version.label ?? version.fileName,
          ].join(' · '),
          detail: bytes(version.sizeBytes),
          leading: Icon(
            profile != null &&
                    version.probe.video != null &&
                    profile.tierOf(version.probe.video!) == DecodeTier.hardware
                ? PhosphorIconsFill.lightning
                : PhosphorIconsRegular.filmStrip,
            size: 18,
          ),
        ),
  ];
  if (options.isEmpty) {
    getIt<ToastService>().show('No playable files are attached yet.');
    return;
  }
  final choice = await pickOption<(String, String)>(
    title: 'Play version',
    subtitle: work.heading,
    options: options,
  );
  if (choice == null) return;
  final (editionId, mediaFileId) = choice;
  await getIt<PlaybackService>().playWork(
    work,
    editionId: editionId,
    mediaFileId: mediaFileId,
  );
}

Future<void> _smartTranscoding(WorkSummary work) async {
  final data = await smartMarksFor(work);
  if (data == null) {
    getIt<ToastService>().show(
      'Couldn’t read smart transcoding marks.',
      kind: ToastKind.error,
    );
    return;
  }
  final marks = SmartMarkOptions(data);
  final here = await pickOption<bool>(
    title: 'Smart transcoding',
    subtitle: work.heading,
    options: [
      NfOption(
        false,
        'Mark for smart transcoding',
        detail: marks.stateFor(here: false),
        leading: Icon(
          marks.markedForDevices
              ? PhosphorIconsBold.check
              : PhosphorIconsRegular.sparkle,
          size: 18,
        ),
      ),
      if (marks.thisDevice != null)
        NfOption(
          true,
          'Smart transcode for this device',
          detail: marks.stateFor(here: true),
          leading: Icon(
            marks.markedForHere
                ? PhosphorIconsBold.check
                : PhosphorIconsRegular.sparkle,
            size: 18,
          ),
        ),
    ],
  );
  if (here == null) return;
  await toggleSmartMark(
    work,
    device: here ? marks.thisDevice : null,
    marked: here ? marks.markedForHere : marks.markedForDevices,
    anyDeviceOn: here || marks.anyDeviceOn,
  );
}
