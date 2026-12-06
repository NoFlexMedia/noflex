// SPDX-License-Identifier: AGPL-3.0-only
//
// The device's own photos through photo_manager: permission, albums, assets
// and their files, iCloud's included.

import 'dart:io';

import 'package:flutter/services.dart';
import 'package:path/path.dart' as p;
import 'package:photo_manager/photo_manager.dart';

import '../photo_models.dart';
import 'backup_index.dart';
import 'upload_queue.dart';

/// Android's media location permission too: without it the system strips GPS
/// from every file the app reads.
const _permission = PermissionRequestOption(
  androidPermission: AndroidPermission(
    type: RequestType.common,
    mediaLocation: true,
  ),
);

enum DeviceAccess {
  none,

  /// iOS's "Selected Photos" or Android 14's partial access: only what the
  /// person picked.
  limited,
  full,
}

/// Whether there's a camera roll to back up: phones only.
bool get hasCameraRoll => Platform.isAndroid || Platform.isIOS;

Future<DeviceAccess> deviceAccess({bool ask = false}) async {
  if (!hasCameraRoll) return DeviceAccess.none;
  final state = ask
      ? await PhotoManager.requestPermissionExtend(requestOption: _permission)
      : await PhotoManager.getPermissionState(requestOption: _permission);
  return switch (state) {
    PermissionState.authorized => DeviceAccess.full,
    PermissionState.limited => DeviceAccess.limited,
    _ => DeviceAccess.none,
  };
}

class DeviceAlbum {
  const DeviceAlbum({
    required this.id,
    required this.name,
    required this.count,
    this.isCamera = false,
  });
  final String id;
  final String name;
  final int count;

  /// What the camera takes: Android's `DCIM/Camera`, or iOS's Recents,
  /// which is its camera roll. Backup starts from it, and from nothing else,
  /// so screenshots, screen recordings and whatever apps save stay on the
  /// phone until they're chosen.
  final bool isCamera;
}

/// Whether an Android folder, by its path under the storage root, is the
/// camera's own.
bool isCameraFolder(String? relativePath) {
  if (relativePath == null) return false;
  final path = relativePath.toLowerCase().replaceAll(RegExp(r'^/+|/+$'), '');
  return path == 'dcim/camera';
}

/// The albums the camera writes to, which backup starts with.
Set<String> cameraAlbumIds(Iterable<DeviceAlbum> albums) => {
  for (final album in albums)
    if (album.isCamera) album.id,
};

Future<bool> _isCamera(AssetPathEntity path) async {
  if (Platform.isIOS) {
    return path.isAll ||
        path.albumTypeEx?.darwin?.subtype ==
            PMDarwinAssetCollectionSubtype.smartAlbumUserLibrary;
  }
  if (path.isAll) return false;
  return isCameraFolder(await path.relativePathAsync);
}

/// The device's albums for backup to choose from, the camera's first.
/// Android's album of everything isn't one: backing it up whole is what
/// sent every screenshot and screen recording along.
Future<List<DeviceAlbum>> deviceAlbums() async {
  final paths = await PhotoManager.getAssetPathList(type: RequestType.common);
  final albums = [
    for (final path in paths)
      if (Platform.isIOS || !path.isAll)
        DeviceAlbum(
          id: path.id,
          name: path.name.isEmpty ? 'Unnamed album' : path.name,
          count: await path.assetCountAsync,
          isCamera: await _isCamera(path),
        ),
  ];
  return [
    ...albums.where((album) => album.isCamera),
    ...albums.where((album) => !album.isCamera),
  ];
}

/// Every photo and video in [albumIds], once each however many albums it's
/// in; with none chosen yet, the camera's.
Future<List<AssetEntity>> deviceAssets(Set<String>? albumIds) async {
  final paths = await PhotoManager.getAssetPathList(
    type: RequestType.common,
    hasAll: true,
  );
  final wanted = <AssetPathEntity>[
    for (final path in paths)
      if (albumIds == null ? await _isCamera(path) : albumIds.contains(path.id))
        path,
  ];
  final seen = <String>{};
  final assets = <AssetEntity>[];
  const page = 500;
  for (final path in wanted) {
    final count = await path.assetCountAsync;
    for (var start = 0; start < count; start += page) {
      final batch = await path.getAssetListRange(
        start: start,
        end: start + page < count ? start + page : count,
      );
      for (final asset in batch) {
        if (asset.type != AssetType.image && asset.type != AssetType.video) {
          continue;
        }
        if (seen.add(asset.id)) assets.add(asset);
      }
    }
  }
  return assets;
}

