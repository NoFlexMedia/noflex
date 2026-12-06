// SPDX-License-Identifier: AGPL-3.0-only
//
// Backing up this phone's camera roll to the viewer's library while the app
// is open, and keeping the timeline's view of what's only on the device. The
// headless run (`backup_background.dart`) does the same with the app closed;
// the foreground stamp keeps the two from working at once.

import 'dart:async';
import 'dart:io';

import 'package:background_downloader/background_downloader.dart';
import 'package:path_provider/path_provider.dart';
import 'package:photo_manager/photo_manager.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../services/graphql.dart';
import '../../../services/network_service.dart';
import '../../../services/session.dart';
import '../../../services/tokens.dart';
import '../photo_models.dart';
import '../photos_service.dart';
import 'backup_background.dart';
import 'backup_index.dart';
import 'backup_settings.dart';
import 'device_library.dart';
import 'free_up.dart';
import 'hashing.dart';
import 'photo_api.dart';
import 'power.dart';
import 'transports.dart';
import 'upload_queue.dart';

/// What the device holds that the library has, for freeing up space.
typedef BackedUpOnDevice = ({List<String> ids, int bytes});

class PhotoBackupService {
  final settings = signal(const BackupSettings());
  final access = signal(DeviceAccess.none);
  final albums = signal<List<DeviceAlbum>>(const []);
  final scanning = signal(false);
  final charging = signal(true);

  /// Device photos the library doesn't have yet, by the last look, for the
  /// timeline.
  final local = signal<List<LocalPhoto>>(const []);
  late final pending = computed(() => local.value.length);
  final backedUp = signal<BackedUpOnDevice>((ids: const [], bytes: 0));

  /// The queue for whoever is backing up now; null when nobody is.
  final queue = signal<UploadQueue?>(null);

  /// Why backup is holding off, when it is.
  late final waitingFor = computed(() {
    final current = settings.value;
    if (!current.enabled) return null;
    if (current.wifiOnly && !getIt<NetworkService>().unmetered.value) {
      return 'Waiting for Wi-Fi';
    }
    if (current.chargingOnly && !charging.value) return 'Waiting to charge';
    return null;
  });

  String? _account;
  BackupIndex? _index;
  BackgroundTransport? _transport;
  final _assets = <String, AssetEntity>{};
  Timer? _rescan;
  Timer? _saveSoon;
  Timer? _power;
  void Function()? _stopFollowing;
  void Function()? _stopPausing;
  bool _started = false;
  bool _scanAgain = false;

  PhotosService get _photos => getIt<PhotosService>();

  /// Follow the session: back up for whoever is in, with a library.
  void start() {
    if (!hasCameraRoll || _started) return;
    _started = true;
    FileDownloader().registerCallbacks(
      group: photoUploadGroup,
      taskStatusCallback: (update) => _transport?.onStatus(update),
      taskProgressCallback: (update) => _transport?.onProgress(update),
    );
    final session = getIt<SessionService>();
    _stopFollowing = effect(() {
      final user = session.phase.value == AppPhase.app
          ? session.viewer.value?.id
          : null;
      final library = session.photoLibraryId.value;
      untracked(() => unawaited(_useAccount(library == null ? null : user)));
    });
    PhotoManager.addChangeCallback(_onDeviceChange);
    unawaited(PhotoManager.startChangeNotify());
  }

  Future<void> _useAccount(String? accountId) async {
    if (accountId == _account) return;
    _stop();
    _account = accountId;
    if (accountId == null) return;
    final loaded = await BackupSettings.load(accountId);
    final index = BackupIndex.forAccount(
      (await getApplicationSupportDirectory()).path,
      accountId,
    );
    await index.load();
    if (_account != accountId) return;
    _index = index;
    settings.value = loaded;
    access.value = await deviceAccess();
    if (_account != accountId) return;
    _follow(accountId, index);
    await scan();
  }

  void _stop() {
    _stopPausing?.call();
    _stopPausing = null;
    _power?.cancel();
    queue.value?.dispose();
    queue.value = null;
    _transport = null;
    _assets.clear();
    _saveSoon?.cancel();
    final index = _index;
    if (index != null) unawaited(index.save());
    _index = null;
    batch(() {
      local.value = const [];
      backedUp.value = (ids: const [], bytes: 0);
      settings.value = const BackupSettings();
    });
  }

