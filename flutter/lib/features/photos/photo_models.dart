// SPDX-License-Identifier: AGPL-3.0-only
//
// What the timeline draws: photos in the library, and on a phone the ones
// still only on the device. Generated types map to these where they arrive.

import 'package:flutter/foundation.dart';

import '../../graphql/queries/fragments/__generated__/photo_tile.data.gql.dart';

@immutable
sealed class PhotoItem {
  const PhotoItem();

  /// Unique across both kinds, for keys.
  String get key;
  DateTime get takenAt;
  double? get aspectRatio;
  bool get isVideo;
}

/// A photo or video in the viewer's library.
@immutable
class RemotePhoto extends PhotoItem {
  const RemotePhoto({
    required this.workId,
    required this.takenAt,
    required this.isVideo,
    this.ownerId = '',
    this.takenOffsetMinutes,
    this.takenMonth,
    this.aspectRatio,
    this.thumbhash,
    this.thumbUrl,
    this.hasMotion = false,
    this.favorite = false,
    this.archived = false,
    this.trashedAt,
    this.locked = false,
    this.deviceAssetId,
    this.burstCount = 0,
    this.isAnimated = false,
    this.isPanorama = false,
    this.edited = false,
    this.editPending = false,
  });

  factory RemotePhoto.fromTile(GPhotoTile tile) => RemotePhoto(
    workId: tile.workId,
    ownerId: tile.ownerId,
    takenAt: tile.takenAt,
    takenOffsetMinutes: tile.takenOffsetMinutes,
    takenMonth: tile.takenMonth,
    isVideo: tile.media.name == 'VIDEO',
    aspectRatio: tile.aspectRatio,
    thumbhash: tile.thumbhash,
    thumbUrl: tile.thumbUrl,
    hasMotion: tile.hasMotion,
    favorite: tile.favorite,
    archived: tile.archived,
    trashedAt: tile.trashedAt,
    locked: tile.locked,
    deviceAssetId: tile.deviceAssetId,
    burstCount: tile.burstCount,
    isAnimated: tile.isAnimated,
    isPanorama: tile.isPanorama,
    edited: tile.edit != null,
    editPending: tile.edit?.state.name == 'PENDING',
  );

  final String workId;

  /// Whose library it's in: the viewer's, or a partner's or album member's.
  final String ownerId;
  @override
  final DateTime takenAt;

  /// The offset the camera recorded, which its day is counted in.
  final int? takenOffsetMinutes;

  /// `YYYY-MM` as the server groups it; null where it wasn't read.
  final String? takenMonth;
  @override
  final bool isVideo;
  @override
  final double? aspectRatio;
  final String? thumbhash;
  final String? thumbUrl;
  final bool hasMotion;
  final bool favorite;
  final bool archived;
  final DateTime? trashedAt;

  /// In the Locked Folder: its pictures are never written to disk here.
  final bool locked;
  final String? deviceAssetId;

  /// Frames in the burst it's the cover of, itself included; 0 for none.
  final int burstCount;

  /// An animated GIF, WebP or AVIF, which plays from its original.
  final bool isAnimated;
  final bool isPanorama;

  /// Whether it shows an edit rather than its original.
  final bool edited;

  /// Whether an edit render is currently pending.
  final bool editPending;

  @override
  String get key => 'r:$workId';
}

/// A photo or video on this device that isn't in the library yet.
@immutable
class LocalPhoto extends PhotoItem {
  const LocalPhoto({
    required this.assetId,
    required this.takenAt,
    required this.isVideo,
    this.aspectRatio,
    this.width = 0,
    this.height = 0,
  });

  final String assetId;
  @override
  final DateTime takenAt;
  @override
  final bool isVideo;
  @override
  final double? aspectRatio;
  final int width;
  final int height;

  @override
  String get key => 'l:$assetId';
}

/// `YYYY-MM` of a moment, in this device's zone, as the server groups by.
String monthKeyOf(DateTime moment) {
  final local = moment.toLocal();
  return '${local.year.toString().padLeft(4, '0')}-'
      '${local.month.toString().padLeft(2, '0')}';
}

/// When [item] was taken, on the clock where it was taken when the camera
/// said, else in this device's zone: what its day and time read as.
DateTime takenLocal(PhotoItem item) {
  final offset = item is RemotePhoto ? item.takenOffsetMinutes : null;
  return offset == null
      ? item.takenAt.toLocal()
      : item.takenAt.toUtc().add(Duration(minutes: offset));
}

/// `YYYY-MM-DD` of the day [item] was taken, by [takenLocal].
String dayKeyOf(PhotoItem item) {
  final at = takenLocal(item);
  return '${at.year.toString().padLeft(4, '0')}-'
      '${at.month.toString().padLeft(2, '0')}-'
      '${at.day.toString().padLeft(2, '0')}';
}

/// One month of the timeline as drawn: what the library has, with what's
/// only on this device merged in.
@immutable
class TimelineMonth {
  const TimelineMonth({
    required this.month,
    required this.count,
    required this.items,
    this.loading = false,
    this.error,
  });

  /// `YYYY-MM`.
  final String month;
  final int count;

  /// Null until the library's photos in it have been read.
  final List<PhotoItem>? items;
  final bool loading;
  final String? error;
}

/// The library's months, as read so far.
@immutable
class RemoteMonth {
  const RemoteMonth({
    required this.month,
    required this.count,
    this.assets,
    this.loading = false,
    this.error,
  });

  final String month;
  final int count;
  final List<RemotePhoto>? assets;
  final bool loading;
  final String? error;

  RemoteMonth copyWith({
    int? count,
    List<RemotePhoto>? assets,
    bool clearAssets = false,
    bool? loading,
    String? error,
    bool clearError = false,
  }) => RemoteMonth(
    month: month,
    count: count ?? this.count,
    assets: clearAssets ? null : assets ?? this.assets,
    loading: loading ?? this.loading,
    error: clearError ? null : error ?? this.error,
  );
}

/// The library's months with what's only on this device merged in, newest
/// first. A device photo the library already has (by its device id) shows
/// once, as the library's.
List<TimelineMonth> mergeTimeline(
  List<RemoteMonth> remote,
  List<LocalPhoto> local,
) {
  final localByMonth = <String, List<LocalPhoto>>{};
  for (final photo in local) {
    (localByMonth[monthKeyOf(photo.takenAt)] ??= []).add(photo);
  }
  final keys = {
    for (final month in remote) month.month,
    ...localByMonth.keys,
  }.toList()..sort((a, b) => b.compareTo(a));
  final remoteByMonth = {for (final month in remote) month.month: month};
  return [
    for (final key in keys)
      () {
        final library = remoteByMonth[key];
        var device = localByMonth[key] ?? const <LocalPhoto>[];
        final assets = library?.assets;
        if (assets != null && device.isNotEmpty) {
          final known = {
            for (final asset in assets)
              if (asset.deviceAssetId != null) asset.deviceAssetId,
          };
          device = [
            for (final photo in device)
              if (!known.contains(photo.assetId)) photo,
          ];
        }
        final List<PhotoItem>? items;
        if (library == null || library.count == 0) {
          items = [...device];
        } else if (assets == null) {
          items = null;
        } else {
          items = <PhotoItem>[...assets, ...device];
        }
        items?.sort((a, b) => b.takenAt.compareTo(a.takenAt));
        return TimelineMonth(
          month: key,
          count: (assets?.length ?? library?.count ?? 0) + device.length,
          items: items,
          loading: library?.loading ?? false,
          error: library?.error,
        );
      }(),
  ];
}
