// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/backup/backup_index.dart';
import 'package:noflex/features/photos/backup/upload_queue.dart';
import 'package:signals_flutter/signals_flutter.dart';

class FakeApi implements PhotoUploadApi {
  Set<String> present = {};
  final began = <String>[];
  final checked = <List<String>>[];
  UploadStart Function(UploadItem item) answer = (_) =>
      const UploadSend('https://server/up');
  int serverOffset = 0;
  bool full = false;

  /// Each add, as `album: work, work`.
  final albumAdds = <String>[];
  Object? albumFailure;

  @override
  Future<Set<String>> checksumsPresent(List<String> checksums) async {
    checked.add(checksums);
    return {
      for (final sum in checksums)
        if (present.contains(sum)) sum,
    };
  }

  @override
  Future<UploadStart> begin(UploadItem item) async {
    if (full) throw const QuotaExceeded('Over quota.');
    began.add(item.source.key);
    return answer(item);
  }

  @override
  Future<int> offset(String url) async => serverOffset;

  @override
  Future<void> addToAlbum(String albumId, List<String> workIds) async {
    if (albumFailure case final failure?) throw failure;
    albumAdds.add('$albumId: ${workIds.join(', ')}');
  }
}

/// [FakeApi], with `begin` answering only once [gate] completes.
class _GatedApi implements PhotoUploadApi {
  _GatedApi(this.inner, this.gate);
  final FakeApi inner;
  final Future<void> gate;
  final entered = Completer<void>();

  @override
  Future<Set<String>> checksumsPresent(List<String> checksums) =>
      inner.checksumsPresent(checksums);

  @override
  Future<UploadStart> begin(UploadItem item) async {
    final start = await inner.begin(item);
    entered.complete();
    await gate;
    return start;
  }

  @override
  Future<int> offset(String url) => inner.offset(url);

  @override
  Future<void> addToAlbum(String albumId, List<String> workIds) =>
      inner.addToAlbum(albumId, workIds);
}

class FakeTransport implements UploadTransport {
  final sends = <(String key, int offset)>[];
  List<SendOutcome> outcomes = [];
  Future<void> Function()? beforeResult;

  @override
  int get concurrency => 2;

  @override
  Future<SendResult> send({
    required String key,
    required String url,
    required String path,
    required int size,
    required int offset,
    required void Function(int sent) onProgress,
  }) async {
    sends.add((key, offset));
    onProgress(size);
    if (beforeResult case final wait?) await wait();
    final outcome = outcomes.isEmpty
        ? SendOutcome.landed
        : outcomes.removeAt(0);
    return SendResult(
      outcome,
      workId: outcome == SendOutcome.landed ? 'work-$key' : null,
    );
  }
}

