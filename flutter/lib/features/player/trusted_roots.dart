// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:io';

import 'package:path_provider/path_provider.dart';

/// The certificates libmpv trusts for HTTPS, as a PEM file for mpv's
/// `tls-ca-file`, or null where it finds them by itself.
///
/// mpv verifies certificates since 0.42, and on Android and Linux its FFmpeg
/// does that with OpenSSL, which reads roots from one place: on Android there's
/// nothing there, so every https stream failed to open ("certificate verify
/// failed"), and Linux distributions keep theirs in different places. Apple
/// platforms and Windows use the system's own TLS, which knows its roots.
///
/// Android's roots are files an app can read, one PEM certificate each, in the
/// Conscrypt module that updates them (Android 14 and later) or the system
/// image; they're joined into one file once per launch. Certificates a user
/// installed aren't readable, so a server behind a private CA needs a public
/// certificate to be played.
Future<String?> trustedRoots() => _roots ??= _find();

Future<String?>? _roots;

const _androidRoots = [
  '/apex/com.android.conscrypt/cacerts',
  '/system/etc/security/cacerts',
];

const _linuxBundles = [
  '/etc/ssl/certs/ca-certificates.crt', // Debian, Ubuntu, Arch, NixOS
  '/etc/pki/tls/certs/ca-bundle.crt', // Fedora, RHEL
  '/etc/ssl/ca-bundle.pem', // openSUSE
  '/etc/ssl/cert.pem', // Alpine
];

Future<String?> _find() async {
  try {
    if (Platform.isAndroid) return await _joinAndroidRoots();
    if (Platform.isLinux) {
      for (final path in _linuxBundles) {
        if (await File(path).exists()) return path;
      }
    }
  } on FileSystemException {
    // Leave mpv to its default, as before.
  }
  return null;
}

Future<String?> _joinAndroidRoots() async {
  for (final path in _androidRoots) {
    final dir = Directory(path);
    if (!await dir.exists()) continue;
    final pem = StringBuffer();
    await for (final entry in dir.list()) {
      if (entry is File) pem.writeln(await entry.readAsString());
    }
    if (pem.isEmpty) continue;
    final out = File(
      '${(await getApplicationSupportDirectory()).path}/trusted-roots.pem',
    );
    await out.writeAsString(pem.toString(), flush: true);
    return out.path;
  }
  return null;
}
