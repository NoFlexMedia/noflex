// SPDX-License-Identifier: AGPL-3.0-only
//
// "Upload to NoFlex" from another app's share sheet (Android). MainActivity
// copies what's shared into the cache and says so; it waits here until
// someone with a library is in, then goes up from the app like files picked
// here.

import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import 'photos_service.dart';

const _channel = MethodChannel('dev.noflex.app/share');

final _shared = signal<List<String>>(const []);

Future<void> _take() async {
  final List<String> paths;
  try {
    paths = await _channel.invokeListMethod<String>('take') ?? const [];
  } on MissingPluginException {
    // Started without the activity (Android Auto, the media notification):
    // nothing was shared, and the activity says so when something is.
    return;
  }
  if (paths.isNotEmpty) _shared.value = [..._shared.value, ...paths];
}

void startShareIntake() {
  if (!Platform.isAndroid) return;
  _channel.setMethodCallHandler((call) async {
    if (call.method == 'shared') await _take();
  });
  // What launched the app, shared before Dart was listening.
  unawaited(_take());
  final session = getIt<SessionService>();
  effect(() {
    final paths = _shared.value;
    if (paths.isEmpty || session.phase.value != AppPhase.app) return;
    final library = session.photoLibraryId.value;
    untracked(() {
      _shared.value = const [];
      getIt<NavService>().selectTab(ShellTab.photos);
      if (library == null) {
        getIt<ToastService>().show(
          'Start your Photos library first, then share them again.',
          kind: ToastKind.error,
        );
        return;
      }
      final ignored = getIt<PhotosService>().uploadFiles(paths);
      if (ignored > 0) {
        getIt<ToastService>().show(
          ignored == paths.length
              ? 'None of those are photos or videos NoFlex reads.'
              : 'Left out $ignored that aren’t photos or videos.',
        );
      }
    });
  });
}
