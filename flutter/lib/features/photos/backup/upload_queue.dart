// SPDX-License-Identifier: AGPL-3.0-only
//
// Sending photos and videos to the viewer's library, as the web does
// (`web/src/lib/photos/upload.svelte.ts`): each file is hashed off the main
// isolate, the library is asked in batches which of those it already has,
// and the rest go up a few at a time: begin, then one `PUT` of the whole file
// to the signed URL. A `PUT` cut short carries on from where `HEAD` says the
// server stopped. Over quota stops the queue until it's retried.
//
// The server, the transfer and the hashing are seams, so the same queue
// sends a phone's backup, files picked on a desktop and files shared from
// other apps, and the tests drive it with fakes.

import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as p;
import 'package:signals_flutter/signals_flutter.dart';

/// What the server reads, by extension (`noflex-photos`' `formats`).
const photoExtensions = {
  'jpg', 'jpeg', 'jpe', 'heic', 'heif', 'hif', 'avif', 'png', 'webp', 'gif', //
  'jxl', 'tif', 'tiff', 'dng', 'arw', 'cr2', 'cr3', 'nef', 'nrw', 'orf', 'raf',
  'rw2', 'pef', 'srw', 'mp4', 'm4v', 'mov', 'qt', '3gp', '3gpp', 'mkv', 'webm',
  'avi', 'mts', 'm2ts',
};

bool readablePhotoName(String name) {
  final dot = name.lastIndexOf('.');
  return dot >= 0 &&
      photoExtensions.contains(name.substring(dot + 1).toLowerCase());
}

const quotaExceededCode = 'PHOTO_QUOTA_EXCEEDED';

/// One file to send.
@immutable
class UploadSource {
  const UploadSource({
    required this.key,
    required this.fileName,
    required this.size,
    required this.resolve,
    this.deviceAssetId,
    this.takenAt,
    this.sha256,
  });

  /// Unique in the queue: the device's asset id, or the file's path.
  final String key;

  /// Empty, or 0, until the file is read: a phone's library may not know
  /// either before fetching it.
  final String fileName;
  final int size;

  /// A local path to read it from, fetching it first if it lives in the
  /// cloud; null when it can't be had.
  final Future<String?> Function() resolve;
  final String? deviceAssetId;

  /// When the device says it was taken.
  final DateTime? takenAt;

  /// Known already, from an earlier hash of the same file.
  final String? sha256;
}

enum UploadStatus { hashing, checking, waiting, sending, done, skipped, failed }

@immutable
class UploadItem {
  UploadItem({
    required this.id,
    required this.source,
    required this.status,
    this.sha256,
    this.sent = 0,
    this.error,
    this.restores = false,
    String? fileName,
    int? size,
  }) : fileName = fileName ?? source.fileName,
       size = size ?? source.size;

  final int id;
  final UploadSource source;
  final UploadStatus status;
  final String? sha256;
  final String fileName;
  final int size;

  /// Bytes the server has.
  final int sent;
  final String? error;

  /// It brings back an original the library had let go of.
  final bool restores;

  bool get active =>
      status == UploadStatus.hashing ||
      status == UploadStatus.checking ||
      status == UploadStatus.waiting ||
      status == UploadStatus.sending;

  UploadItem copyWith({
    UploadStatus? status,
    String? sha256,
    int? sent,
    String? error,
    bool clearError = false,
    bool? restores,
    String? fileName,
    int? size,
  }) => UploadItem(
    id: id,
    source: source,
    status: status ?? this.status,
    sha256: sha256 ?? this.sha256,
    sent: sent ?? this.sent,
    error: clearError ? null : error ?? this.error,
    restores: restores ?? this.restores,
    fileName: fileName ?? this.fileName,
    size: size ?? this.size,
  );
}

/// What `beginPhotoUpload` answered.
sealed class UploadStart {
  const UploadStart();
}

/// The library has it already.
class UploadExisting extends UploadStart {
  const UploadExisting();
}

/// Send it to [url], carrying on from where the server stopped if [resume].
/// One that [restores] brings back a discarded original, sent whole.
class UploadSend extends UploadStart {
  const UploadSend(this.url, {this.resume = false, this.restores = false});
  final String url;
  final bool resume;
  final bool restores;
}

/// The library is full: nothing more goes up until there's room.
class QuotaExceeded implements Exception {
  const QuotaExceeded(this.message);
  final String message;
  @override
  String toString() => message;
}

abstract interface class PhotoUploadApi {
  /// Which of [checksums] the library already has.
  Future<Set<String>> checksumsPresent(List<String> checksums);

