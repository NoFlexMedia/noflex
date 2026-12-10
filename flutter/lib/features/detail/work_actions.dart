// SPDX-License-Identifier: AGPL-3.0-only
//
// What can be done to a title, from its page or from a card's menu: one
// implementation, so the two never drift apart.

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/add_to_playlist.req.gql.dart';
import '../../graphql/queries/__generated__/collection_items.req.gql.dart';
import '../../graphql/queries/__generated__/collection_menu.req.gql.dart';
import '../../graphql/queries/__generated__/create_watch_room.req.gql.dart';
import '../../graphql/queries/__generated__/mark_for_smart_transcoding.req.gql.dart';
import '../../graphql/queries/__generated__/mark_played.req.gql.dart';
import '../../graphql/queries/__generated__/mark_unplayed.req.gql.dart';
import '../../graphql/queries/__generated__/playlist_menu.req.gql.dart';
import '../../graphql/queries/__generated__/set_collection_items.req.gql.dart';
import '../../graphql/queries/__generated__/set_favorite.req.gql.dart';
import '../../graphql/queries/__generated__/smart_marks_for_work.data.gql.dart';
import '../../graphql/queries/__generated__/smart_marks_for_work.req.gql.dart';
import '../../graphql/queries/__generated__/unmark_for_smart_transcoding.req.gql.dart';
import '../../graphql/queries/__generated__/work_crumb.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../services/watch_state.dart';
import '../../services/watch_sync.dart';
import '../../widgets/nf_overlays.dart';
import '../books/books.dart';
import '../downloads/downloads_service.dart';
import '../downloads/series_download_sheet.dart';
import '../player/decoders.dart';
import '../player/playback_service.dart';
import '../reports/reports.dart';
import '../rooms/watch_rooms_screen.dart';

/// Where a show or season picks up: the episode in progress, else the first
/// unwatched, else the very first again.
class UpNext {
  const UpNext(this.work, {this.resume = false, this.rewatch = false});
  final WorkSummary work;
  final bool resume;
  final bool rewatch;
}

UpNext? upNextIn(List<WorkSummary> episodes) {
  final watch = getIt<WatchStateService>();
  final started = episodes.where((item) {
    final data = watch.of(item);
    return !data.played && (data.positionMs ?? 0) > 0;
  }).firstOrNull;
  final unwatched = episodes
      .where((item) => !watch.of(item).played)
      .firstOrNull;
  final next = started ?? unwatched;
  if (next != null) return UpNext(next, resume: started != null);
  return episodes.isEmpty ? null : UpNext(episodes.first, rewatch: true);
}

/// A show's or season's episodes, season by season.
Future<List<List<WorkSummary>>> episodeGroups(WorkSummary container) async {
  final playback = getIt<PlaybackService>();
  final top = await playback.fetchChildren(
    container.libraryId,
    container.id,
    server: container.server,
  );
  final seasons = top.where((item) => item.kind == 'SEASON').toList();
  if (seasons.isEmpty) return [top];
  return Future.wait(
    seasons.map(
      (season) => playback.fetchChildren(
        container.libraryId,
        season.id,
        server: container.server,
      ),
    ),
  );
}

/// The season and show an episode or a season sits in, for Go to season and Go
/// to show. An episode filed straight under its show has no season to go to.
typedef Place = ({String? season, String? show});

Place placeOf(WorkSummary work) {
  final show = work.kind == 'SEASON' || work.isEpisode ? work.seriesId : null;
  final parent = work.parentId;
  return (
    season: work.isEpisode && show != null && parent != show ? parent : null,
    show: show,
  );
}

/// [placeOf], first reading the show when [work] came from a card, which
/// leaves it out. Nowhere when that fails: the menu goes on without it.
Future<Place> lookUpPlace(WorkSummary work) async {
  if (work.seriesId != null || (work.kind != 'SEASON' && !work.isEpisode)) {
    return placeOf(work);
  }
  try {
    final data = await getIt<GraphqlService>().run(
      GWorkCrumbReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.CacheFirst
          ..vars.id = work.id,
      ),
      server: work.server,
    );
    final found = data.work;
    return found == null
        ? placeOf(work)
        : placeOf(
            WorkSummary.fromCard(
              found,
              seriesId: found.seriesId,
              server: work.server,
            ),
          );
  } on Exception {
    return placeOf(work);
  }
}

/// Watched or started: either way, marking it unwatched starts it over.
bool touched(WatchData data) =>
    data.played || (data.positionMs ?? 0) > 0 || (data.bookProgress ?? 0) > 0;

Future<void> setFavorite(WorkSummary work, bool favorite) async {
  final watch = getIt<WatchStateService>();
  final before = watch.of(work);
  watch.set(work.id, before.copyWith(favorite: favorite));
  final result = await getIt<ToastService>().attempt(
    () => getIt<GraphqlService>().run(
      GSetFavoriteReq(
        (b) => b.vars
          ..id = work.id
          ..favorite = favorite,
      ),
      server: work.server,
    ),
  );
  if (result == null) watch.set(work.id, before);
}