void main() {
  late Directory dir;
  late FakeApi api;
  late FakeTransport transport;
  late UploadQueue queue;
  final finished = <String, UploadStatus>{};
  final gained = <String>[];
  late Completer<void> albumAdded;

  setUp(() {
    dir = Directory.systemTemp.createTempSync('noflex-upload-test');
    api = FakeApi();
    transport = FakeTransport();
    finished.clear();
    gained.clear();
    albumAdded = Completer<void>();
    queue = UploadQueue(
      api: api,
      transport: transport,
      // The file's contents stand for its checksum.
      hasher: (path) async => File(path).readAsStringSync(),
      onFinished: (source, status) => finished[source.key] = status,
      onAlbumAdded: (album) {
        gained.add(album);
        if (!albumAdded.isCompleted) albumAdded.complete();
      },
      albumDelay: Duration.zero,
    );
  });

  tearDown(() {
    queue.dispose();
    dir.deleteSync(recursive: true);
  });

  UploadSource source(String key, String contents) {
    final file = File('${dir.path}/$key.jpg')..writeAsStringSync(contents);
    return UploadSource(
      key: key,
      fileName: '',
      size: 0,
      resolve: () async => file.path,
    );
  }

  Future<void> waitFor(bool Function() ready) async {
    final reached = Completer<void>();
    final stop = effect(() {
      if (ready() && !reached.isCompleted) reached.complete();
    });
    try {
      await reached.future;
    } finally {
      stop();
    }
  }

  Future<void> settle() => waitFor(
    () =>
        !queue.busy.value ||
        ((queue.paused.value || queue.halted.value != null) &&
            queue.items.value.every(
              (item) => !item.active || item.status == UploadStatus.waiting,
            )),
  );

  UploadItem itemOf(String key) =>
      queue.items.value.firstWhere((item) => item.source.key == key);
  UploadStatus statusOf(String key) => itemOf(key).status;

  test('sends what the library lacks, and skips what it has', () async {
    api.present = {'sum-b'};
    queue.add([source('a', 'sum-a'), source('b', 'sum-b')]);
    await settle();
    expect(statusOf('a'), UploadStatus.done);
    expect(statusOf('b'), UploadStatus.skipped);
    expect(api.began, ['a']);
    expect(finished, {'a': UploadStatus.done, 'b': UploadStatus.skipped});
    // Named and sized from the file, once read.
    final item = queue.items.value.firstWhere((item) => item.source.key == 'a');
    expect(item.fileName, 'a.jpg');
    expect(item.size, 5);
  });

  test('an original brought back is sent whole, and counted', () async {
    api.answer = (item) => item.source.key == 'kept'
        ? const UploadSend('https://server/up', restores: true)
        : const UploadSend('https://server/up');
    queue.add([source('kept', 'sum-kept'), source('new', 'sum-new')]);
    await settle();
    expect(statusOf('kept'), UploadStatus.done);
    expect(transport.sends, contains(('kept', 0)));
    final summary = UploadSummary.of(queue.items.value);
    expect(summary.done, 2);
    expect(summary.restored, 1);
  });

  test('the same file twice in one go goes up once', () async {
    queue.add([source('a', 'same'), source('b', 'same')]);
    await settle();
    expect(api.began, ['a']);
    expect(statusOf('b'), UploadStatus.skipped);
  });

  test('a checksum already known skips hashing', () async {
    api.present = {'known'};
    queue.add([
      UploadSource(
        key: 'k',
        fileName: 'k.jpg',
        size: 9,
        sha256: 'known',
        resolve: () async => null,
      ),
    ]);
    await settle();
    expect(statusOf('k'), UploadStatus.skipped);
    expect(api.checked.single, ['known']);
  });

  test('over quota halts everything until retried', () async {
    api.full = true;
    queue.add([source('a', '1'), source('b', '2')]);
    await settle();
    expect(queue.halted.value, 'Over quota.');
    expect(statusOf('a'), UploadStatus.waiting);
    expect(transport.sends, isEmpty);
    api.full = false;
    queue.retry();
    await settle();
    expect(queue.halted.value, isNull);
    expect(statusOf('a'), UploadStatus.done);
    expect(statusOf('b'), UploadStatus.done);
  });

  test(
    'a resumed upload starts where the server stopped, and again after a drop',
    () async {
      api.answer = (_) => const UploadSend('https://server/up', resume: true);
      api.serverOffset = 3;
      transport.outcomes = [SendOutcome.stoppedShort, SendOutcome.landed];
      queue.add([source('a', 'abcdefgh')]);
      await settle();
      expect(transport.sends, [('a', 3), ('a', 3)]);
      expect(statusOf('a'), UploadStatus.done);
    },
  );

  test('what the server can’t read fails, and the rest go on', () async {
    transport.outcomes = [SendOutcome.unreadable];
    queue.add([source('a', '1'), source('b', '2')]);
    await settle();
    final statuses = {statusOf('a'), statusOf('b')};
    expect(statuses, {UploadStatus.failed, UploadStatus.done});
    expect(
      queue.items.value
          .firstWhere((item) => item.status == UploadStatus.failed)
          .error,
      'Not a photo or video NoFlex reads.',
    );
  });

  test('nothing starts while paused', () async {
    queue.paused.value = true;
    queue.add([source('a', '1')]);
    await settle();
    expect(statusOf('a'), UploadStatus.waiting);
    expect(transport.sends, isEmpty);
    queue.paused.value = false;
    await settle();
    expect(statusOf('a'), UploadStatus.done);
  });

  test('deselecting an album drops what it had waiting', () async {
    queue.paused.value = true;
    queue.add([source('a', '1'), source('b', '2'), source('c', '3')]);
    await settle();
    expect(statusOf('a'), UploadStatus.waiting);
    queue.retain({'a', 'c'});
    expect(queue.items.value.map((item) => item.source.key), ['a', 'c']);
    queue.paused.value = false;
    await settle();
    expect(transport.sends.map((send) => send.$1), unorderedEquals(['a', 'c']));
  });

  test('a disposed queue doesn’t reach the server again', () async {
    final beginning = Completer<void>();
    final gatedApi = _GatedApi(api, beginning.future);
    final gated = UploadQueue(
      api: gatedApi,
      transport: transport,
      hasher: (path) async => File(path).readAsStringSync(),
      onFinished: (source, status) => finished[source.key] = status,
    );
    gated.add([source('a', '1')]);
    await gatedApi.entered.future;
    expect(api.began, ['a']);
    // Switched profile while it was beginning: what it began goes no further.
    gated.dispose();
    beginning.complete();
    // The answer and any fake send it triggers need only microtasks now.
    await Future<void>(() {});
    expect(transport.sends, isEmpty);
    expect(finished, isEmpty);
    expect(gated.add([source('b', '2')]), 0);
  });

  group('into an album', () {
    test('what lands joins the album it was sent into, together', () async {
      // Let both land in one burst even if the second file takes time to read.
      final bothSending = Completer<void>();
      transport.beforeResult = () {
        if (transport.sends.length == 2) bothSending.complete();
        return bothSending.future;
      };
      queue.add([source('a', '1'), source('b', '2')], albumId: 'trip');
      await settle();
      await albumAdded.future;
      expect(statusOf('a'), UploadStatus.done);
      expect(api.albumAdds, ['trip: work-a, work-b']);
      expect(gained, ['trip']);
      expect(itemOf('a').albumId, 'trip');
      expect(itemOf('a').workId, 'work-a');
    });

    test('nothing joins an album when none was named', () async {
      queue.add([source('a', '1')]);
      await settle();
      expect(statusOf('a'), UploadStatus.done);
      // A zero-delay album flush, if scheduled, runs before the next event.
      await Future<void>(() {});
      expect(api.albumAdds, isEmpty);
      expect(gained, isEmpty);
    });

    test('one the library has is begun anyway, and that copy joins', () async {
      api.present = {'1'};
      api.answer = (_) => const UploadExisting(workId: 'old-work');
      queue.add([source('a', '1')], albumId: 'trip');
      await settle();
      await albumAdded.future;
      // Not asked about: the check would only say it's there.
      expect(api.checked, isEmpty);
      expect(api.began, ['a']);
      expect(statusOf('a'), UploadStatus.skipped);
      expect(transport.sends, isEmpty);
      expect(api.albumAdds, ['trip: old-work']);
    });

    test('only what has no album is checked first', () async {
      api.present = {'2'};
      queue.add([source('a', '1')], albumId: 'trip');
      queue.add([source('b', '2')]);
      await settle();
      await albumAdded.future;
      expect(api.checked.expand((batch) => batch), ['2']);
      expect(statusOf('b'), UploadStatus.skipped);
      expect(statusOf('a'), UploadStatus.done);
    });

    test(
      'found only as its bytes arrive, it joins as the library’s copy',
      () async {
        var begun = 0;
        api.answer = (_) => begun++ == 0
            ? const UploadSend('https://server/up')
            : const UploadExisting(workId: 'old-work');
        transport.outcomes = [SendOutcome.alreadyHas];
        queue.add([source('a', '1')], albumId: 'trip');
        await settle();
        await albumAdded.future;
        expect(statusOf('a'), UploadStatus.skipped);
        expect(api.albumAdds, ['trip: old-work']);
      },
    );

    test('a failed add is apart from a failed upload, and retried', () async {
      api.albumFailure = Exception('You can’t add to this album.');
      queue.add([source('a', '1')], albumId: 'trip');
      await settle();
      await waitFor(() => itemOf('a').albumError != null);
      final item = itemOf('a');
      // It's in the library; only joining the album went wrong.
      expect(item.status, UploadStatus.done);
      expect(item.error, isNull);
      expect(item.albumError, contains('can’t add'));
      final summary = UploadSummary.of(queue.items.value);
      expect(summary.failed, 0);
      expect(summary.notAdded, 1);
      expect(gained, isEmpty);

      api.albumFailure = null;
      queue.retry();
      await settle();
      await albumAdded.future;
      expect(itemOf('a').albumError, isNull);
      // Not sent again: only added.
      expect(transport.sends, [('a', 0)]);
      expect(api.albumAdds, ['trip: work-a']);
      expect(gained, ['trip']);
    });

    test('a failed add outlives the next batch', () async {
      api.albumFailure = Exception('Gone.');
      queue.add([source('a', '1')], albumId: 'trip');
      await settle();
      await waitFor(() => itemOf('a').albumError != null);
      queue.add([source('b', '2')]);
      await settle();
      expect(itemOf('a').albumError, isNotNull);
    });

    test('the same photo picked again for an album is queued again', () async {
      queue.add([source('a', '1')]);
      await settle();
      api.answer = (_) => const UploadExisting(workId: 'work-a');
      expect(queue.add([source('a', '1')], albumId: 'trip'), 1);
      await settle();
      await albumAdded.future;
      expect(api.albumAdds, ['trip: work-a']);
    });
  });

  group('backup index', () {
    test('what a device asset needs', () {
      expect(backupNeedOf(null, modifiedMs: 1), BackupNeed.hash);
      const hashed = BackupEntry(modifiedMs: 1, sha256: 's', size: 3);
      expect(backupNeedOf(hashed, modifiedMs: 1), BackupNeed.send);
      // Edited since: a new file.
      expect(backupNeedOf(hashed, modifiedMs: 2), BackupNeed.hash);
      expect(
        backupNeedOf(hashed.copyWith(backedUp: true), modifiedMs: 1),
        BackupNeed.none,
      );
    });

    test('only a hashed file can be backed up', () {
      final index = BackupIndex(File('${dir.path}/index/backup.json'));
      // A device id the library knows says nothing of which revision, or
      // which phone, its copy came from.
      index.markBackedUp('known-by-id');
      expect(index.entries['known-by-id'], isNull);
      index.hashed('a', modifiedMs: 1, sha256: 's', size: 3, fileName: 'a');
      index.markBackedUp('a');
      expect(backupNeedOf(index.entries['a'], modifiedMs: 1), BackupNeed.none);
      // Edited since: the library's copy is of the old bytes.
      expect(backupNeedOf(index.entries['a'], modifiedMs: 2), BackupNeed.hash);
    });

    test('survives a restart', () async {
      final index = BackupIndex(File('${dir.path}/index/backup.json'));
      index.hashed('a', modifiedMs: 7, sha256: 's', size: 9, fileName: 'a.jpg');
      index.hashed('b', modifiedMs: 8, sha256: 't', size: 4, fileName: 'b.jpg');
      index.markBackedUp('b');
      await index.save();
      final again = BackupIndex(index.file);
      await again.load();
      expect(backupNeedOf(again.entries['a'], modifiedMs: 7), BackupNeed.send);
      expect(again.entries['a']!.fileName, 'a.jpg');
      expect(backupNeedOf(again.entries['b'], modifiedMs: 8), BackupNeed.none);
    });
  });
}
