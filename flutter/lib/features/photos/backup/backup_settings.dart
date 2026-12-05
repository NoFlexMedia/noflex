// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// How this device backs up a person's photos. Per account, as two people
/// sharing a phone keep separate libraries.
@immutable
class BackupSettings {
  const BackupSettings({
    this.enabled = false,
    this.albumIds = const {},
    this.wifiOnly = true,
    this.chargingOnly = false,
  });

  factory BackupSettings.fromJson(Map<String, dynamic> json) => BackupSettings(
    enabled: json['enabled'] == true,
    albumIds: {...?(json['albums'] as List?)?.cast<String>()},
    wifiOnly: json['wifiOnly'] != false,
    chargingOnly: json['chargingOnly'] == true,
  );

  final bool enabled;

  /// The albums to back up; empty is everything on the device.
  final Set<String> albumIds;
  final bool wifiOnly;
  final bool chargingOnly;

  BackupSettings copyWith({
    bool? enabled,
    Set<String>? albumIds,
    bool? wifiOnly,
    bool? chargingOnly,
  }) => BackupSettings(
    enabled: enabled ?? this.enabled,
    albumIds: albumIds ?? this.albumIds,
    wifiOnly: wifiOnly ?? this.wifiOnly,
    chargingOnly: chargingOnly ?? this.chargingOnly,
  );

  Map<String, dynamic> toJson() => {
    'enabled': enabled,
    'albums': albumIds.toList(),
    'wifiOnly': wifiOnly,
    'chargingOnly': chargingOnly,
  };

  static String _key(String accountId) => 'photos.backup.$accountId';

  static Future<BackupSettings> load(String accountId) async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.reload();
    final raw = prefs.getString(_key(accountId));
    if (raw == null) return const BackupSettings();
    try {
      return BackupSettings.fromJson(jsonDecode(raw) as Map<String, dynamic>);
    } on Object {
      return const BackupSettings();
    }
  }

  Future<void> save(String accountId) async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_key(accountId), jsonEncode(toJson()));
  }
}
