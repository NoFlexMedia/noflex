// SPDX-License-Identifier: AGPL-3.0-only
//
// A photo's details as the viewer, its info, its editor and its likes need
// them: read once each while the viewer is open, and kept current by what's
// done to the photo there, so every part shows the same thing.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/photo_asset_detail.data.gql.dart';
import '../../graphql/queries/__generated__/photo_asset_detail.req.gql.dart';
import '../../graphql/queries/__generated__/photo_library_events.req.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';

typedef PhotoDetail = GPhotoAssetDetailData_photoAsset;

class PhotoDetails {
  final _shown = <String, Signal<PhotoDetail?>>{};
  final _failed = <String, Signal<bool>>{};
  final _reading = <String, Future<PhotoDetail?>>{};
  final _following = <String, void Function()>{};

  /// [workId]'s details, null until they're read.
  ReadonlySignal<PhotoDetail?> of(String workId) {
    final shown = _shown[workId] ??= signal(null);
    if (shown.peek() == null && !_reading.containsKey(workId)) {
      unawaited(read(workId));
    }
    return shown;
  }

  /// Whether reading [workId] failed: it's gone, or the server is.
  ReadonlySignal<bool> failed(String workId) =>
      _failed[workId] ??= signal(false);

  /// Read [workId] again, and what it says from now on.
  Future<PhotoDetail?> read(String workId) =>
      _reading[workId] ??= getIt<GraphqlService>()
          .run(
            GPhotoAssetDetailReq(
              (b) => b
                ..fetchPolicy = FetchPolicy.NetworkOnly
                ..vars.id = workId,
            ),
          )
          .then((data) {
            final detail = data.photoAsset;
            batch(() {
              if (detail != null) put(detail);
              (_failed[workId] ??= signal(false)).value = detail == null;
            });
            return detail;
          })
          .catchError((Object _) {
            (_failed[workId] ??= signal(false)).value =
                _shown[workId]?.peek() == null;
            return _shown[workId]?.peek();
          })
          // A block, not an arrow: whenComplete waits on a future its
          // callback returns, and remove returns this very one.
          .whenComplete(() {
            _reading.remove(workId);
          });

  void put(PhotoDetail detail) =>
      (_shown[detail.workId] ??= signal(null)).value = detail;

  /// Change what's shown of [workId], as a mutation's answer says.
  void update(
    String workId,
    void Function(GPhotoAssetDetailData_photoAssetBuilder b) change,
  ) {
    final shown = _shown[workId];
    final current = shown?.peek();
    if (shown == null || current == null) return;
    shown.value = current.rebuild(change);
  }

  /// An edit's picture is made just after it's saved: listen to
  /// `photoLibraryEvents` (falling back to polling while the socket is down)
  /// until it's made, then [done].
  void follow(String workId, {void Function(PhotoDetail detail)? done}) {
    _following.remove(workId)?.call();
    final initial = _shown[workId]?.peek();
    if (initial != null && initial.edit?.state != GPhotoEditState.PENDING) {
      return;
    }
    if (!getIt.isRegistered<GraphqlService>()) return;

    Future<void> check() async {
      final detail = await read(workId);
      if (detail?.edit?.state != GPhotoEditState.PENDING) {
        _following.remove(workId)?.call();
        if (detail != null) done?.call(detail);
      }
    }

    var tries = 0;
    _following[workId] = followSubscription(
      getIt<GraphqlService>(),
      GPhotoLibraryEventsReq(),
      onData: (data) {
        final ev = data.photoLibraryEvents;
        if (ev.workId == workId &&
            ev.kind == GPhotoLibraryUpdateKind.EDIT_SETTLED) {
          unawaited(check());
        }
      },
      fallBack: () {
        tries++;
        if (tries >= 30) {
          _following.remove(workId)?.call();
          return;
        }
        unawaited(check());
      },
      every: const Duration(milliseconds: 900),
    );
  }

  /// Signed URLs last a while; details from an earlier visit may not.
  void clear() {
    for (final stop in _following.values) {
      stop();
    }
    _following.clear();
    _shown.clear();
    _failed.clear();
    _reading.clear();
  }
}

/// The details the viewer open now reads from.
final photoDetails = PhotoDetails();
