// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:workmanager/workmanager.dart';

/// Upgraded installs can still receive this WorkManager callback.
const smartSyncTask = 'dev.noflex.app.smartDownloads';

Future<void> cancelLegacySmartSync() async {
  if (!Platform.isAndroid) return;
  try {
    await Workmanager().cancelByUniqueName(smartSyncTask);
  } on Exception catch (error) {
    debugPrint('cancel legacy downloads job: $error');
  }
}
