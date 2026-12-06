// SPDX-License-Identifier: AGPL-3.0-only
//
// What keeps backup from losing the only copy of a photo: freeing up space
// deletes only what the library says, just then, it keeps byte for byte;
// a finished transfer isn't taken for a landed one; and one profile's
// transfers are never another's.

import 'package:background_downloader/background_downloader.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/backup/free_up.dart';
import 'package:noflex/features/photos/backup/transports.dart';
import 'package:noflex/features/photos/backup/upload_queue.dart';

void main() {
  group('freeing up space', () {
    const kept = (optimized: false, discardAt: null);
    final soon = DateTime.utc(2027, 1, 4);
    final later = DateTime.utc(2027, 2, 1);

    test('deletes only what the library keeps as it is here', () {
      final plan = planDeviceDeletion(
        [
          (id: 'kept', checksums: ['a'], bytes: 10),
          // The library lost it, or never had these bytes.
          (id: 'gone', checksums: ['b'], bytes: 20),
          // Changed on the phone since it was hashed.
          (id: 'edited', checksums: [null], bytes: 30),
        ],
        {'a': kept},
      );
      expect(plan.ids, ['kept']);
      expect(plan.bytes, 10);
      expect(plan.unconfirmed, 2);
      expect(plan.optimized, 0);
    });

    test('a Live Photo goes only with both its still and its clip', () {
      final plan = planDeviceDeletion(
        [
          (id: 'live', checksums: ['still', 'clip'], bytes: 10),
          (id: 'half', checksums: ['still2', 'clip2'], bytes: 10),
          (id: 'unhashed clip', checksums: ['still3', null], bytes: 10),
        ],
        {'still': kept, 'clip': kept, 'still2': kept, 'still3': kept},
      );
      expect(plan.ids, ['live']);
      expect(plan.unconfirmed, 2);
    });

    test('says when only the storage saver’s copy will be kept', () {
      final plan = planDeviceDeletion(
        [
          (id: 'original', checksums: ['a'], bytes: 1),
          (id: 'saver', checksums: ['b'], bytes: 1),
          (id: 'saver too', checksums: ['c'], bytes: 1),
        ],
        {
          'a': kept,
          'b': (optimized: true, discardAt: later),
          'c': (optimized: true, discardAt: soon),
        },
      );
      expect(plan.optimized, 2);
      expect(plan.firstDiscard, soon);
      final prompt = deviceDeletionPrompt(plan);
      expect(prompt.title, 'Remove 3 photos and videos from this phone?');
      expect(prompt.message, contains('Storage saver keeps only a smaller'));
      expect(prompt.message, contains('2 of them'));
      expect(prompt.message, contains('gone for good'));

      final plain = deviceDeletionPrompt(
        planDeviceDeletion(
          [
            (id: 'original', checksums: ['a'], bytes: 1),
          ],
          {'a': kept},
        ),
      );
      expect(plain.message, isNot(contains('Storage saver')));
    });
  });

  group('transfers finished without the app', () {
    test('a complete transfer with no status isn’t taken as landed', () {
      // The downloader calls a 202 complete; the server answers 202 to an
      // upload cut short.
      final result = BackgroundTransport.resultOf(
        TaskStatus.complete,
        null,
        null,
        null,
      );
      expect(result!.outcome, isNot(SendOutcome.landed));
      expect(
        BackgroundTransport.resultOf(
          TaskStatus.complete,
          null,
          202,
          '',
        )!.outcome,
        SendOutcome.stoppedShort,
      );
      expect(
        BackgroundTransport.resultOf(
          TaskStatus.complete,
          null,
          201,
          '',
        )!.outcome,
        SendOutcome.landed,
      );
    });

    test('each profile reads only its own transfers', () {
      final mine = BackgroundTransport.taskIdOf('me', 'asset-1');
      final theirs = BackgroundTransport.taskIdOf('them', 'asset-1');
      expect(mine, isNot(theirs));
      final records = uploadRecordsOf('me', [
        (taskId: mine, status: TaskStatus.complete),
        (
          taskId: BackgroundTransport.taskIdOf('me', 'asset-2'),
          status: TaskStatus.running,
        ),
        (taskId: theirs, status: TaskStatus.complete),
        (
          taskId: BackgroundTransport.taskIdOf('them', 'asset-3'),
          status: TaskStatus.running,
        ),
      ]);
      expect(records.going, {'asset-2'});
      expect(records.finished, [mine], reason: 'theirs is left for them');
    });
  });
}
