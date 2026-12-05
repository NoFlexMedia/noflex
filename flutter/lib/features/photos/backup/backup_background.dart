// SPDX-License-Identifier: AGPL-3.0-only
//
// Camera-roll backup while the app isn't open: WorkManager on Android, a
// BGProcessingTask on iOS, under its own identifier. It hashes what's new,
// asks the library what it has, and hands the rest to the system as
// background uploads, which finish without it. No get_it: this runs in its
// own isolate, with none of the app's services.

import 'dart:async';
import 'dart:io';

import 'package:background_downloader/background_downloader.dart';
import 'package:ferry/ferry.dart';
import 'package:path_provider/path_provider.dart';
import 'package:photo_manager/photo_manager.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:workmanager/workmanager.dart';

import '../../../graphql/queries/__generated__/photo_device_assets_present.req.gql.dart';
import '../../../services/background_work.dart';
import '../../../services/graphql.dart';
import '../../../services/tokens.dart';
import '../../downloads/downloads_service.dart';
import 'backup_index.dart';
import 'backup_settings.dart';
import 'device_library.dart';
import 'hashing.dart';
import 'photo_api.dart';
import 'transports.dart';
import 'upload_queue.dart';

/// Must match `Info.plist` and `AppDelegate.swift`.
const photoBackupTask = 'dev.noflex.app.photoBackup';

/// What one run takes on, so it ends inside what the system allows.
const _runBudget = Duration(minutes: 4);

Future<void> schedulePhotoBackup(BackupSettings settings) async {
  if (!hasCameraRoll) return;
  await initializeBackgroundWork();
  if (!settings.enabled) {
    await Workmanager().cancelByUniqueName(photoBackupTask);
    return;
  }
  final constraints = Constraints(
    networkType: settings.wifiOnly
        ? NetworkType.unmetered
        : NetworkType.connected,
    requiresCharging: settings.chargingOnly,
    requiresBatteryNotLow: true,
  );
  if (Platform.isIOS) {
    await Workmanager().registerProcessingTask(
      photoBackupTask,
      photoBackupTask,
      constraints: constraints,
    );
  } else {
    await Workmanager().registerPeriodicTask(
      photoBackupTask,
      photoBackupTask,
      frequency: const Duration(hours: 1),
      existingWorkPolicy: ExistingPeriodicWorkPolicy.update,
      constraints: constraints,
    );
  }
}

/// Mark what the library already has by device id, so a reinstalled phone
/// doesn't hash its whole camera roll again.
Future<void> rememberKnownDevices(
  GraphqlService graphql,
  BackupIndex index,
  List<AssetEntity> unknown,
) async {
  for (var start = 0; start < unknown.length; start += 1000) {
    final slice = unknown.sublist(
      start,
      start + 1000 < unknown.length ? start + 1000 : unknown.length,
    );
    try {
      final data = await graphql.run(
        GPhotoDeviceAssetsPresentReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.ids.replace([for (final asset in slice) asset.id]),
        ),
      );
      final present = data.photoDeviceAssetsPresent.toSet();
      for (final asset in slice) {
        if (present.contains(asset.id)) {
          index.markBackedUp(asset.id, modifiedMs: modifiedMsOf(asset));
        }
      }
    } on Exception {
      // Hashing finds them as well, only slower.
      return;
    }
  }
}

