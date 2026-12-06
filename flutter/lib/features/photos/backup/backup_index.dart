// SPDX-License-Identifier: AGPL-3.0-only
//
// What this device knows of its own photos against the library: each
// device asset's checksum, as of when it was last changed, and whether the
// library has it. A JSON file per account, like the offline manifest, so a
// phone's camera roll is hashed once rather than on every pass.

import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as p;

@immutable
class BackupEntry {
  const BackupEntry({
    required this.modifiedMs,
    this.sha256,
    this.size = 0,
    this.fileName = '',
    this.backedUp = false,
  });

  factory BackupEntry.fromJson(Map<String, dynamic> json) => BackupEntry(
    modifiedMs: json['m'] as int? ?? 0,
    sha256: json['s'] as String?,
    size: json['z'] as int? ?? 0,
    fileName: json['n'] as String? ?? '',
    backedUp: json['b'] == true,
  );

  /// When the device last changed it; an edit makes it a new file to send.
  final int modifiedMs;
  final String? sha256;
  final int size;
  final String fileName;

  /// The library had these bytes ([sha256]) when last asked, sent from here
  /// or found there. Freeing up space asks again before deleting anything.
  final bool backedUp;

  BackupEntry copyWith({bool? backedUp}) => BackupEntry(
    modifiedMs: modifiedMs,
    sha256: sha256,
    size: size,
    fileName: fileName,
    backedUp: backedUp ?? this.backedUp,
  );

  Map<String, dynamic> toJson() => {
    'm': modifiedMs,
    if (sha256 != null) 's': sha256,
    if (size > 0) 'z': size,
    if (fileName.isNotEmpty) 'n': fileName,
    if (backedUp) 'b': true,
  };
}

/// What a device asset needs, from what the index says of it.
enum BackupNeed {
  /// The library has it as it is now.
  none,

  /// Its checksum is known; ask the library, then send it.
  send,

  /// New, or changed since it was hashed.
  hash,
}

BackupNeed backupNeedOf(BackupEntry? entry, {required int modifiedMs}) {
  if (entry == null || entry.modifiedMs != modifiedMs) return BackupNeed.hash;
  if (entry.backedUp) return BackupNeed.none;
  return entry.sha256 == null ? BackupNeed.hash : BackupNeed.send;
}

class BackupIndex {
  BackupIndex(this.file);

  /// The index for [accountId] under [support], the app's support folder.
  factory BackupIndex.forAccount(String support, String accountId) =>
      BackupIndex(File(p.join(support, 'photos', accountId, 'backup.json')));

  final File file;
  var entries = <String, BackupEntry>{};

  Future<void> load() async {
    try {
      final json =
          jsonDecode(await file.readAsString()) as Map<String, dynamic>;
      final assets = json['assets'] as Map<String, dynamic>? ?? const {};
      entries = {
        for (final MapEntry(:key, :value) in assets.entries)
          key: BackupEntry.fromJson((value as Map).cast<String, dynamic>()),
      };
    } on Object {
      // Missing or unreadable: everything is hashed again, which is slow,
      // never wrong.
      entries = {};
    }
  }

  Future<void> save() async {
    await file.parent.create(recursive: true);
    final temp = File('${file.path}.tmp');
    await temp.writeAsString(
      jsonEncode({
        'assets': {
          for (final MapEntry(:key, :value) in entries.entries)
            key: value.toJson(),
        },
      }),
    );
    await temp.rename(file.path);
  }

  void hashed(
    String id, {
    required int modifiedMs,
    required String sha256,
    required int size,
    required String fileName,
  }) {
    entries[id] = BackupEntry(
      modifiedMs: modifiedMs,
      sha256: sha256,
      size: size,
      fileName: fileName,
    );
  }

  /// The library had [id]'s bytes, by their checksum, when last asked. Only
  /// a hashed entry can be: a device id matching says nothing of which
  /// revision of the file, or even which phone, the library's copy came from.
  void markBackedUp(String id) {
    final entry = entries[id];
    if (entry?.sha256 == null) return;
    entries[id] = entry!.copyWith(backedUp: true);
  }

  /// Forget what the device no longer has.
  void keepOnly(Set<String> ids) =>
      entries.removeWhere((id, _) => !ids.contains(id));
}