  /// Throws [QuotaExceeded] when the library has no room for it.
  Future<UploadStart> begin(UploadItem item);

  /// How much of the upload at [url] the server has.
  Future<int> offset(String url);
}

enum SendOutcome {
  /// The server has all of it.
  landed,

  /// It stopped short; ask the server where.
  stoppedShort,

  /// The library had it already.
  alreadyHas,

  /// Not a kind of photo or video the server reads.
  unreadable,

  /// Refused for some other reason.
  refused,
}

@immutable
class SendResult {
  const SendResult(this.outcome, {this.message});
  final SendOutcome outcome;
  final String? message;
}

/// Carries a file's bytes to a signed URL.
abstract interface class UploadTransport {
  /// How many go at once.
  int get concurrency;

  /// `PUT` [path] to [url] from [offset] (with `Content-Range` past zero).
  Future<SendResult> send({
    required String key,
    required String url,
    required String path,
    required int size,
    required int offset,
    required void Function(int sent) onProgress,
  });
}

typedef Hasher = Future<String> Function(String path);

/// How many checksums go in one `photoChecksumsPresent`.
const checkBatch = 500;

/// Tries at carrying on after a dropped connection.
const _resumeAttempts = 5;

class UploadQueue {
  UploadQueue({
    required this.api,
    required this.transport,
    required this.hasher,
    this.onHashed,
    this.onFinished,
  }) {
    _stopPause = effect(() {
      if (!paused.value) untracked(_pump);
    });
  }

  final PhotoUploadApi api;
  final UploadTransport transport;
  final Hasher hasher;

  /// A file's checksum is known, with its name and size.
  final void Function(UploadItem item)? onHashed;

  /// The library has it now, sent or found ([status] `done` or `skipped`).
  final void Function(UploadSource source, UploadStatus status)? onFinished;

  final items = signal<List<UploadItem>>(const []);

  /// Why sending stopped for everything (the quota), until [retry].
  final halted = signal<String?>(null);

  /// Held by whoever runs the queue, for Wi-Fi or charging; nothing new
  /// starts while it's set.
  final paused = signal(false);

  late final busy = computed(() => items.value.any((item) => item.active));

  var _nextId = 1;
  final _hashQueue = <int>[];
  final _checkQueue = <int>[];
  bool _hashing = false;
  int _sending = 0;

  /// Its owner let it go (signed out, or switched profile): what's still in
  /// flight stops at its next step, before reaching the server again or
  /// reporting back.
  bool _disposed = false;

  late final void Function() _stopPause;

  UploadItem? _item(int id) {
    for (final item in items.value) {
      if (item.id == id) return item;
    }
    return null;
  }

  void _set(int id, UploadItem Function(UploadItem item) change) {
    items.value = [
      for (final item in items.value) item.id == id ? change(item) : item,
    ];
  }

  /// Queue [sources], leaving out any already queued and still going.
  /// Returns how many were added.
  int add(Iterable<UploadSource> sources) {
    if (_disposed) return 0;
    final queued = {
      for (final item in items.value)
        if (item.active || item.status == UploadStatus.done) item.source.key,
    };
    final added = <UploadItem>[];
    for (final source in sources) {
      if (!queued.add(source.key)) continue;
      final known = source.sha256;
      added.add(
        UploadItem(
          id: _nextId++,
          source: source,
          status: known == null ? UploadStatus.hashing : UploadStatus.checking,
          sha256: known,
        ),
      );
    }
    if (added.isEmpty) return 0;
    batch(() {
      halted.value = null;
      // What finished before a new batch isn't news any more.
      items.value = [
        ...items.value.where(
          (item) => item.active || item.status == UploadStatus.failed,
        ),
        ...added,
      ];
    });
    for (final item in added) {
      if (item.status == UploadStatus.hashing) {
        _hashQueue.add(item.id);
      } else {
        _checkQueue.add(item.id);
      }
    }
    unawaited(_hashNext());
    return added.length;
  }

  /// Drop what's waiting whose key isn't in [keys], as when backup no longer
  /// covers an album. What's being sent carries on.
  void retain(Set<String> keys) {
    final kept = [
      for (final item in items.value)
        if (!item.active ||
            item.status == UploadStatus.sending ||
            keys.contains(item.source.key))
          item,
    ];
    if (kept.length != items.value.length) items.value = kept;
  }

  /// Stop everything not yet sent. What's half sent resumes if added again.
  void cancel() {
    _hashQueue.clear();
    _checkQueue.clear();
    items.value = [
      for (final item in items.value)
        item.active && item.status != UploadStatus.sending
            ? item.copyWith(status: UploadStatus.failed, error: 'Cancelled')
            : item,
    ];
  }

