// SPDX-License-Identifier: AGPL-3.0-only
//
// A track's cover is its album's: tracks carry no art of their own, so the
// albums of the tracks drawn are read a batch at a time and kept for the
// session, as the web's covers.svelte.ts does.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/music_covers.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';

class AlbumCovers {
  AlbumCovers({this.batchAfter = const Duration(milliseconds: 30)});

  /// How long asks gather before they're sent as one.
  final Duration batchAfter;

  /// Albums read, by server and id; null for one that couldn't be found.
  final _albums = signal<Map<String, WorkSummary?>>(const {});
  final _asked = <String>{};
  final _waiting = <String, ({ServerRef? server, Set<String> ids})>{};
  Timer? _timer;

  static String _key(ServerRef? server, String id) => '${server?.id ?? ''}:$id';

  /// The work whose art stands for [work]: its own, or a track's album's
  /// once that's read. Reactive: it changes as the album arrives.
  WorkSummary coverOf(WorkSummary work) {
    final album = work.parentId;
    if (work.kind != 'TRACK' || work.images.isNotEmpty || album == null) {
      return work;
    }
    final key = _key(work.server, album);
    final known = _albums.value;
    if (known.containsKey(key)) return known[key] ?? work;
    if (_asked.add(key)) {
      final server = work.server;
      (_waiting[server?.id ?? ''] ??= (server: server, ids: {})).ids.add(album);
      _timer ??= Timer(batchAfter, _send);
    }
    return work;
  }

  void _send() {
    _timer = null;
    final batches = [..._waiting.values];
    _waiting.clear();
    for (final batch in batches) {
      unawaited(_read(batch.server, batch.ids.toList()));
    }
  }

  Future<void> _read(ServerRef? server, List<String> ids) async {
    try {
      final data = await getIt<GraphqlService>().run(
        GMusicCoversReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.ids.addAll(ids),
        ),
        server: server,
      );
      final found = {
        for (final node in data.worksById)
          node.id: WorkSummary.fromCard(node, server: server),
      };
      _albums.value = {
        ..._albums.peek(),
        for (final id in ids) _key(server, id): found[id],
      };
    } on Object {
      // Asked again the next time one is drawn.
      for (final id in ids) {
        _asked.remove(_key(server, id));
      }
    }
  }
}
