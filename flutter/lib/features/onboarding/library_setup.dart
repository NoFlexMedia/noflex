// SPDX-License-Identifier: AGPL-3.0-only
//
// Libraries added through onboarding, and their first scans. The onboarding
// screen lists them and home says what's still scanning, so both read this
// rather than polling for themselves. Reset with the session, which stops it.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/create_library.req.gql.dart';
import '../../graphql/queries/__generated__/library_scan_status.req.gql.dart';
import '../../graphql/queries/__generated__/trigger_library_scan.req.gql.dart';
import '../../graphql/queries/__generated__/update_library_config.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/scan_status_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../admin/admin_format.dart';
import '../admin/admin_libraries.dart';
import '../home/home_service.dart';

/// A library added here, and its first scan as last heard.
class AddedLibrary {
  const AddedLibrary(this.library, [this.scan]);
  final AdminLibrary library;
  final GScanStatusFields? scan;

  bool get running => scan?.state == GScanState.RUNNING;
}

class LibrarySetup {
  /// Added this session, oldest first.
  final added = signal<List<AddedLibrary>>(const []);

  /// Names of the libraries still on their first scan.
  late final scanning = computed(
    () => [
      for (final entry in added.value)
        if (entry.running) entry.library.name,
    ],
  );

  /// Whether the onboarding screen is up, where the list says what a toast
  /// would.
  final onScreen = signal(false);

  static const _pollEvery = Duration(milliseconds: 2500);

  /// Polls between home refreshes, so a long scan shows what it's found.
  static const _refreshEvery = 6;

  Timer? _poll;
  var _ticks = 0;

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
    added.value = [...added.value, AddedLibrary(library)];
    _changed();
    final scan = await toasts.attempt(
      () => graphql.run(GTriggerLibraryScanReq((b) => b.vars.id = library.id)),
    );
    if (scan != null) _record(library.id, scan.triggerLibraryScan);
    return library;
  }

  void _changed() {
    unawaited(getIt<SessionService>().refreshLibraries());
    getIt<HomeService>().refresh();
  }

  void _record(String id, GScanStatusFields scan) {
    final entries = added.value;
    final index = entries.indexWhere((entry) => entry.library.id == id);
    if (index < 0) return;
    final previous = entries[index];
    added.value = [...entries]..[index] = AddedLibrary(previous.library, scan);
    final wasRunning = previous.scan == null || previous.running;
    if (wasRunning && scan.state != GScanState.RUNNING) {
      _finished(previous.library.name, scan);
    }
    _schedule();
  }

  void _schedule() {
    if (scanning.value.isEmpty) {
      _poll?.cancel();
      _poll = null;
      return;
    }
    _poll ??= Timer.periodic(_pollEvery, (_) => unawaited(_tick()));
  }

  Future<void> _tick() async {
    if (++_ticks % _refreshEvery == 0) getIt<HomeService>().refresh();
    for (final entry in added.value.where((entry) => entry.running)) {
      try {
        final data = await getIt<GraphqlService>().run(
          GLibraryScanStatusReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NoCache
              ..vars.id = entry.library.id,
          ),
        );
        if (_poll == null) return;
        _record(entry.library.id, data.libraryScanStatus);
      } on Exception {
        // The next tick asks again.
      }
    }
  }

  void _finished(String name, GScanStatusFields scan) {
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
    _poll?.cancel();
    _poll = null;
  }
}