/// Marks [target] watched, or unwatched, which also clears its progress. A
/// series or season takes its episodes with it on the server; [shown] are the
/// ones on screen, which follow at once. False when it failed.
Future<bool> setPlayed(
  WorkSummary target,
  bool played, {
  Iterable<WorkSummary> shown = const [],
  String? success,
}) async {
  final watch = getIt<WatchStateService>();
  final items = [target, ...shown];
  final before = {for (final item in items) item.id: watch.of(item)};
  for (final item in items) {
    final was = before[item.id]!;
    watch.set(
      item.id,
      played
          ? was.copyWith(played: true)
          : WatchData(favorite: was.favorite, hidden: was.hidden),
    );
  }
  final graphql = getIt<GraphqlService>();
  final ok = await getIt<ToastService>().attempt(
    () => played
        ? graphql.run(
            GMarkPlayedReq((b) => b.vars.id = target.id),
            server: target.server,
          )
        : graphql.run(
            GMarkUnplayedReq((b) => b.vars.id = target.id),
            server: target.server,
          ),
    success:
        success ??
        (played
            ? markWords(target.kind).doneToast
            : markWords(target.kind).undoToast),
  );
  if (ok == null) {
    before.forEach(watch.set);
    return false;
  }
  if (getIt.isRegistered<WatchSyncService>()) {
    getIt<WatchSyncService>().scheduleSync();
  }
  return true;
}

/// A linked server's title belongs to that server's administrator.
bool canManage(WorkSummary work) =>
    work.server == null &&
    (getIt<SessionService>().viewer.value?.isAdmin ?? false);

/// Marks and the devices they name live on the home server.
bool canMarkForSmartTranscoding(WorkSummary work) =>
    work.server == null &&
    const {'MOVIE', 'SERIES', 'SEASON', 'EPISODE'}.contains(work.kind);

/// Null when they can't be read, which leaves them out.
Future<GSmartMarksForWorkData?> smartMarksFor(WorkSummary work) async {
  try {
    return await getIt<GraphqlService>().run(
      GSmartMarksForWorkReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.work = work.id,
      ),
    );
  } on Exception {
    return null;
  }
}

/// The options for both kinds of mark, as the title's menus show them.
class SmartMarkOptions {
  SmartMarkOptions(this.marks)
    : thisDevice = getIt<SessionService>().device.value?.id;

  final GSmartMarksForWorkData marks;
  final String? thisDevice;

  bool get markedForDevices =>
      marks.mySmartTranscodeMarks.any((mark) => mark.device == null);

  bool get markedForHere =>
      marks.mySmartTranscodeMarks.any((mark) => mark.device?.id == thisDevice);

  bool get anyDeviceOn => marks.myDevices.any((known) => known.smartTranscode);

  String? stateFor({required bool here}) {
    for (final mark in marks.mySmartTranscodeMarks) {
      if (here ? mark.device?.id == thisDevice : mark.device == null) {
        return switch (mark.state) {
          GSmartTranscodeState.WAITING => 'In the queue',
          GSmartTranscodeState.PREPARING =>
            'Preparing ${(mark.progress * 100).round()}%',
          GSmartTranscodeState.READY => 'Ready',
          GSmartTranscodeState.NOT_NEEDED => 'Plays as it is',
          GSmartTranscodeState.TOO_LARGE => 'Too large',
          GSmartTranscodeState.NO_DEVICES => 'No devices',
          GSmartTranscodeState.NO_SPACE => 'Waiting for space',
          GSmartTranscodeState.FAILED => 'Failed',
          GSmartTranscodeState.DISABLED => 'Off on this server',
          _ => null,
        };
      }
    }
    return null;
  }
}

Future<void> toggleSmartMark(
  WorkSummary work, {
  required String? device,
  required bool marked,
  required bool anyDeviceOn,
}) async {
  final graphql = getIt<GraphqlService>();
  final toasts = getIt<ToastService>();
  final done = await toasts.attempt(
    () => marked
        ? graphql.run(
            GUnmarkForSmartTranscodingReq(
              (b) => b.vars
                ..work = work.id
                ..device = device,
            ),
          )
        : graphql.run(
            GMarkForSmartTranscodingReq(
              (b) => b.vars
                ..work = work.id
                ..device = device,
            ),
          ),
  );
  if (done == null) return;
  toasts.show(
    marked
        ? 'Unmarked'
        : device != null
        ? 'It’ll be ready for this device next. Follow it under You → Smart transcoding.'
        : anyDeviceOn
        ? 'Marked. It’ll be ready next on your devices with smart transcoding on.'
        : 'Marked, but none of your devices has smart transcoding on yet. Turn it on under You → Devices.',
  );
}

