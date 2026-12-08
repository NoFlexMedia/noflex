// SPDX-License-Identifier: AGPL-3.0-only
//
// Libraries added through the setup guide, and their first scans, as the web's
// guide follows them with its ScanWatch. The guide lists every library's scan
// and home says what's still scanning, so both read this rather than polling
// for themselves. Reset with the session, which stops it.

import 'dart:async';

import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/create_library.req.gql.dart';
import '../../graphql/queries/__generated__/trigger_library_scan.req.gql.dart';
import '../../graphql/queries/__generated__/update_library_config.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/scan_status_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../admin/admin_format.dart';
import '../admin/admin_libraries.dart';
import '../admin/scan_follower.dart';
import '../home/home_service.dart';

/// A library added here, and its first scan as last heard.
class AddedLibrary {
  const AddedLibrary(this.library, [this.scan]);
  final AdminLibrary library;
  final GScanStatusFields? scan;

  bool get running => scan?.state == GScanState.RUNNING;
}

class LibrarySetup {
  LibrarySetup() {
    // Home refills as the scan says it's added works.
    _stopRefreshing = effect(() {
      final found = _scans.found.value;
      untracked(() {
        if (found > 0) _fill();
      });
    });
  }

  final _libraries = signal<List<AdminLibrary>>(const []);
  late final _scans = ScanFollower(_finished);

  /// Added this session, oldest first.
  late final added = computed(
    () => [
      for (final library in _libraries.value)
        AddedLibrary(library, _scans.byLibrary.value[library.id]),
    ],
  );

  /// Names of the libraries still on their first scan.
  late final scanning = computed(
    () => [
      for (final entry in added.value)
        if (entry.running) entry.library.name,
    ],
  );

  /// Whether the setup guide is up, where its list says what a toast would.
  final onScreen = signal(false);

  /// Each followed library's scan as last heard.
  ReadonlySignal<Map<String, GScanStatusFields>> get scans => _scans.byLibrary;

  /// Whether any followed library is scanning.
  ReadonlySignal<bool> get running => _scans.running;

  /// Follows libraries made elsewhere too, so the guide shows their scans.
  void follow(Iterable<String> libraryIds) {
    final known = _scans.byLibrary.peek();
    for (final id in libraryIds) {
      if (!known.containsKey(id)) unawaited(_scans.read(id));
    }
  }

  /// So a long scan shows what it's found, without reading home on every push.
  static const _fillGap = Duration(seconds: 4);

  late final void Function() _stopRefreshing;
  Timer? _refresh;
  var _filled = DateTime.fromMillisecondsSinceEpoch(0);

  void _fill() {
    _refresh?.cancel();
    final wait = _filled.add(_fillGap).difference(DateTime.now());
    _refresh = Timer(wait.isNegative ? Duration.zero : wait, () {
      _filled = DateTime.now();
      getIt<HomeService>().refresh();
    });
  }

  /// Creates a library, configures it and starts its first scan. Null when
  /// creating it failed, which has been toasted.
  Future<AdminLibrary?> create({
    required String name,
    required GLibraryKind kind,
    required List<String> paths,
    required List<String> languages,
    required bool watching,
    required GScanSchedule schedule,
  }) async {
    final graphql = getIt<GraphqlService>();
    final toasts = getIt<ToastService>();
    final created = await toasts.attempt(
      () => graphql.run(
        GCreateLibraryReq(
          (b) => b.vars
            ..name = name
            ..kind = kind
            ..paths.replace(paths),
        ),
      ),
    );
    if (created == null) return null;
    AdminLibrary library = created.createLibrary;
    // Once the library exists, a config failure mustn't invite a duplicate.
    library =
        await toasts.attempt(
          () async => (await graphql.run(
            GUpdateLibraryConfigReq(
              (b) => b.vars
                ..id = library.id
                ..languages.replace(languages)
                ..watching = watching
                ..schedule = schedule,
            ),
          )).updateLibraryConfig,
        ) ??
        library;
    _libraries.value = [..._libraries.value, library];
    _changed();
    final scan = await toasts.attempt(
      () => graphql.run(GTriggerLibraryScanReq((b) => b.vars.id = library.id)),
    );
    if (scan != null) {
      _scans.record(library.id, scan.triggerLibraryScan, started: true);
    }
    return library;
  }

  void _changed() {
    unawaited(getIt<SessionService>().refreshLibraries());
    getIt<HomeService>().refresh();
  }

  void _finished(String libraryId, GScanStatusFields scan) {
    final name =
        _libraries.value
            .where((library) => library.id == libraryId)
            .firstOrNull
            ?.name ??
        getIt<SessionService>().libraries.value
            .where((library) => library.id == libraryId)
            .firstOrNull
            ?.name ??
        'A library';
    _changed();
    final toasts = getIt<ToastService>();
    if (scan.state == GScanState.FAILED) {
      toasts.show(
        'Scan of $name failed: ${scan.error ?? 'unknown error'}',
        kind: ToastKind.error,
      );
      return;
    }
    if (onScreen.value) return;
    final found = scan.summary?.added ?? 0;
    toasts.show(
      found > 0
          ? '$name is ready — ${plural(found, 'new title')}'
          : 'Scanned $name, but found nothing to add',
      kind: found > 0 ? ToastKind.success : ToastKind.info,
    );
  }

  void dispose() {
    _stopRefreshing();
    _refresh?.cancel();
    _refresh = null;
    _scans.dispose();
  }
}
