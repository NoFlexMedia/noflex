// SPDX-License-Identifier: AGPL-3.0-only
//
// Saving photos out of the library: into the phone's gallery one original
// at a time, or on a computer into Downloads, several together as one zip
// the server streams (`preparePhotoDownload`), as the web's `download.ts`.
// Each asks first what to leave out of the files (`askWhatToRemove`); the
// server strips it as they stream.

import 'dart:async';
import 'dart:io';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:photo_manager/photo_manager.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/photo_asset_detail.data.gql.dart';
import '../../graphql/queries/__generated__/photo_asset_detail.req.gql.dart';
import '../../graphql/queries/__generated__/prepare_photo_download.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';
import '../../widgets/nf_overlays.dart';
import 'backup/device_library.dart';
import 'download_privacy.dart';
import 'photo_details.dart';
import 'photo_models.dart';

/// Whether any of [photos] is someone else's, shared with the viewer.
bool _othersIn(Iterable<RemotePhoto> photos) {
  final me = getIt<SessionService>().viewer.value?.id;
  return photos.any((photo) => photo.ownerId.isNotEmpty && photo.ownerId != me);
}

String get _saveTitle => hasCameraRoll ? 'Save to phone' : 'Download';
String get _saveAction => hasCameraRoll ? 'Save' : 'Download';

/// Save [photos]: to the gallery on a phone, to Downloads on a computer,
/// where more than one go as a zip. [title] heads the download step, for
/// photos with a name of their own, as an album's.
Future<void> savePhotos(List<RemotePhoto> photos, {String? title}) async {
  if (photos.isEmpty) return;
  if (!hasCameraRoll && photos.length > 1) {
    await saveZip(
      workIds: [for (final photo in photos) photo.workId],
      othersIncluded: _othersIn(photos),
      title: title,
    );
    return;
  }
  final strip = await askWhatToRemove(
    kind: PhotoSaveKind.download,
    title:
        title ??
        (photos.length == 1 ? _saveTitle : 'Save ${photos.length} to phone'),
    action: _saveAction,
    othersIncluded: _othersIn(photos),
  );
  if (strip == null) return;
  final toasts = getIt<ToastService>();
  if (hasCameraRoll) {
    await toasts.attempt(() => _saveToGallery(photos, strip));
    return;
  }
  await toasts.attempt(() async {
    final (url, name) = await _originalOf(photos.single.workId);
    final path = await _download(strip.apply(url), name);
    toasts.show(
      'Saved to Downloads: ${p.basename(path)}',
      kind: ToastKind.success,
    );
  });
}

/// Save one file of a photo, [url] as [name]: the edited picture, a
/// trimmed video, a RAW. Into the gallery on a phone, Downloads on a
/// computer. [othersIncluded] says it's someone else's photo.
Future<void> saveFile(
  String url,
  String name, {
  bool video = false,
  bool othersIncluded = false,
}) async {
  final strip = await askWhatToRemove(
    kind: PhotoSaveKind.download,
    title: _saveTitle,
    action: _saveAction,
    othersIncluded: othersIncluded,
  );
  if (strip == null) return;
  url = strip.apply(url);
  await getIt<ToastService>().attempt(() async {
    final toasts = getIt<ToastService>();
    if (!hasCameraRoll) {
      final path = await _download(url, name);
      toasts.show(
        'Saved to Downloads: ${p.basename(path)}',
        kind: ToastKind.success,
      );
      return;
    }
    await _askToAdd();
    final temp = await getTemporaryDirectory();
    final path = await _download(url, name, into: temp);
    try {
      if (video) {
        await PhotoManager.editor.saveVideo(File(path), title: name);
      } else {
        await PhotoManager.editor.saveImageWithPath(path, title: name);
      }
    } finally {
      await File(path).delete().catchError((Object _) => File(path));
    }
    toasts.show('Saved to your phone', kind: ToastKind.success);
  });
}

