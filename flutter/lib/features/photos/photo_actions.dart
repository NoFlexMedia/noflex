// SPDX-License-Identifier: AGPL-3.0-only
//
// What can be done to photos, one or many: the mutations behind the action
// bar and the viewer, as the web's `lib/photos/actions.ts`.

import 'package:built_collection/built_collection.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/add_to_photo_album.req.gql.dart';
import '../../graphql/queries/__generated__/create_photo_album.req.gql.dart';
import '../../graphql/queries/__generated__/delete_photos.req.gql.dart';
import '../../graphql/queries/__generated__/edit_photos.req.gql.dart';
import '../../graphql/queries/__generated__/empty_photo_trash.req.gql.dart';
import '../../graphql/queries/__generated__/move_photos_out_of_locked_folder.req.gql.dart';
import '../../graphql/queries/__generated__/move_photos_to_locked_folder.req.gql.dart';
import '../../graphql/queries/__generated__/remove_from_photo_album.req.gql.dart';
import '../../graphql/queries/__generated__/restore_photos.req.gql.dart';
import '../../graphql/queries/__generated__/set_photos_archived.req.gql.dart';
import '../../graphql/queries/__generated__/set_photos_favorite.req.gql.dart';
import '../../graphql/queries/__generated__/trash_photos.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/photo_album_card.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/photo_tile.data.gql.dart';
import '../../services/graphql.dart';
import 'photo_models.dart';

/// An album as its card draws it.
class AlbumSummary {
  const AlbumSummary({
    required this.id,
    required this.title,
    required this.itemCount,
    required this.memberCount,
    required this.access,
    this.description,
    this.ownerName,
    this.coverThumbUrl,
    this.coverThumbhash,
    this.unread = 0,
    this.neverSeen = false,
  });

  factory AlbumSummary.fromCard(GPhotoAlbumCard card) => AlbumSummary(
    id: card.id,
    title: card.title,
    description: card.description,
    itemCount: card.itemCount,
    memberCount: card.memberCount,
    access: card.access ?? GAlbumAccess.VIEWER,
    ownerName: card.owner?.name,
    coverThumbUrl: card.cover?.thumbUrl,
    coverThumbhash: card.cover?.thumbhash,
    unread: card.unread?.count ?? 0,
    neverSeen: card.unread != null && card.unread!.lastSeenAt == null,
  );

  final String id;
  final String title;
  final String? description;
  final int itemCount;
  final int memberCount;
  final GAlbumAccess access;
  final String? ownerName;
  final String? coverThumbUrl;
  final String? coverThumbhash;

  /// What's new in it since the viewer last looked.
  final int unread;

  /// Whether the viewer has never opened it.
  final bool neverSeen;

  bool get owned => access == GAlbumAccess.OWNER;
  bool get canAdd => access != GAlbumAccess.VIEWER;
}

/// Bumped by anything that changes what's in the library's views, so the
/// pages showing them read again.
final photosChanged = signal(0);

GraphqlService get _graphql => getIt<GraphqlService>();

List<RemotePhoto> _tiles(Iterable<GPhotoTile> tiles) => [
  for (final tile in tiles) RemotePhoto.fromTile(tile),
];

Future<List<RemotePhoto>> setFavorite(List<String> ids, bool favorite) async {
  final data = await _graphql.run(
    GSetPhotosFavoriteReq(
      (b) => b.vars
        ..workIds.replace(ids)
        ..favorite = favorite,
    ),
  );
  return _tiles(data.setPhotosFavorite);
}

Future<List<RemotePhoto>> setArchived(List<String> ids, bool archived) async {
  final data = await _graphql.run(
    GSetPhotosArchivedReq(
      (b) => b.vars
        ..workIds.replace(ids)
        ..archived = archived,
    ),
  );
  return _tiles(data.setPhotosArchived);
}

Future<List<RemotePhoto>> trash(List<String> ids) async {
  final data = await _graphql.run(
    GTrashPhotosReq((b) => b.vars.workIds.replace(ids)),
  );
  return _tiles(data.trashPhotos);
}

Future<List<RemotePhoto>> restore(List<String> ids) async {
  final data = await _graphql.run(
    GRestorePhotosReq((b) => b.vars.workIds.replace(ids)),
  );
  return _tiles(data.restorePhotos);
}

/// Delete trashed photos for good; returns the ids that went.
Future<List<String>> deleteForever(List<String> ids) async {
  final data = await _graphql.run(
    GDeletePhotosReq((b) => b.vars.workIds.replace(ids)),
  );
  return data.deletePhotos.toList();
}

Future<List<String>> emptyTrash() async {
  final data = await _graphql.run(GEmptyPhotoTrashReq());
  return data.emptyPhotoTrash.toList();
}

/// Move each of [ids] by [shiftMinutes], keeping its own offset, and set or
/// forget where they were taken.
Future<List<RemotePhoto>> edit(
  List<String> ids, {
  int? shiftMinutes,
  (double, double)? location,
  bool clearLocation = false,
}) async {
  final data = await _graphql.run(
    GEditPhotosReq(
      (b) => b.vars
        ..workIds.replace(ids)
        ..input.shiftMinutes = shiftMinutes
        ..input.clearLocation = clearLocation
        ..input.location = location == null
            ? null
            : (GPhotoLocationInputBuilder()
                ..latitude = location.$1
                ..longitude = location.$2),
    ),
  );
  return _tiles(data.editPhotos);
}

Future<AlbumSummary> addToAlbum(String album, List<String> ids) async {
  final data = await _graphql.run(
    GAddToPhotoAlbumReq(
      (b) => b.vars
        ..id = album
        ..workIds.replace(ids),
    ),
  );
  return AlbumSummary.fromCard(data.addToPhotoAlbum);
}

Future<AlbumSummary> removeFromAlbum(String album, List<String> ids) async {
  final data = await _graphql.run(
    GRemoveFromPhotoAlbumReq(
      (b) => b.vars
        ..id = album
        ..workIds.replace(ids),
    ),
  );
  return AlbumSummary.fromCard(data.removeFromPhotoAlbum);
}

Future<AlbumSummary> createAlbum(
  String title, {
  List<String> ids = const [],
}) async {
  final data = await _graphql.run(
    GCreatePhotoAlbumReq(
      (b) => b.vars.input
        ..title = title
        ..workIds = ListBuilder(ids),
    ),
  );
  return AlbumSummary.fromCard(data.createPhotoAlbum);
}

Future<List<String>> moveToLockedFolder(List<String> ids) async {
  final data = await _graphql.run(
    GMovePhotosToLockedFolderReq((b) => b.vars.workIds.replace(ids)),
  );
  return data.movePhotosToLockedFolder.toList();
}

Future<List<String>> moveOutOfLockedFolder(List<String> ids) async {
  final data = await _graphql.run(
    GMovePhotosOutOfLockedFolderReq((b) => b.vars.workIds.replace(ids)),
  );
  return data.movePhotosOutOfLockedFolder.toList();
}