  /// Forget the finished ones.
  void clear() {
    batch(() {
      items.value = [
        for (final item in items.value)
          if (item.active) item,
      ];
      if (items.value.isEmpty) halted.value = null;
    });
  }

  /// Send the failed ones again, and carry on after the quota stopped it.
  void retry() {
    final again = <UploadItem>[];
    for (final item in items.value) {
      if (item.status != UploadStatus.failed) continue;
      again.add(
        item.copyWith(
          status: item.sha256 == null
              ? UploadStatus.hashing
              : UploadStatus.waiting,
          clearError: true,
        ),
      );
    }
    batch(() {
      halted.value = null;
      items.value = [
        for (final item in items.value)
          again.firstWhere((next) => next.id == item.id, orElse: () => item),
      ];
    });
    for (final item in again) {
      if (item.status == UploadStatus.hashing) _hashQueue.add(item.id);
    }
    unawaited(_hashNext());
    _pump();
  }

  Future<void> _hashNext() async {
    if (_hashing) return;
    _hashing = true;
    try {
      while (_hashQueue.isNotEmpty && !_disposed) {
        final id = _hashQueue.removeAt(0);
        final item = _item(id);
        if (item == null || item.status != UploadStatus.hashing) continue;
        String? sha256;
        String? failure;
        var fileName = item.fileName;
        var size = item.size;
        try {
          final path = await item.source.resolve();
          if (path == null) {
            failure = 'Couldn’t read it from this device.';
          } else {
            size = await File(path).length();
            if (fileName.isEmpty) fileName = p.basename(path);
            sha256 = await hasher(path);
          }
        } on Object catch (cause) {
          failure = 'Couldn’t read the file: $cause';
        }
        if (_disposed || _item(id)?.status != UploadStatus.hashing) continue;
        if (sha256 == null) {
          _set(
            id,
            (item) =>
                item.copyWith(status: UploadStatus.failed, error: failure),
          );
          continue;
        }
        _set(
          id,
          (item) => item.copyWith(
            status: UploadStatus.checking,
            sha256: sha256,
            fileName: fileName,
            size: size,
          ),
        );
        onHashed?.call(_item(id)!);
        _checkQueue.add(id);
        // Ask in batches, but don't hold the first files back behind a big
        // folder.
        if (_checkQueue.length >= checkBatch ||
            _hashQueue.isEmpty ||
            _sending < transport.concurrency) {
          await _check();
        }
      }
      await _check();
    } finally {
      _hashing = false;
    }
  }

  /// Leave out what the library already has, then send the rest.
  Future<void> _check() async {
    while (_checkQueue.isNotEmpty && !_disposed) {
      final take = _checkQueue.length < checkBatch
          ? _checkQueue.length
          : checkBatch;
      final ids = _checkQueue.sublist(0, take);
      _checkQueue.removeRange(0, take);
      final batchItems = [for (final id in ids) ?_item(id)];
      var present = <String>{};
      try {
        present = await api.checksumsPresent([
          for (final sum in {for (final item in batchItems) item.sha256!}) sum,
        ]);
      } on Object {
        // Beginning each one finds the ones it has anyway.
      }
      if (_disposed) return;
      decideAfterCheck(ids, present);
    }
    _pump();
  }

  /// What a batch's answer means for each: the library has it, or it waits
  /// to be sent. The same file twice in one go goes up once.
  @visibleForTesting
  void decideAfterCheck(List<int> ids, Set<String> present) {
    final queued = {
      for (final item in items.value)
        if (item.sha256 != null &&
            (item.status == UploadStatus.waiting ||
                item.status == UploadStatus.sending ||
                item.status == UploadStatus.done))
          item.sha256!,
    };
    final skipped = <UploadSource>[];
    final next = {for (final item in items.value) item.id: item};
    for (final id in ids) {
      final item = next[id];
      if (item == null || item.status != UploadStatus.checking) continue;
      final sum = item.sha256!;
      final have = present.contains(sum);
      final twice = queued.contains(sum);
      next[id] = item.copyWith(
        status: have || twice ? UploadStatus.skipped : UploadStatus.waiting,
      );
      if (have) skipped.add(item.source);
      queued.add(sum);
    }
    items.value = [for (final item in items.value) next[item.id]!];
    for (final source in skipped) {
      onFinished?.call(source, UploadStatus.skipped);
    }
  }

