// SPDX-License-Identifier: AGPL-3.0-only
//
// Libraries' scans as a screen follows them, as the web's ScanWatch does.
// While one runs, the server pushes every library's scan as it changes
// (`scannerStatus`), so a scan's end shows at once and following many
// libraries costs one subscription, not a poll each.

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/library_scan_status.req.gql.dart';
import '../../graphql/queries/__generated__/library_scans.req.gql.dart';
import '../../graphql/queries/__generated__/library_scans_updates.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/library_scan_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/scan_status_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';

/// The scans of the libraries recorded here, followed while any of them runs.
/// [onFinish] hears each that ends meanwhile.
class ScanFollower {
  ScanFollower(this._onFinish) {
    _stopFollowing = effect(() {
      final follow = running.value;
      untracked(follow ? _follow : _unfollow);
    });
  }

  final void Function(String libraryId, GScanStatusFields scan) _onFinish;
  late final void Function() _stopFollowing;
  LiveQuery<List<GLibraryScanFields>>? _live;
  void Function()? _stopApplying;
  var _closed = false;

  static const _pollEvery = Duration(milliseconds: 2500);

  final byLibrary = signal<Map<String, GScanStatusFields>>(const {});

  /// Works the running scans of the libraries recorded here have added so
  /// far, while followed.
  final found = signal(0);

  late final running = computed(
    () =>
        byLibrary.value.values.any((scan) => scan.state == GScanState.RUNNING),
  );

  /// Asks after one library, which records it so pushes about it are heard.
  Future<void> read(String libraryId) async {
    try {
      final data = await getIt<GraphqlService>().run(
        GLibraryScanStatusReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.id = libraryId,
        ),
      );
      if (!_closed) record(libraryId, data.libraryScanStatus);
    } on Exception {
      // Status is decorative; the next read catches up.
    }
  }

  /// [started] marks the answer to starting a scan, which a small library can
  /// have finished by then.
  void record(
    String libraryId,
    GScanStatusFields next, {
    bool started = false,
  }) {
    final previous = byLibrary.peek()[libraryId];
    if (previous != null && (_same(previous, next) || _older(next, previous))) {
      return;
    }
    final wasRunning = started || previous?.state == GScanState.RUNNING;
    byLibrary.value = {...byLibrary.peek(), libraryId: next};
    if (wasRunning && next.state != GScanState.RUNNING) {
      _onFinish(libraryId, next);
    }
  }

  void _follow() {
    if (_live != null) return;
    final graphql = getIt<GraphqlService>();
    final live = _live = LiveQuery(
      graphql,
      feeds: [
        LiveFeed.of(
          GLibraryScansUpdatesReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
          (_, data) => data.scannerStatus.toList(),
        ),
      ],
      fetch: () async => (await graphql.run(
        GLibraryScansReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      )).scannerStatus.toList(),
      every: (_) => _pollEvery,
    );
    _stopApplying = effect(() {
      final rows = live.data.value;
      if (rows == null) return;
      untracked(() {
        var added = 0;
        for (final row in rows) {
          // Pushes carry every library; only those recorded here are followed.
          if (byLibrary.peek().containsKey(row.library.id)) {
            record(row.library.id, row.scan);
            added += row.activeScan?.added ?? 0;
          }
        }
        found.value = added;
      });
    });
  }

  void _unfollow() {
    _stopApplying?.call();
    _stopApplying = null;
    _live?.dispose();
    _live = null;
  }

  void dispose() {
    _closed = true;
    _stopFollowing();
    _unfollow();
  }
}

// Pushes carry every library, most of them unchanged.
bool _same(GScanStatusFields a, GScanStatusFields b) =>
    a.state == b.state &&
    a.startedAt == b.startedAt &&
    a.finishedAt == b.finishedAt;

/// Read before the scan [than] started, so it would end that scan with the
/// last one's result.
bool _older(GScanStatusFields next, GScanStatusFields than) {
  final at = DateTime.tryParse(next.startedAt ?? '');
  final since = DateTime.tryParse(than.startedAt ?? '');
  return at != null && since != null && at.isBefore(since);
}