Future<void> addToCollection(WorkSummary work) async {
  final graphql = getIt<GraphqlService>();
  final toasts = getIt<ToastService>();
  final menu = await toasts.attempt(
    () =>
        graphql.run(GCollectionMenuReq((b) => b.vars.library = work.libraryId)),
  );
  if (menu == null) return;
  final collections = menu.collections.edges;
  if (collections.isEmpty) {
    toasts.show('No collections in this library yet.');
    return;
  }
  final choice = await pickOption<String>(
    title: 'Add to collection',
    options: [
      for (final edge in collections) NfOption(edge.node.id, edge.node.title),
    ],
  );
  if (choice == null) return;
  await toasts.attempt(() async {
    // The mutation replaces the whole list, so it needs all of it first.
    final ids = <String>[];
    String? after;
    do {
      final page = await graphql.run(
        GCollectionItemsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = choice
            ..vars.after = after,
        ),
      );
      final items = page.collection?.items;
      ids.addAll(items?.nodes.map((node) => node.id) ?? const []);
      after = items?.pageInfo.hasNextPage ?? false
          ? items?.pageInfo.endCursor
          : null;
    } while (after != null);
    if (ids.contains(work.id)) return;
    await graphql.run(
      GSetCollectionItemsReq(
        (b) => b.vars
          ..id = choice
          ..items = ListBuilder([...ids, work.id]),
      ),
    );
  }, success: 'Added to collection');
}

Future<void> addToPlaylist(WorkSummary work) async {
  final graphql = getIt<GraphqlService>();
  final toasts = getIt<ToastService>();
  final data = await toasts.attempt(
    () => graphql.run(GPlaylistMenuReq(), server: work.server),
  );
  if (data == null) return;
  if (data.playlists.nodes.isEmpty) {
    toasts.show('No playlists yet. Create one under Collections.');
    return;
  }
  final choice = await pickOption<String>(
    title: 'Add to playlist',
    options: [
      for (final list in data.playlists.nodes) NfOption(list.id, list.title),
    ],
  );
  if (choice == null) return;
  await toasts.attempt(
    () => graphql.run(
      GAddToPlaylistReq(
        (b) => b.vars
          ..id = choice
          ..items = ListBuilder([playTarget(work.id)]),
      ),
      server: work.server,
    ),
    success: 'Added to playlist',
  );
}

bool isHomeSeries(WorkSummary work) =>
    work.kind == 'SERIES' && work.server == null;

String? seriesDownloadLabel(
  WorkSummary work, {
  required bool downloadsAllowed,
}) {
  if (!isHomeSeries(work)) return null;
  final following = getIt<DownloadsService>().seriesSubscriptions.value.any(
    (series) => series.seriesId == work.id,
  );
  if (!following &&
      (!downloadsAllowed || getIt<SessionService>().device.value == null)) {
    return null;
  }
  return following ? 'Manage series downloads' : 'Auto-download episodes';
}

Future<void> openSeriesDownloadsFor(WorkSummary work) async {
  if (!isHomeSeries(work)) return;
  final series = getIt<DownloadsService>().seriesSubscriptions.value
      .where((series) => series.seriesId == work.id)
      .firstOrNull;
  await openSeriesDownloadSheet(
    seriesId: work.id,
    title: work.title,
    episodeCount: series?.episodeCount,
    paused: series?.paused ?? false,
  );
}

/// Saves [version] here; when nothing the server holds suits this device,
/// offers to package the original as one file instead.
Future<void> downloadVersion(
  WorkSummary work,
  MediaVersion version, {
  required String editionId,
}) async {
  final downloads = getIt<DownloadsService>();
  final started = await getIt<ToastService>().attempt(
    () => downloads.download(version, seed: work, server: work.server),
  );
  if (started != false) return;
  final confirmed = await confirmAction(
    title: 'Nothing’s ready for this device yet',
    message: 'The server can package this version as one file to save here. It keeps the original’s format, so this device may not play it well. It’ll be under You → Offline copies when it’s ready.',
    confirmLabel: 'Export',
  );
  if (confirmed) await downloads.createExport(editionId, server: work.server);
}

Future<void> createWatchRoom(String editionId, {String? mediaFileId}) async {
  final data = await getIt<ToastService>().attempt(
    () => getIt<GraphqlService>().run(
      GCreateWatchRoomReq(
        (b) => b.vars
          ..edition = editionId
          ..media = mediaFileId,
      ),
    ),
  );
  if (data == null) return;
  await getIt<NavService>().push(
    WatchRoomsScreen(roomId: data.createWatchRoom.id),
  );
}

/// Whether the viewer may report a problem with [work] here.
Future<bool> canReportProblem(WorkSummary work) =>
    getIt<ReportsService>().canReport(work);

/// Report a problem with [work], naming the edition and file the viewer has
/// chosen when there is one. [editionName] is shown only for one of several
/// cuts.
Future<void> reportProblem(
  WorkSummary work, {
  String? editionId,
  String? editionName,
  MediaVersion? version,
}) => getIt<ReportsService>().openReport(
  ReportTarget(
    work: work,
    editionId: editionId,
    editionName: editionName,
    versionName: version == null ? null : version.label ?? version.fileName,
    mediaFileId: version?.id,
  ),
);

GPlayTargetInput playTarget(String workId) => GPlayTargetInput(
  (b) => b
    ..kind = GPlayTargetKind.WORK
    ..id = workId,
);
