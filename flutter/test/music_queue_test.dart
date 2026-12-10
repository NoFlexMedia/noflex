// SPDX-License-Identifier: AGPL-3.0-only
//
// The play queue as this device reads it: what follows, what came before,
// and how the queue view splits it.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/music/music_models.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/watch_state.dart';

MusicTrack _track(String id) => MusicTrack(
  work: WorkSummary(id: id, kind: 'TRACK', libraryId: 'l', title: id),
);

QueueEntry _entry(
  int index, {
  GQueueOrigin origin = GQueueOrigin.SOURCE,
  bool visible = true,
  bool hidden = false,
}) => QueueEntry(
  itemId: 100 + index,
  index: index,
  origin: origin,
  track: visible ? _track('t$index') : null,
  hidden: hidden,
);

PlayQueueState _queue(
  List<QueueEntry> items, {
  int current = 0,
  GRepeatMode repeat = GRepeatMode.OFF,
  int? length,
  String source = 'album',
  bool shuffle = false,
}) => PlayQueueState(
  id: 'q',
  title: 'Album',
  source: (kind: source, id: 'a'),
  shuffle: shuffle,
  repeat: repeat,
  version: 1,
  length: length ?? items.length,
  currentItemId: 100 + current,
  items: items,
);

void main() {
  final four = [for (var i = 0; i < 4; i++) _entry(i)];

  test('the next item is the next one in play order', () {
    final queue = _queue(four, current: 1);
    expect(entryAfter(queue, queue.current!)?.index, 2);
  });

  test('an item the listener can no longer see is passed over', () {
    final items = [_entry(0), _entry(1, visible: false), _entry(2)];
    final queue = _queue(items);
    expect(entryAfter(queue, queue.current!)?.index, 2);
    final last = _queue(items, current: 2);
    expect(entryBefore(last, last.current!)?.index, 0);
  });

  group('a hidden track', () {
    final items = [
      _entry(0),
      _entry(1, hidden: true),
      _entry(2),
      _entry(3, hidden: true),
    ];

    test('is passed over moving on, by itself or with next and previous', () {
      final queue = _queue(items);
      expect(entryAfter(queue, queue.current!)?.index, 2);
      expect(entryAfter(queue, queue.current!, skipping: true)?.index, 2);
      final later = _queue(items, current: 2);
      expect(entryBefore(later, later.current!)?.index, 0);
      expect(entryAfter(later, later.current!), isNull);
    });

    test('plays on as the current one, repeated or not', () {
      final started = _queue(items, current: 1);
      expect(entryAfter(started, started.current!)?.index, 2);
      final repeating = _queue(items, current: 1, repeat: GRepeatMode.ONE);
      expect(entryAfter(repeating, repeating.current!)?.index, 1);
    });

    test('wrapping round starts at the first that plays', () {
      final first = [_entry(0, hidden: true), _entry(1), _entry(2)];
      final queue = _queue(first, current: 2, repeat: GRepeatMode.ALL);
      expect(entryAfter(queue, queue.current!)?.index, 1);
    });

    test('follows what the listener changed on this device', () {
      getIt.registerSingleton(WatchStateService());
      addTearDown(() => getIt.unregister<WatchStateService>());
      final watch = getIt<WatchStateService>();
      watch.set('t2', const WatchData(hidden: true));
      watch.set('t1', const WatchData());
      final queue = _queue(items);
      expect(entryAfter(queue, queue.current!)?.index, 1);
      final last = _queue(items, current: 3);
      expect(entryBefore(last, last.current!)?.index, 1);
    });
  });

  test('the end is the end, unless the queue repeats', () {
    final end = _queue(four, current: 3);
    expect(entryAfter(end, end.current!), isNull);
    final looping = _queue(four, current: 3, repeat: GRepeatMode.ALL);
    expect(entryAfter(looping, looping.current!)?.index, 0);
  });

  test('a window short of the end doesn’t wrap', () {
    final window = _queue(four, current: 3, repeat: GRepeatMode.ALL, length: 9);
    expect(entryAfter(window, window.current!), isNull);
  });

  test('repeat one plays the track again, until the listener skips', () {
    final queue = _queue(four, current: 2, repeat: GRepeatMode.ONE);
    expect(entryAfter(queue, queue.current!)?.index, 2);
    expect(entryAfter(queue, queue.current!, skipping: true)?.index, 3);
  });

  test('previous restarts a track a few seconds in', () {
    expect(restartsTrack(3001), isTrue);
    expect(restartsTrack(2500), isFalse);
  });

  test('the queue view: played, playing next, then from the source', () {
    final items = [
      _entry(0),
      _entry(1),
      _entry(2, origin: GQueueOrigin.ADDED),
      _entry(3, origin: GQueueOrigin.ADDED),
      _entry(4),
      _entry(5, origin: GQueueOrigin.ADDED),
    ];
    final sections = queueSections(_queue(items, current: 1));
    expect([for (final e in sections.played) e.index], [0]);
    expect(sections.current?.index, 1);
    expect([for (final e in sections.playingNext) e.index], [2, 3]);
    expect([for (final e in sections.fromSource) e.index], [4, 5]);
  });

  test('album gain is for an album played in its own order', () {
    expect(_queue(four).albumInOrder, isTrue);
    expect(_queue(four, shuffle: true).albumInOrder, isFalse);
    expect(_queue(four, source: 'playlist').albumInOrder, isFalse);
  });
}
