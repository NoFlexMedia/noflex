// SPDX-License-Identifier: AGPL-3.0-only
//
// Recently streamed music, kept to play again without the network: the
// bytes a track's session copied to the device as it played, adopted here
// once whole, with what's needed to play them as they played (delivery,
// loudness). Least recently played goes first once the listener's budget
// (Settings → Playback → Music) is passed. One folder per account, as
// downloads are.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as p;

import '../../../graphql/__generated__/schema.schema.gql.dart';
import 'music_manifest.dart';

class CacheEntry {
  const CacheEntry({
    required this.trackId,
    required this.quality,
    required this.file,
    required this.bytes,
    required this.lastUsed,
    required this.stored,
  });

  factory CacheEntry.fromJson(Map<String, dynamic> json) => CacheEntry(
    trackId: json['track'] as String,
    quality: json['quality'] as String,
    file: json['file'] as String,
    bytes: json['bytes'] as int,
    lastUsed: DateTime.parse(json['used'] as String),
    stored: StoredTrack.fromJson(
      (json['stored'] as Map).cast<String, dynamic>(),
    ),
  );

  final String trackId;

  /// The tier it was streamed at, by `GAudioQuality` name.
  final String quality;

  /// Its name in the cache's folder.
  final String file;
  final int bytes;
  final DateTime lastUsed;
  final StoredTrack stored;

  CacheEntry used(DateTime at) => CacheEntry(
    trackId: trackId,
    quality: quality,
    file: file,
    bytes: bytes,
    lastUsed: at,
    stored: stored,
  );

  Map<String, dynamic> toJson() => {
    'track': trackId,
    'quality': quality,
    'file': file,
    'bytes': bytes,
    'used': lastUsed.toIso8601String(),
    'stored': stored.toJson(),
  };
}

/// Which of [entries] go to bring them within [budgetBytes]: the least
/// recently used first, never one in [keep] (playing or about to).
List<CacheEntry> overBudget(
  List<CacheEntry> entries,
  int budgetBytes, {
  Set<String> keep = const {},
}) {
  var total = entries.fold<int>(0, (sum, entry) => sum + entry.bytes);
  if (total <= budgetBytes) return const [];
  final oldest = [...entries]..sort((a, b) => a.lastUsed.compareTo(b.lastUsed));
  final out = <CacheEntry>[];
  for (final entry in oldest) {
    if (total <= budgetBytes) break;
    if (keep.contains(entry.trackId)) continue;
    out.add(entry);
    total -= entry.bytes;
  }
  return out;
}

/// The tiers, best first: a better copy than asked for plays just as well.
const _tiers = ['ORIGINAL', 'HIGH', 'MEDIUM', 'LOW', 'MINIMUM'];

/// Whether a copy at [have] serves a request for [want].
bool servesQuality(String have, String want) {
  final a = _tiers.indexOf(have);
  final b = _tiers.indexOf(want);
  return a >= 0 && b >= 0 && a <= b;
}

class MusicCache {
  MusicCache(this.directory, {DateTime Function()? clock})
    : _clock = clock ?? DateTime.now;

  final Directory directory;
  final DateTime Function() _clock;
  var _entries = <String, CacheEntry>{};
  var _loaded = false;
  Future<void> _lastSave = Future.value();

  File get _index => File(p.join(directory.path, 'index.json'));

  List<CacheEntry> get entries => [..._entries.values];

  /// Done once the index is written.
  Future<void> get saved => _lastSave;
  int get bytes => _entries.values.fold(0, (sum, e) => sum + e.bytes);

  Future<void> load() async {
    if (_loaded) return;
    _loaded = true;
    try {
      if (!_index.existsSync()) return;
      final json = jsonDecode(await _index.readAsString());
      if (json is! List) return;
      _entries = {
        for (final row in json)
          if (CacheEntry.fromJson((row as Map).cast<String, dynamic>())
              case final entry
              when File(p.join(directory.path, entry.file)).existsSync())
            entry.trackId: entry,
      };
    } on Object catch (error) {
      debugPrint('music cache: $error');
    }
  }

  /// [trackId]'s copy, at [quality] or better, as a file to play; using it
  /// makes it the last to go.
  String? lookup(String trackId, GAudioQuality quality) {
    final entry = _entries[trackId];
    if (entry == null || !servesQuality(entry.quality, quality.name)) {
      return null;
    }
    final path = p.join(directory.path, entry.file);
    if (!File(path).existsSync()) {
      _entries.remove(trackId);
      return null;
    }
    _entries[trackId] = entry.used(_clock());
    _save();
    return path;
  }

  StoredTrack? storedFor(String trackId) => _entries[trackId]?.stored;

  /// Takes the whole copy at [path] (moving it), then lets go of the least
  /// recently played past [budgetBytes].
  Future<void> adopt(
    String path,
    StoredTrack stored, {
    required int budgetBytes,
    Set<String> keep = const {},
  }) async {
    await load();
    if (budgetBytes <= 0) return;
    try {
      await directory.create(recursive: true);
      final name =
          '${stored.id.replaceAll(RegExp('[^A-Za-z0-9_-]'), '_')}'
          '-${stored.quality.toLowerCase()}';
      final target = p.join(directory.path, name);
      final had = _entries[stored.id];
      if (had != null && had.file != name) {
        unawaited(_delete(had.file));
      }
      await File(path).rename(target);
      _entries[stored.id] = CacheEntry(
        trackId: stored.id,
        quality: stored.quality,
        file: name,
        bytes: await File(target).length(),
        lastUsed: _clock(),
        stored: stored,
      );
      await trim(budgetBytes, keep: keep);
    } on Object catch (error) {
      debugPrint('music cache: keeping ${stored.track.title}: $error');
    }
  }

  /// Lets go of the least recently played past [budgetBytes].
  Future<void> trim(int budgetBytes, {Set<String> keep = const {}}) async {
    await load();
    final going = overBudget(entries, budgetBytes, keep: keep);
    for (final entry in going) {
      _entries.remove(entry.trackId);
      await _delete(entry.file);
    }
    _save();
  }

  Future<void> clear() => trim(0);

  Future<void> _delete(String file) async {
    try {
      await File(p.join(directory.path, file)).delete();
    } on FileSystemException {
      // Already gone.
    }
  }

  void _save() {
    _lastSave = _lastSave.catchError((Object _) {}).then((_) async {
      try {
        await directory.create(recursive: true);
        final temp = File('${_index.path}.tmp');
        await temp.writeAsString(
          jsonEncode([for (final entry in _entries.values) entry.toJson()]),
        );
        await temp.rename(_index.path);
      } on Object catch (error) {
        debugPrint('music cache index: $error');
      }
    });
  }
}