Future<void> runPhotoBackupOnce() async {
  final prefs = await SharedPreferences.getInstance();
  await prefs.reload();
  // The app on screen backs up for itself. Two copies of the index would
  // overwrite each other, and two refreshes of one token would look like
  // replay to the server, which ends the session.
  final stamp = prefs.getInt(foregroundStampKey) ?? 0;
  if (DateTime.now().millisecondsSinceEpoch - stamp <
      const Duration(minutes: 2).inMilliseconds) {
    return;
  }
  final tokens = TokenStore();
  await tokens.load();
  final account = tokens.active;
  if (account == null || tokens.origin.value == null) return;
  final settings = await BackupSettings.load(account.userId);
  if (!settings.enabled) return;

  PhotoManager.setIgnorePermissionCheck(true);
  final index = BackupIndex.forAccount(
    (await getApplicationSupportDirectory()).path,
    account.userId,
  );
  await index.load();
  final deadline = DateTime.now().add(_runBudget);
  try {
    final going = <String>{};
    for (final record in await FileDownloader().database.allRecords(
      group: photoUploadGroup,
    )) {
      final id = record.taskId.replaceFirst('photo:', '');
      final result = BackgroundTransport.resultOf(
        record.status,
        record.exception,
        null,
        null,
      );
      if (result == null) {
        going.add(id);
      } else if (result.outcome == SendOutcome.landed ||
          result.outcome == SendOutcome.alreadyHas) {
        index.markBackedUp(id);
      }
    }

    final graphql = GraphqlService(tokens);
    final api = GraphqlPhotoUploadApi(graphql, tokens);
    final assets = await deviceAssets(settings.albumIds);
    await rememberKnownDevices(graphql, index, [
      for (final asset in assets)
        if (!index.entries.containsKey(asset.id)) asset,
    ]);

    final untimed = await addedNotTaken();
    // Hash what's new, then ask the library about all of it at once.
    final candidates = <(AssetEntity, UploadItem)>[];
    // Each asset, and a Live Photo's clip beside it.
    final parts = [
      for (final asset in assets) ...[
        uploadSourceOf(
          asset,
          index.entries[asset.id],
          knowsWhenTaken: !untimed.contains(asset.id),
        ),
        if (hasLiveClip(asset))
          liveClipSourceOf(asset, index.entries[liveClipKey(asset.id)]),
      ],
    ];
    final assetOf = {for (final asset in assets) asset.id: asset};
    for (final source in parts) {
      if (DateTime.now().isAfter(deadline)) break;
      if (going.contains(source.key)) continue;
      final asset = assetOf[source.key.replaceFirst(RegExp(r'#clip$'), '')]!;
      final entry = index.entries[source.key];
      final need = backupNeedOf(entry, modifiedMs: modifiedMsOf(asset));
      if (need == BackupNeed.none) continue;
      var item = UploadItem(
        id: candidates.length,
        source: source,
        status: UploadStatus.checking,
        sha256: need == BackupNeed.send ? entry!.sha256 : null,
      );
      if (need == BackupNeed.hash) {
        final path = await source.resolve();
        if (path == null) continue;
        final size = await File(path).length();
        final name = item.fileName.isEmpty
            ? path.split(Platform.pathSeparator).last
            : item.fileName;
        final sha = await sha256OfFile(path);
        index.hashed(
          source.key,
          modifiedMs: modifiedMsOf(asset),
          sha256: sha,
          size: size,
          fileName: name,
        );
        item = item.copyWith(sha256: sha, size: size, fileName: name);
      }
      candidates.add((asset, item));
    }
    for (var start = 0; start < candidates.length; start += checkBatch) {
      final slice = candidates.sublist(
        start,
        start + checkBatch < candidates.length
            ? start + checkBatch
            : candidates.length,
      );
      final present = await api.checksumsPresent([
        for (final (_, item) in slice) item.sha256!,
      ]);
      for (final (_, item) in slice) {
        final key = item.source.key;
        if (present.contains(item.sha256)) {
          index.markBackedUp(key);
          continue;
        }
        if (DateTime.now().isAfter(deadline)) continue;
        final UploadStart start;
        try {
          start = await api.begin(item);
        } on QuotaExceeded {
          // Nothing more fits; the app says so when it's next open.
          return;
        }
        switch (start) {
          case UploadExisting():
            index.markBackedUp(key);
          case UploadSend(:final url):
            final path = await item.source.resolve();
            if (path == null) continue;
            // A resumed upload sends the whole file too: the server skips
            // what it already has.
            await FileDownloader().enqueue(
              photoUploadTask(
                id: BackgroundTransport.taskIdOf(key),
                url: url,
                path: path,
                wifiOnly: settings.wifiOnly,
              ),
            );
        }
      }
    }
  } finally {
    await index.save();
  }
}
