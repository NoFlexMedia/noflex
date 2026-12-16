// SPDX-License-Identifier: AGPL-3.0-only
//
// Music kept on the device: what a refresh fetches and lets go, what's
// kept of a listen heard while the server was away and the order it's told
// in, how much of a station is kept, the cache's eviction, and browsing
// and searching what's downloaded.

import 'dart:io';
import 'dart:math';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/music_models.dart';
import 'package:noflex/features/music/offline/music_cache.dart';
import 'package:noflex/features/music/offline/music_manifest.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/models/work.dart';

MusicTrack _track(
  String id, {
  String? album,
  int? number,
  int durationMs = 200000,
  String artist = 'Aurora Lane',
  bool hidden = false,
}) => MusicTrack(
  work: WorkSummary(
    id: id,
    kind: 'TRACK',
    libraryId: 'l',
    title: 'Song $id',
    parentId: album,
    indexNumber: number,
    runtimeMs: durationMs,
    userData: hidden ? const WatchData(hidden: true) : null,
  ),
  artistCredit: artist,
  artists: [(id: 'artist-$artist', name: artist, role: 'MAIN')],
);

StoredTrack _stored(MusicTrack track, {String album = 'Vol. 1'}) => StoredTrack(
  track: track,
  mediaFileId: 'm-${track.id}',
  quality: 'ORIGINAL',
  delivery: const {},
  albumTitle: album,
  albumArtist: track.artistCredit,
  albumArtistId: 'artist-${track.artistCredit}',
);

MusicSource _source(
  String key,
  List<String> tracks, {
  SourceKind kind = SourceKind.album,
}) => MusicSource(
  key: key,
  kind: kind,
  id: key.split(':').last,
  title: key,
  trackIds: tracks,
  addedAt: DateTime(2026),
);

JournalEntry _report(String work, String state, int at) => JournalEntry(
  kind: JournalKind.progress,
  workId: work,
  at: DateTime(2026),
  state: state,
  positionMs: at,
);

