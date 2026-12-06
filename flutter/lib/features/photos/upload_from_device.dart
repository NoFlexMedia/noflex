// SPDX-License-Identifier: AGPL-3.0-only
//
// Uploading on purpose, from wherever the viewer starts it: the gallery on a
// phone, files on a computer. What's sent into an album joins it once it
// lands, which the queue sees to wherever the viewer is by then.

import 'package:file_picker/file_picker.dart';

import '../../di.dart';
import '../../services/toast_service.dart';
import 'backup/device_library.dart';
import 'backup/upload_queue.dart';
import 'device_picker.dart';
import 'photos_service.dart';

/// Choose photos and videos on this device and queue them, into [albumId]
/// (called [albumTitle]) when given.
Future<void> uploadFromDevice({String? albumId, String? albumTitle}) async {
  if (hasCameraRoll) {
    final picked = await pickDevicePhotos(
      title: albumTitle == null ? 'Upload' : 'Upload to $albumTitle',
      action: 'Upload',
    );
    if (picked == null || picked.isEmpty) return;
    await getIt<PhotosService>().uploadDevicePhotos(picked, albumId: albumId);
    return;
  }
  final picked = await FilePicker.pickFiles(
    // By extension: no MIME type names RAW formats.
    type: FileType.custom,
    allowedExtensions: photoExtensions.toList(),
    dialogTitle: albumTitle == null
        ? 'Upload photos and videos'
        : 'Upload to $albumTitle',
  );
  final paths = [
    for (final file in picked)
      if (file.path != null) file.path!,
  ];
  if (paths.isEmpty) return;
  final ignored = getIt<PhotosService>().uploadFiles(paths, albumId: albumId);
  final toasts = getIt<ToastService>();
  if (ignored == paths.length) {
    toasts.show(
      'None of those are photos or videos NoFlex reads.',
      kind: ToastKind.error,
    );
  } else if (ignored > 0) {
    toasts.show(
      'Left out $ignored ${ignored == 1 ? 'file that isn’t a photo or video' : 'files that aren’t photos or videos'}.',
    );
  }
}
