// SPDX-License-Identifier: AGPL-3.0-only
//
// The one entry point WorkManager and BGTaskScheduler start in the
// background: a process has a single dispatcher, so each task is told apart
// here by its identifier.

import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:workmanager/workmanager.dart';

import '../features/downloads/background_sync.dart';
import '../features/photos/backup/backup_background.dart';
import '../features/photos/backup/backup_settings.dart';
import 'tokens.dart';

var _initialized = false;

Future<void> initializeBackgroundWork() async {
  if (_initialized) return;
  _initialized = true;
  await Workmanager().initialize(backgroundDispatcher);
}

@pragma('vm:entry-point')
void backgroundDispatcher() {
  Workmanager().executeTask((task, input) async {
    WidgetsFlutterBinding.ensureInitialized();
    try {
      // The OS only allows so long, and a stuck plugin call must not use it up.
      switch (task) {
        case photoBackupTask:
          await runPhotoBackupOnce().timeout(const Duration(minutes: 5));
          // iOS runs a processing task once; ask for the next.
          if (Platform.isIOS) await _rescheduleBackup();
        default:
          await runSmartSyncOnce().timeout(const Duration(minutes: 5));
      }
    } catch (error) {
      debugPrint('background $task: $error');
    }
    // Always true: a retry would only ask the same question again, and the next
    // period comes regardless.
    return true;
  });
}

Future<void> _rescheduleBackup() async {
  final tokens = TokenStore();
  await tokens.load();
  final account = tokens.active;
  if (account == null) return;
  await schedulePhotoBackup(await BackupSettings.load(account.userId));
}