/// Save the one shown in the viewer: an edited one asks whether to save
/// the edit or the original.
Future<void> saveFromViewer(RemotePhoto photo, PhotoDetail? detail) async {
  final edit = detail?.edit;
  final edited = edit?.editedUrl;
  final trimmed = edit?.trimmedUrl;
  if (detail == null || (edited == null && trimmed == null)) {
    return savePhotos([photo]);
  }
  final stem = p.withoutExtension(
    detail.fileName.isEmpty ? 'photo' : detail.fileName,
  );
  final choice = await pickOption<String>(
    title: hasCameraRoll ? 'Save to phone' : 'Download',
    options: [
      if (edited != null)
        const NfOption(
          'edited',
          'Edited',
          detail: 'As you see it here, full size',
          leading: Icon(PhosphorIconsRegular.slidersHorizontal, size: 20),
        ),
      if (trimmed != null)
        const NfOption(
          'trimmed',
          'Trimmed',
          detail: 'Only the part you kept',
          leading: Icon(PhosphorIconsRegular.scissors, size: 20),
        ),
      const NfOption(
        'original',
        'Original',
        detail: 'As it was taken',
        leading: Icon(PhosphorIconsRegular.image, size: 20),
      ),
    ],
  );
  final others = _othersIn([photo]);
  switch (choice) {
    case 'edited':
      await saveFile(edited!, '$stem-edited.jpg', othersIncluded: others);
    case 'trimmed':
      await saveFile(
        trimmed!,
        '$stem-trimmed.mp4',
        video: true,
        othersIncluded: others,
      );
    case 'original':
      await savePhotos([photo]);
  }
}

/// A zip of [workIds], or of a month (`YYYY-MM`) of the viewer's own
/// timeline, saved to Downloads. [othersIncluded] says some are someone
/// else's.
Future<void> saveZip({
  List<String>? workIds,
  String? month,
  bool othersIncluded = false,
  String? title,
}) async {
  final strip = await askWhatToRemove(
    kind: PhotoSaveKind.download,
    title:
        title ??
        (workIds == null
            ? 'Download this month'
            : 'Download ${workIds.length} as a zip'),
    action: 'Download',
    othersIncluded: othersIncluded,
  );
  if (strip == null) return;
  await _saveZip(strip, workIds: workIds, month: month);
}

/// The viewer's whole library as one zip laid out like Google Takeout,
/// which imports back here or anywhere that reads a Takeout, saved to
/// Downloads.
Future<void> exportLibrary() async {
  final strip = await askWhatToRemove(
    kind: PhotoSaveKind.export,
    title: 'Export your library',
    action: 'Export',
  );
  if (strip == null) return;
  await _saveZip(strip, library: true);
}

Future<void> _saveZip(
  PhotoStripChoice strip, {
  List<String>? workIds,
  String? month,
  bool library = false,
}) async {
  final toasts = getIt<ToastService>();
  await toasts.attempt(() async {
    final data = await getIt<GraphqlService>().run(
      GPreparePhotoDownloadReq((b) {
        if (workIds != null) b.vars.workIds.replace(workIds);
        b.vars
          ..month = month
          ..library = library
          ..strip = strip.strip;
      }),
    );
    final zip = data.preparePhotoDownload;
    toasts.show(
      'Saving ${zip.count} ${zip.count == 1 ? 'item' : 'items'} as a zip…',
    );
    final path = await _download(zip.url, zip.fileName);
    toasts.show(
      'Saved to Downloads: ${p.basename(path)}',
      kind: ToastKind.success,
    );
  });
}

Future<(String, String)> _originalOf(String workId) async {
  final data = await getIt<GraphqlService>().run(
    GPhotoAssetDetailReq(
      (b) => b
        ..fetchPolicy = FetchPolicy.NetworkOnly
        ..vars.id = workId,
    ),
  );
  final detail = data.photoAsset;
  if (detail == null) throw const _Gone();
  final name = detail.fileName.isEmpty ? 'photo' : detail.fileName;
  final original = detail.originalUrl;
  if (original != null) return (original, name);
  // After the grace period only the optimized copy is left, under its own
  // extension.
  final copy = optimizedCopyOf(detail);
  if (copy == null) throw const _Gone();
  return (copy.url, p.setExtension(name, copy.extension));
}

/// The AVIF or AV1 copy a photo keeps once its original is discarded.
({String url, String extension})? optimizedCopyOf(
  GPhotoAssetDetailData_photoAsset detail,
) {
  for (final file in detail.files) {
    if (file.role == GPhotoFileRole.PRIMARY &&
        file.origin == GPhotoFileOrigin.OPTIMIZED) {
      return (
        url: file.url,
        extension: file.mime.startsWith('video/') ? '.mp4' : '.avif',
      );
    }
  }
  return null;
}