  /// The queue sends only while the device is where the viewer said. It's
  /// [account]'s: switching profile disposes of it, and what it had in
  /// flight stops there.
  void _follow(String account, BackupIndex index) {
    final transport = BackgroundTransport(
      account: account,
      wifiOnly: () => settings.value.wifiOnly,
    );
    _transport = transport;
    final next = UploadQueue(
      api: GraphqlPhotoUploadApi(getIt<GraphqlService>(), getIt<TokenStore>()),
      transport: transport,
      hasher: sha256OfFile,
      onHashed: (item) => _hashed(index, item),
      onFinished: (source, status) => _finished(index, source, status),
    );
    queue.value = next;
    _stopPausing = effect(() {
      next.paused.value = !settings.value.enabled || waitingFor.value != null;
    });
    _power = Timer.periodic(const Duration(minutes: 1), (_) => _checkPower());
    _checkPower();
  }

  void _checkPower() {
    if (!settings.value.chargingOnly) return;
    unawaited(isCharging().then((value) => charging.value = value));
  }

  void _hashed(BackupIndex index, UploadItem item) {
    final asset = _assets[item.source.key];
    if (asset == null || item.sha256 == null) return;
    index.hashed(
      item.source.key,
      modifiedMs: modifiedMsOf(asset),
      sha256: item.sha256!,
      size: item.size,
      fileName: item.fileName,
    );
    _saveLater();
  }

  void _finished(BackupIndex index, UploadSource source, UploadStatus status) {
    final id = source.deviceAssetId;
    if (id == null) return;
    index.markBackedUp(id);
    _saveLater();
    if (status == UploadStatus.done) _photos.landed();
    _rescanSoon();
  }

  void _saveLater() {
    _saveSoon?.cancel();
    _saveSoon = Timer(const Duration(seconds: 2), () {
      final index = _index;
      if (index != null) unawaited(index.save());
    });
  }

  void _onDeviceChange(_) => _rescanSoon();

  void _rescanSoon() {
    _rescan?.cancel();
    _rescan = Timer(const Duration(seconds: 3), () => unawaited(scan()));
  }

  /// Look over the device again: what the library lacks goes on the
  /// timeline, and into the queue while backup is on.
  Future<void> scan() async {
    final index = _index;
    final account = _account;
    if (index == null || account == null) return;
    // A change mid-look (an album dropped, say) looks again after.
    if (scanning.value) {
      _scanAgain = true;
      return;
    }
    scanning.value = true;
    try {
      access.value = await deviceAccess();
      if (access.value == DeviceAccess.none) {
        local.value = const [];
        return;
      }
      // Transfers carry on without the app: what's still going isn't sent
      // twice, and what finished is found by its checksum like the rest.
      final going = await reconcileUploadRecords(account);
      final albumIds = settings.value.albumIds;
      final assets = await deviceAssets(albumIds);
      final untimed = await addedNotTaken();
      if (_account != account) return;
      final onlyHere = <LocalPhoto>[];
      final sources = <UploadSource>[];
      final onDevice = <String>[];
      var bytes = 0;
      _assets.clear();
      for (final asset in assets) {
        _assets[asset.id] = asset;
        final entry = index.entries[asset.id];
        final need = backupNeedOf(entry, modifiedMs: modifiedMsOf(asset));
        // A Live Photo's clip goes up beside its still.
        var clipSafe = true;
        if (hasLiveClip(asset)) {
          final key = liveClipKey(asset.id);
          _assets[key] = asset;
          final clip = index.entries[key];
          if (backupNeedOf(clip, modifiedMs: modifiedMsOf(asset)) !=
              BackupNeed.none) {
            clipSafe = false;
            if (!going.contains(key)) {
              sources.add(liveClipSourceOf(asset, clip));
            }
          }
        }
        if (need == BackupNeed.none) {
          // Freeing up space takes the clip too, so only once it's safe.
          if (clipSafe && entry?.sha256 != null) {
            onDevice.add(asset.id);
            bytes += entry?.size ?? 0;
          }
          continue;
        }
        onlyHere.add(localPhotoOf(asset));
        if (!going.contains(asset.id)) {
          sources.add(
            uploadSourceOf(
              asset,
              entry,
              knowsWhenTaken: !untimed.contains(asset.id),
            ),
          );
        }
      }
      batch(() {
        local.value = onlyHere;
        backedUp.value = (ids: onDevice, bytes: bytes);
      });
      if (settings.value.enabled && settings.value.albumIds == albumIds) {
        // What an album no longer backed up had waiting goes with it.
        queue.value
          ?..retain({for (final source in sources) source.key, ...going})
          ..add(sources);
      }
      // Their counts on the backup page, when it's been opened.
      if (albums.value.isNotEmpty) albums.value = await deviceAlbums();
    } finally {
      scanning.value = false;
    }
    if (_scanAgain) {
      _scanAgain = false;
      await scan();
    }
  }

