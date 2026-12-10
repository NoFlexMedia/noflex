// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:window_manager/window_manager.dart';

import 'app.dart';
import 'di.dart';
import 'features/downloads/background_sync.dart';
import 'features/downloads/downloads_service.dart';
import 'features/music/car/car_library.dart';
import 'features/photos/backup/backup_service.dart';
import 'features/photos/share_intake.dart';
import 'features/player/decoder_probe.dart';
import 'services/device_identity.dart';
import 'services/media_session.dart';
import 'services/licenses.dart';
import 'services/nav_service.dart';
import 'services/session.dart';
import 'services/tokens.dart';
import 'utils/stills/mpv_stills.dart';

/// The libmpv a Linux bundle carries (packages/noflex_libmpv_linux), by path:
/// media_kit would otherwise open the first `libmpv.so` the system has. Null
/// elsewhere, and on Linux builds that use the system's.
String? bundledLibmpv() {
  if (!Platform.isLinux) return null;
  final path =
      '${File(Platform.resolvedExecutable).parent.path}/lib/libmpv.so.2';
  return File(path).existsSync() ? path : null;
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  MediaKit.ensureInitialized(libmpv: bundledLibmpv());
  stillsLibmpv = bundledLibmpv();
  registerNativeLicenses();
  if (Platform.isLinux || Platform.isMacOS || Platform.isWindows) {
    await windowManager.ensureInitialized();
    await windowManager.setMinimumSize(const Size(360, 480));
  }
  configureDependencies();
  await getIt<TokenStore>().load();
  await getIt<DeviceIdentity>().load();
  await getIt<NavService>().load();
  try {
    await getIt<DownloadsService>().load();
  } catch (error) {
    // Streaming doesn't need any of this; a broken downloader mustn't stop the app.
    debugPrint('downloads unavailable: $error');
  }
  runApp(const NoFlexApp());
  getIt<PhotoBackupService>().start();
  startShareIntake();
  unawaited(getIt<SessionService>().start());
  if (Platform.isAndroid) {
    // Android Auto browses Music through the session, and can start the
    // app for it with nothing playing.
    AppMediaSession.library = CarLibrary();
    unawaited(AppMediaSession.start());
  }
  unawaited(cancelLegacySmartSync());
  // Measured while the user browses, so the first play doesn't wait on it.
  unawaited(getIt<DecoderProbeService>().ready());
}