/// Adding to the gallery is all that's needed: iOS can be asked for no
/// more, and Android needs no permission to add at all.
Future<void> _askToAdd() async {
  if (!Platform.isIOS) return;
  final state = await PhotoManager.requestPermissionExtend(
    requestOption: const PermissionRequestOption(
      iosAccessLevel: IosAccessLevel.addOnly,
    ),
  );
  if (!state.hasAccess) throw const _NoAccess();
}

Future<void> _saveToGallery(
  List<RemotePhoto> photos,
  PhotoStripChoice strip,
) async {
  await _askToAdd();
  final toasts = getIt<ToastService>();
  if (photos.length > 1) toasts.show('Saving ${photos.length} to your phone…');
  final temp = await getTemporaryDirectory();
  final folder = await Directory(p.join(temp.path, 'photo-saves'))
      .create(recursive: true);
  var saved = 0;
  for (final photo in photos) {
    final (url, name) = await _originalOf(photo.workId);
    final path = await _download(strip.apply(url), name, into: folder);
    try {
      if (photo.isVideo) {
        await PhotoManager.editor.saveVideo(File(path), title: name);
      } else {
        await PhotoManager.editor.saveImageWithPath(path, title: name);
      }
      saved++;
    } finally {
      await File(path).delete().catchError((Object _) => File(path));
    }
  }
  toasts.show(
    saved == 1 ? 'Saved to your phone' : 'Saved $saved to your phone',
    kind: ToastKind.success,
  );
}

/// Where a computer keeps what's downloaded: the desktop's own Downloads
/// folder, or one in the home folder where the desktop names none.
Future<Directory> downloadsFolder() async {
  try {
    final folder = await getDownloadsDirectory();
    if (folder != null) return folder;
  } on Exception {
    // No user folders configured; the home folder's will do.
  }
  final home =
      Platform.environment['HOME'] ?? Platform.environment['USERPROFILE'];
  if (home != null) {
    return Directory(p.join(home, 'Downloads')).create(recursive: true);
  }
  return getApplicationSupportDirectory();
}

/// Stream [url] into [into] (Downloads by default) as [name], numbering it
/// when that's taken. Returns where it went. A file the server sends as
/// something else (a RAW whose details can't be removed comes as a JPEG)
/// takes the extension it names.
Future<String> _download(String url, String name, {Directory? into}) async {
  final folder = into ?? await downloadsFolder();
  final client = HttpClient();
  try {
    final request = await client.getUrl(
      Uri.parse(getIt<TokenStore>().absolute(url)),
    );
    final response = await request.close();
    if (response.statusCode != HttpStatus.ok) {
      throw HttpException(
        'The server refused the download (${response.statusCode}).',
      );
    }
    final sent = sentExtension(response.headers.value('content-disposition'));
    if (sent != null && sent != p.extension(name).toLowerCase()) {
      name = p.setExtension(name, sent);
    }
    final path = _free(p.join(folder.path, p.basename(name)));
    final partial = File('$path.part');
    final sink = partial.openWrite();
    try {
      await response.pipe(sink);
    } catch (_) {
      await partial.delete().catchError((Object _) => partial);
      rethrow;
    }
    await partial.rename(path);
    return path;
  } finally {
    client.close();
  }
}

/// The extension a `Content-Disposition` names its file with, lowercased
/// with its dot, if it names one.
String? sentExtension(String? disposition) {
  if (disposition == null) return null;
  final match = RegExp(r'filename="([^"]+)"').firstMatch(disposition);
  final extension = p.extension(match?.group(1) ?? '').toLowerCase();
  return extension.isEmpty ? null : extension;
}

/// [path], or "name (2).ext" and on until one isn't taken.
String _free(String path) {
  if (!File(path).existsSync()) return path;
  final stem = p.withoutExtension(path);
  final ext = p.extension(path);
  for (var n = 2; ; n++) {
    final next = '$stem ($n)$ext';
    if (!File(next).existsSync()) return next;
  }
}

class _Gone implements Exception {
  const _Gone();
  @override
  String toString() => 'This photo isn’t here any more.';
}

class _NoAccess implements Exception {
  const _NoAccess();
  @override
  String toString() =>
      'NoFlex can’t add to your photos. Allow it in Settings, then try again.';
}