  Future<void> update(BackupSettings next) async {
    final account = _account;
    if (account == null) return;
    final albumsChanged = next.albumIds != settings.value.albumIds;
    settings.value = next;
    await next.save(account);
    await schedulePhotoBackup(next);
    _checkPower();
    if (albumsChanged || next.enabled) await scan();
  }

  /// Ask to see the photo library, and read its albums for choosing what
  /// to back up. False when the viewer didn't allow it.
  Future<bool> requestAccess() async {
    access.value = await deviceAccess(ask: true);
    if (access.value == DeviceAccess.none) return false;
    await loadAlbums();
    return true;
  }

  /// Turn backup on for [albumIds], as the viewer chose them.
  Future<void> enable(Set<String> albumIds) =>
      update(settings.value.copyWith(enabled: true, albumIds: albumIds));

  Future<void> loadAlbums() async {
    if (access.value == DeviceAccess.none) return;
    albums.value = await deviceAlbums();
  }

  /// iOS's limited access: let the viewer pick more.
  Future<void> pickMore() async {
    await PhotoManager.presentLimited();
    await scan();
  }

  /// Ask the library, now, which of [deviceIds] it keeps exactly as they
  /// are on this device: each file by its checksum, a Live Photo's clip as
  /// well as its still. Only those may be deleted.
  Future<DeviceDeletion> checkDeletion(List<String> deviceIds) async {
    final index = _index;
    if (index == null) return planDeviceDeletion(const [], const {});
    final copies = <DeviceCopy>[];
    for (final id in deviceIds) {
      final asset = await AssetEntity.fromId(id);
      if (asset == null) continue;
      // The index's checksum stands for the file only as it was when hashed.
      final modifiedMs = modifiedMsOf(asset);
      String? current(String key) {
        final entry = index.entries[key];
        return entry?.modifiedMs == modifiedMs ? entry?.sha256 : null;
      }

      copies.add((
        id: id,
        checksums: [
          current(id),
          if (hasLiveClip(asset)) current(liveClipKey(id)),
        ],
        bytes: index.entries[id]?.size ?? 0,
      ));
    }
    return _ask(copies);
  }

  Future<DeviceDeletion> _ask(List<DeviceCopy> copies) async {
    final checksums = {for (final copy in copies) ...copy.checksums.nonNulls}
        .toList();
    final held = checksums.isEmpty
        ? const <String, HeldOriginal>{}
        : await originalsHeld(getIt<GraphqlService>(), checksums);
    return planDeviceDeletion(copies, held);
  }

  /// Delete [checked]'s device copies, asking the library once more first,
  /// so nothing goes that it stopped keeping since. The system asks the
  /// viewer to confirm too; returns how many went.
  Future<int> delete(DeviceDeletion checked) async {
    final now = await _ask(checked.copies);
    final ids = now.ids.toSet().intersection(checked.ids.toSet()).toList();
    if (ids.isEmpty) return 0;
    final gone = await PhotoManager.editor.deleteWithIds(ids);
    await scan();
    return gone.length;
  }

  void dispose() {
    _stop();
    _stopFollowing?.call();
    _rescan?.cancel();
    PhotoManager.removeChangeCallback(_onDeviceChange);
  }
}

/// Whether this platform backs up a camera roll at all.
bool get backupSupported => Platform.isAndroid || Platform.isIOS;