/// Android's photos with no capture time of their own. MediaStore leaves
/// `datetaken` empty for a camera that recorded no offset, and photo_manager
/// then reports when the file was added as when it was taken: sent as
/// `takenAt`, that would outweigh the camera's own clock on the server.
Future<Set<String>> addedNotTaken() async {
  if (!Platform.isAndroid) return const {};
  final filter = CustomFilter.sql(
    where: '${CustomColumns.android.dateTaken} IS NULL',
  );
  final count = await PhotoManager.getAssetCount(filterOption: filter);
  final ids = <String>{};
  const page = 500;
  for (var start = 0; start < count; start += page) {
    final batch = await PhotoManager.getAssetListRange(
      start: start,
      end: start + page < count ? start + page : count,
      filterOption: filter,
    );
    ids.addAll(batch.map((asset) => asset.id));
  }
  return ids;
}

int modifiedMsOf(AssetEntity asset) => asset.modifiedDateSecond != null
    ? asset.modifiedDateSecond! * 1000
    : asset.createDateTime.millisecondsSinceEpoch;

LocalPhoto localPhotoOf(AssetEntity asset) {
  final size = asset.orientatedSize;
  return LocalPhoto(
    assetId: asset.id,
    takenAt: asset.createDateTime,
    isVideo: asset.type == AssetType.video,
    aspectRatio: size.height > 0 ? size.width / size.height : null,
    width: size.width.round(),
    height: size.height.round(),
  );
}

/// The original, as the camera wrote it, with its metadata: fetched from
/// iCloud first when only a thumbnail is on the phone.
Future<String?> originalPathOf(AssetEntity asset) async {
  try {
    final file = await asset.loadFile(isOrigin: true);
    return file?.path;
  } on PlatformException {
    return null;
  }
}

UploadSource uploadSourceOf(
  AssetEntity asset,
  BackupEntry? entry, {
  bool knowsWhenTaken = true,
}) {
  final known = entry != null && entry.modifiedMs == modifiedMsOf(asset)
      ? entry
      : null;
  return UploadSource(
    key: asset.id,
    fileName: known?.fileName ?? asset.title ?? '',
    size: known?.size ?? 0,
    sha256: known?.sha256,
    deviceAssetId: asset.id,
    // The device knows when it was taken better than a file's modified
    // time does, and the server prefers what the camera wrote.
    takenAt: knowsWhenTaken ? asset.createDateTime : null,
    resolve: () => originalPathOf(asset),
  );
}

/// A Live Photo's clip, kept in the index beside its still under this key.
/// The server pairs the two by the ContentIdentifier they share, whichever
/// lands first.
String liveClipKey(String assetId) => '$assetId#clip';

/// Whether [asset] carries a Live Photo's clip to back up beside it. Only
/// iOS keeps the clip as a resource of its own; Android's motion photos
/// carry theirs inside the file.
bool hasLiveClip(AssetEntity asset) => Platform.isIOS && asset.isLivePhoto;

/// The clip as the camera wrote it, fetched from iCloud first when need be.
Future<String?> liveClipPathOf(AssetEntity asset) async {
  try {
    final file = await asset.loadFile(isOrigin: true, withSubtype: true);
    return file?.path;
  } on PlatformException {
    return null;
  }
}

UploadSource liveClipSourceOf(AssetEntity asset, BackupEntry? entry) {
  final known = entry != null && entry.modifiedMs == modifiedMsOf(asset)
      ? entry
      : null;
  final title = asset.title ?? '';
  return UploadSource(
    key: liveClipKey(asset.id),
    fileName:
        known?.fileName ?? (title.isEmpty ? '' : p.setExtension(title, '.MOV')),
    size: known?.size ?? 0,
    sha256: known?.sha256,
    deviceAssetId: liveClipKey(asset.id),
    takenAt: asset.createDateTime,
    resolve: () => liveClipPathOf(asset),
  );
}

/// What sending [assets] on purpose puts in the queue: each original, as
/// backup reads it, and an iOS Live Photo's clip beside its still. The
/// server pairs a clip with its still, so the clips are apart: an album
/// takes only the stills.
Future<({List<UploadSource> stills, List<UploadSource> clips})>
deviceUploadSources(List<AssetEntity> assets) async {
  final untimed = await addedNotTaken();
  return (
    stills: [
      for (final asset in assets)
        uploadSourceOf(
          asset,
          null,
          knowsWhenTaken: !untimed.contains(asset.id),
        ),
    ],
    clips: [
      for (final asset in assets)
        if (hasLiveClip(asset)) liveClipSourceOf(asset, null),
    ],
  );
}