  void _pump() {
    if (_disposed || halted.value != null || paused.value) return;
    while (_sending < transport.concurrency) {
      UploadItem? next;
      for (final item in items.value) {
        if (item.status == UploadStatus.waiting) {
          next = item;
          break;
        }
      }
      if (next == null) return;
      final id = next.id;
      _set(id, (item) => item.copyWith(status: UploadStatus.sending));
      _sending++;
      unawaited(
        _send(id).whenComplete(() {
          _sending--;
          _pump();
        }),
      );
    }
  }

  Future<void> _send(int id) async {
    final item = _item(id)!;
    final UploadStart start;
    try {
      start = await api.begin(item);
      if (_disposed) return;
    } on QuotaExceeded catch (cause) {
      batch(() {
        halted.value = cause.message;
        _set(id, (item) => item.copyWith(status: UploadStatus.waiting));
      });
      return;
    } on Object catch (cause) {
      _fail(id, '$cause');
      return;
    }
    if (_item(id)?.status != UploadStatus.sending) return;
    switch (start) {
      case UploadExisting():
        _finish(id, UploadStatus.skipped);
      case UploadSend(:final url, :final resume, :final restores):
        if (restores) _set(id, (item) => item.copyWith(restores: true));
        await _carry(id, url, resume: resume);
    }
  }

  Future<void> _carry(int id, String url, {required bool resume}) async {
    final item = _item(id)!;
    final source = item.source;
    try {
      final path = await source.resolve();
      if (path == null) {
        _fail(id, 'Couldn’t read it from this device.');
        return;
      }
      var offset = resume ? await api.offset(url) : 0;
      // A connection that drops mid-file picks up where the server stopped,
      // a few times over.
      for (var attempt = 0; ; attempt++) {
        if (_disposed) return;
        final result = await transport.send(
          key: source.key,
          url: url,
          path: path,
          size: item.size,
          offset: offset,
          onProgress: (sent) => _set(id, (item) => item.copyWith(sent: sent)),
        );
        if (_disposed) return;
        switch (result.outcome) {
          case SendOutcome.landed:
            _finish(id, UploadStatus.done);
            return;
          case SendOutcome.alreadyHas:
            _finish(id, UploadStatus.skipped);
            return;
          case SendOutcome.unreadable:
            _fail(id, 'Not a photo or video NoFlex reads.');
            return;
          case SendOutcome.refused:
            _fail(id, result.message ?? 'The server refused it.');
            return;
          case SendOutcome.stoppedShort:
            if (attempt >= _resumeAttempts - 1 ||
                _item(id)?.status != UploadStatus.sending) {
              _fail(id, result.message ?? 'The upload stopped short.');
              return;
            }
            offset = await api.offset(url);
        }
      }
    } on Object catch (cause) {
      if (_item(id)?.status == UploadStatus.sending) _fail(id, '$cause');
    }
  }

  void _finish(int id, UploadStatus status) {
    final item = _item(id);
    if (item == null || _disposed) return;
    _set(id, (item) => item.copyWith(status: status, sent: item.size));
    onFinished?.call(item.source, status);
  }

  void _fail(int id, String error) => _set(
    id,
    (item) => item.copyWith(status: UploadStatus.failed, error: error),
  );

  void dispose() {
    _disposed = true;
    _hashQueue.clear();
    _checkQueue.clear();
    _stopPause();
  }
}

/// Progress across the queue, for a status line.
@immutable
class UploadSummary {
  const UploadSummary({
    this.done = 0,
    this.skipped = 0,
    this.failed = 0,
    this.total = 0,
    this.bytes = 0,
    this.sentBytes = 0,
    this.restored = 0,
  });

  factory UploadSummary.of(List<UploadItem> items) {
    var done = 0, skipped = 0, failed = 0, bytes = 0, sent = 0, restored = 0;
    for (final item in items) {
      if (item.restores && item.status == UploadStatus.done) restored++;
      switch (item.status) {
        case UploadStatus.done:
          done++;
        case UploadStatus.skipped:
          skipped++;
        case UploadStatus.failed:
          failed++;
        default:
          break;
      }
      if (item.status != UploadStatus.skipped &&
          item.status != UploadStatus.failed) {
        bytes += item.size;
        sent += item.status == UploadStatus.done ? item.size : item.sent;
      }
    }
    return UploadSummary(
      done: done,
      skipped: skipped,
      failed: failed,
      total: items.length,
      bytes: bytes,
      sentBytes: sent,
      restored: restored,
    );
  }

  final int done;
  final int skipped;
  final int failed;
  final int total;
  final int bytes;
  final int sentBytes;

  /// Of those done, originals brought back.
  final int restored;

  int get left => total - done - skipped - failed;
}