void main() {
  group('refresh', () {
    test('an album that gained a track fetches only the new one', () {
      final plan = planRefresh(
        [
          _source('album:a', ['1', '2']),
        ],
        {
          'album:a': ['1', '2', '3'],
        },
        held: {'1', '2'},
      );
      expect(plan.fetch, ['3']);
      expect(plan.drop, isEmpty);
      expect(plan.sources.single.trackIds, ['1', '2', '3']);
    });

    test('a track a playlist lost goes, unless another source keeps it', () {
      final plan = planRefresh(
        [
          _source('playlist:p', ['1', '2', '3'], kind: SourceKind.playlist),
          _source('album:a', ['3']),
        ],
        {
          'playlist:p': ['1'],
          'album:a': ['3'],
        },
        held: {'1', '2', '3'},
      );
      expect(plan.drop, ['2']);
      expect(plan.fetch, isEmpty);
    });

    test('a source that couldn’t be read keeps what it had', () {
      final plan = planRefresh(
        [
          _source('playlist:p', ['1', '2'], kind: SourceKind.playlist),
        ],
        const {},
        held: {'1', '2'},
      );
      expect(plan.drop, isEmpty);
      expect(plan.sources.single.trackIds, ['1', '2']);
    });

    test('a station is kept as it was heard, and failed downloads go '
        'again', () {
      final plan = planRefresh(
        [
          _source('station:s', ['1', '2'], kind: SourceKind.station),
        ],
        {
          'station:s': ['9'],
        },
        held: {'1', '2'},
        failed: {'2'},
      );
      expect(plan.sources.single.trackIds, ['1', '2']);
      expect(plan.fetch, ['2']);
    });

    test('a station keeps tracks until they last as long as asked', () {
      final tracks = [for (var i = 0; i < 30; i++) _track('$i')];
      // Twenty tracks of 200 s each reach an hour (3600 s) on the 18th.
      expect(stationTracks(tracks, 3600000).length, 18);
      expect(stationTracks(tracks.take(5).toList(), 3600000).length, 5);
    });
  });

  group('the journal', () {
    test('one listen keeps its first report, its latest and its end', () {
      var journal = <JournalEntry>[];
      for (final at in [1000, 10000, 20000, 190000]) {
        journal = appendToJournal(journal, _report('a', 'PLAYING', at));
      }
      journal = appendToJournal(journal, _report('a', 'STOPPED', 200000));
      expect(
        [for (final e in journal) '${e.state}@${e.positionMs}'],
        ['PLAYING@1000', 'PLAYING@190000', 'STOPPED@200000'],
      );
    });

    test('the same song heard twice is two listens, in order', () {
      var journal = <JournalEntry>[];
      for (var listen = 0; listen < 2; listen++) {
        journal = appendToJournal(journal, _report('a', 'PLAYING', 1000));
        journal = appendToJournal(journal, _report('a', 'PLAYING', 190000));
        journal = appendToJournal(journal, _report('a', 'STOPPED', 200000));
      }
      journal = appendToJournal(
        journal,
        JournalEntry(
          kind: JournalKind.rating,
          workId: 'a',
          at: DateTime(2026),
          rating: 8,
        ),
      );
      expect(
        [for (final e in journal) e.state ?? e.kind.name],
        [
          'PLAYING',
          'PLAYING',
          'STOPPED',
          'PLAYING',
          'PLAYING',
          'STOPPED',
          'rating',
        ],
      );
    });

    test('a second rating in a row replaces the first', () {
      JournalEntry rate(double value) => JournalEntry(
        kind: JournalKind.rating,
        workId: 'a',
        at: DateTime(2026),
        rating: value,
      );
      final journal = appendToJournal(appendToJournal([], rate(4)), rate(10));
      expect(journal.single.rating, 10);
    });

    test('replay sends in order, waits after each end, and stops where the '
        'server can’t be reached', () async {
      final journal = [
        _report('a', 'PLAYING', 1000),
        _report('a', 'STOPPED', 200000),
        _report('a', 'PLAYING', 1000),
        _report('a', 'STOPPED', 200000),
        _report('b', 'PLAYING', 1000),
      ];
      final sent = <String>[];
      final stamps = <DateTime>[];
      var reachable = 4;
      await replayJournal(
        () => journal.firstOrNull,
        send: (entry) async {
          if (reachable-- == 0) return false;
          sent.add('${entry.workId}:${entry.state}');
          stamps.add(DateTime.now());
          return true;
        },
        done: (entry) => journal.remove(entry),
        gap: const Duration(milliseconds: 15),
      );
      expect(sent, ['a:PLAYING', 'a:STOPPED', 'a:PLAYING', 'a:STOPPED']);
      // The second listen began after the first one ended.
      expect(
        stamps[2].difference(stamps[1]),
        greaterThanOrEqualTo(const Duration(milliseconds: 15)),
      );
      expect(journal.single.workId, 'b');
    });

    test('the manifest keeps the journal and the kept music across a save', () {
      final track = _track('1', album: 'al');
      final manifest = MusicManifest(
        sources: [
          _source('album:al', ['1']),
        ],
        tracks: {'1': _stored(track)},
        journal: [_report('1', 'STOPPED', 200000)],
        transitions: {
          transitionKey('m-1', 'm-2', 10000): const StoredTransition(
            sweet: true,
            overlapMs: 4000,
          ),
        },
      );
      final again = MusicManifest.fromJson(manifest.toJson());
      expect(again.sources.single.trackIds, ['1']);
      expect(again.tracks['1']!.track.artistCredit, 'Aurora Lane');
      expect(again.tracks['1']!.albumTitle, 'Vol. 1');
      expect(again.journal.single.stopped, isTrue);
      expect(
        again.transitions[transitionKey('m-1', 'm-2', 10000)]!.overlapMs,
        4000,
      );
    });
  });

  group('browsing what’s downloaded', () {
    final tracks = [
      _track('1', album: 'al1', number: 2),
      _track('2', album: 'al1', number: 1),
      _track('3', album: 'al2', number: 1, artist: 'Kepler Drive'),
      _track('4', album: 'al2', number: 2, artist: 'Kepler Drive'),
    ];
    final manifest = MusicManifest(
      sources: [
        _source('playlist:p', ['4', '1'], kind: SourceKind.playlist),
      ],
      tracks: {
        for (final track in tracks)
          track.id: _stored(
            track,
            album: track.albumId == 'al1' ? 'Vol. 1' : 'Night Drive',
          ),
      },
    );

    test('only whole tracks show, an album in its own order', () {
      final lib = OfflineLibrary.of(manifest, {'1', '2', '3'});
      expect(lib.tracks.length, 3);
      final vol1 = lib.albums.firstWhere((a) => a.id == 'al1');
      expect([for (final t in vol1.tracks) t.id], ['2', '1']);
      expect(
        [for (final a in lib.artists) a.name],
        ['Aurora Lane', 'Kepler Drive'],
      );
      expect([for (final t in lib.tracksOf(lib.playlists.single)) t.id], ['1']);
    });

    test('search finds by title, artist or album, ignoring case', () {
      final lib = OfflineLibrary.of(manifest, {'1', '2', '3', '4'});
      final found = lib.search('night');
      expect([for (final a in found.albums) a.title], ['Night Drive']);
      expect(found.tracks.length, 2);
      expect(lib.search('KEPLER').artists.single.name, 'Kepler Drive');
      expect(lib.search('song 1').tracks.single.id, '1');
    });

    group('a station from downloads', () {
      final more = [
        ...tracks,
        _track('5', album: 'al3', number: 1, artist: 'Glass Harbor'),
        _track('6', album: 'al3', number: 2, artist: 'Glass Harbor'),
      ];
      final lib = OfflineLibrary.of(
        MusicManifest(
          tracks: {for (final track in more) track.id: _stored(track)},
        ),
        {for (final track in more) track.id},
      );

      test('a track leads, its artist’s tracks follow, then the rest', () {
        final radio = offlineRadio(lib, seedId: '3', random: Random(1));
        final ids = [for (final track in radio.tracks) track.id];
        expect(ids.first, '3');
        expect(ids[1], '4');
        expect(ids.toSet(), {'1', '2', '3', '4', '5', '6'});
        expect(radio.title, 'Song 3 radio · Downloads');
      });

      test('an artist plays their own first', () {
        final radio = offlineRadio(
          lib,
          seedId: 'artist-Glass Harbor',
          random: Random(2),
        );
        expect({for (final t in radio.tracks.take(2)) t.id}, {'5', '6'});
        expect(radio.title, 'Glass Harbor radio · Downloads');
      });

      test('leaves out what the listener hid, unless it’s the seed', () {
        final hiding = [
          ...more,
          _track('7', album: 'al3', number: 3, hidden: true),
        ];
        final withHidden = OfflineLibrary.of(
          MusicManifest(
            tracks: {for (final track in hiding) track.id: _stored(track)},
          ),
          {for (final track in hiding) track.id},
        );
        final radio = offlineRadio(withHidden, random: Random(4));
        expect([for (final t in radio.tracks) t.id], isNot(contains('7')));
        final seeded = offlineRadio(withHidden, seedId: '7', random: Random(4));
        expect(seeded.tracks.first.id, '7');
        expect(seeded.tracks.where((t) => t.id == '7').length, 1);
      });

      test('with nothing to start from, it shuffles everything', () {
        final radio = offlineRadio(lib, seedId: 'not-here', random: Random(3));
        expect(radio.tracks.length, more.length);
        expect(radio.title, 'Downloads radio');
      });
    });
  });

  group('the cache', () {
    CacheEntry entry(String id, int bytes, int minute) => CacheEntry(
      trackId: id,
      quality: 'HIGH',
      file: id,
      bytes: bytes,
      lastUsed: DateTime(2026, 1, 1, 0, minute),
      stored: _stored(_track(id)),
    );

    test('the least recently played goes first, never what’s playing', () {
      final entries = [entry('a', 40, 1), entry('b', 40, 2), entry('c', 40, 3)];
      expect(overBudget(entries, 120), isEmpty);
      expect([for (final e in overBudget(entries, 80)) e.trackId], ['a']);
      expect(
        [
          for (final e in overBudget(entries, 50, keep: {'a'})) e.trackId,
        ],
        ['b', 'c'],
      );
    });

    test('a better copy serves a lesser tier, never the other way', () {
      expect(servesQuality('ORIGINAL', 'OVERKILL'), isTrue);
      expect(servesQuality('OVERKILL', 'ORIGINAL'), isFalse);
      expect(servesQuality('OVERKILL', 'HIGH'), isTrue);
      expect(servesQuality('HIGH', 'OVERKILL'), isFalse);
      expect(servesQuality('HIGH', 'HIGH'), isTrue);
      expect(servesQuality('LOW', 'HIGH'), isFalse);
    });

    test('a played copy is adopted, looked up, and let go past the '
        'budget', () async {
      final dir = await Directory.systemTemp.createTemp('music-cache');
      addTearDown(() => dir.delete(recursive: true));
      var now = DateTime(2026);
      final cache = MusicCache(
        Directory('${dir.path}/cache'),
        clock: () => now = now.add(const Duration(minutes: 1)),
      );
      Future<void> play(String id) async {
        final file = File('${dir.path}/$id.part')
          ..writeAsBytesSync(List.filled(100, 1));
        await cache.adopt(
          file.path,
          StoredTrack(
            track: _track(id),
            mediaFileId: 'm-$id',
            quality: 'HIGH',
            delivery: const {},
          ),
          budgetBytes: 250,
        );
      }

      await play('a');
      await play('b');
      expect(cache.lookup('a', GAudioQuality.MEDIUM), isNotNull);
      expect(cache.lookup('a', GAudioQuality.ORIGINAL), isNull);
      // a was just played again, so b is the oldest when c arrives.
      await play('c');
      expect(cache.lookup('b', GAudioQuality.HIGH), isNull);
      expect(cache.lookup('a', GAudioQuality.HIGH), isNotNull);
      expect(cache.bytes, 200);
      await cache.saved;
      final reopened = MusicCache(Directory('${dir.path}/cache'));
      await reopened.load();
      expect(reopened.lookup('c', GAudioQuality.HIGH), isNotNull);
      await reopened.saved;
    });
  });

  test('a local queue numbers its tracks and starts where asked', () {
    final queue = PlayQueueState.local(
      [_track('1'), _track('2'), _track('3')],
      title: 'Downloads',
      start: 1,
    );
    expect(queue.local, isTrue);
    expect(queue.current?.track?.id, '2');
    expect(entryAfter(queue, queue.current!)?.track?.id, '3');
    final moved = renumbered(queue.items.reversed.toList());
    expect([for (final e in moved) e.index], [0, 1, 2]);
  });
}
