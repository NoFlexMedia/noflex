// SPDX-License-Identifier: AGPL-3.0-only
//
// The queue's server, over GraphQL and the signed byte route.

import 'package:ferry/ferry.dart';
import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;

import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/add_to_photo_album.req.gql.dart';
import '../../../graphql/queries/__generated__/begin_photo_upload.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_checksums_present.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_originals_held.req.gql.dart';
import '../../../services/graphql.dart';
import '../../../services/tokens.dart';
import 'free_up.dart';
import 'upload_queue.dart';

class GraphqlPhotoUploadApi implements PhotoUploadApi {
  GraphqlPhotoUploadApi(
    this._graphql,
    this._tokens, {
    this.fidelity,
    this.locked = false,
    this.restore = false,
    this.moveIn,
  });

  final GraphqlService _graphql;
  final TokenStore _tokens;

  /// How what this sends is kept; null is the library's default.
  final GPhotoFidelity? fidelity;

  /// Straight into the Locked Folder, which must be unlocked meanwhile.
  final bool locked;

  /// Sent on purpose rather than backed up: a photo the library keeps only
  /// as its storage-saver copy goes again, bringing its original back.
  /// Backup leaves it off, so it doesn't undo the storage saver.
  final bool restore;

  /// For [locked]: move in a photo the library has out in Photos, which the
  /// server finds by checksum rather than receive it again.
  final Future<void> Function(String workId)? moveIn;

  /// The question [checksumsPresent] asks: of the Locked Folder when
  /// sending there, where only what's in the folder counts.
  @visibleForTesting
  GPhotoChecksumsPresentReq checksumsRequest(List<String> checksums) =>
      GPhotoChecksumsPresentReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NoCache
          ..vars.checksums.replace(checksums)
          ..vars.locked = locked
          ..vars.restore = restore,
      );

  @override
  Future<Set<String>> checksumsPresent(List<String> checksums) async {
    final data = await _graphql.run(checksumsRequest(checksums));
    return data.photoChecksumsPresent.toSet();
  }

  @override
  Future<void> addToAlbum(String albumId, List<String> workIds) => _graphql.run(
    GAddToPhotoAlbumReq(
      (b) => b.vars
        ..id = albumId
        ..workIds.replace(workIds),
    ),
  );

  @override
  Future<UploadStart> begin(UploadItem item) async {
    final source = item.source;
    try {
      final data = await _graphql.run(
        GBeginPhotoUploadReq(
          (b) => b.vars.input
            ..fileName = item.fileName
            ..sizeBytes = item.size
            ..sha256 = item.sha256
            ..deviceAssetId = source.deviceAssetId
            ..takenAt = source.takenAt?.toUtc()
            ..fidelity = fidelity
            ..locked = locked,
        ),
      );
      final start = data.beginPhotoUpload;
      final url = start.url;
      if (start.status == GPhotoUploadStatus.EXISTING || url == null) {
        final existing = start.existing;
        if (locked && existing != null && !existing.locked) {
          await moveIn?.call(existing.workId);
        }
        return UploadExisting(workId: existing?.workId);
      }
      return UploadSend(
        _tokens.absolute(url),
        resume: start.status == GPhotoUploadStatus.RESUME,
        restores: start.status == GPhotoUploadStatus.RESTORE,
      );
    } on ApiError catch (cause) {
      if (cause.codes.contains(quotaExceededCode)) {
        throw QuotaExceeded(cause.message);
      }
      rethrow;
    }
  }

  @override
  Future<int> offset(String url) => uploadOffset(url);
}

/// How much of the upload at [url] the server has sealed.
Future<int> uploadOffset(String url) async {
  final response = await http.head(Uri.parse(url));
  if (response.statusCode >= 300) {
    throw Exception('The server lost this upload (${response.statusCode}).');
  }
  return int.tryParse(response.headers['upload-offset'] ?? '') ?? 0;
}

/// Which of [checksums] the library keeps right now exactly as uploaded, and
/// how; asked just before the device deletes its own copies.
Future<Map<String, HeldOriginal>> originalsHeld(
  GraphqlService graphql,
  List<String> checksums,
) async {
  final held = <String, HeldOriginal>{};
  for (var start = 0; start < checksums.length; start += 1000) {
    final data = await graphql.run(
      GPhotoOriginalsHeldReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NoCache
          ..vars.checksums.replace(
            checksums.sublist(
              start,
              start + 1000 < checksums.length ? start + 1000 : checksums.length,
            ),
          ),
      ),
    );
    for (final original in data.photoOriginalsHeld) {
      held[original.checksum] = (
        optimized: original.fidelity == GPhotoFidelity.OPTIMIZED,
        discardAt: original.originalDiscardAt,
      );
    }
  }
  return held;
}
