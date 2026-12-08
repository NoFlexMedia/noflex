// SPDX-License-Identifier: AGPL-3.0-only
//
// Combining lists from several servers. Scores aren't comparable across
// servers, so lists merge by rank, the same way hybrid search fuses its own.

import '../models/work.dart';

const _rrfK = 60;

/// What makes two works the same title: any id they share, within a kind.
/// The server never lists paths or other local keys among them, and
/// unidentified works never merge, since a wrong merge is worse than a
/// duplicate. Episodes rarely have ids of their own, so their series' ids and
/// their numbers identify them too.
List<String> providerKeys(WorkSummary work) {
  final own = idKeys(work.kind, work.externalIds).toList();
  if (work.parentIndex == null || work.indexNumber == null) return own;
  return [
    ...own,
    ...idKeys(
      'SERIES',
      work.seriesExternalIds,
    ).map((key) => '$key/S${work.parentIndex}E${work.indexNumber}'),
  ];
}

/// [items] with each title once, the first of any sharing an id kept: lists
/// from a provider and the library may name one title by different ids.
List<T> dedupeByIds<T>(Iterable<T> items, Iterable<String> Function(T) keysOf) {
  final seen = <String>{};
  final kept = <T>[];
  for (final item in items) {
    final keys = keysOf(item).toList();
    if (keys.any(seen.contains)) continue;
    seen.addAll(keys);
    kept.add(item);
  }
  return kept;
}

class _Entry {
  _Entry(this.work, this.order);
  WorkSummary work;
  final int order;
  double score = 0;
}

/// Reciprocal rank fusion of [lists], best first. Works matching by provider
/// ID become one entry, keeping the version from the earliest list unless
/// [prefer] picks a later one, so the home server wins a tie.
List<WorkSummary> mergeRanked(
  List<List<WorkSummary>> lists, {
  bool Function(WorkSummary candidate, WorkSummary current)? prefer,
}) {
  final entries = <_Entry>[];
  final byKey = <String, _Entry>{};
  for (final list in lists) {
    for (var rank = 0; rank < list.length; rank++) {
      final work = list[rank];
      final keys = providerKeys(work);
      _Entry? known;
      for (final key in keys) {
        known ??= byKey[key];
      }
      final entry = known ?? _Entry(work, entries.length);
      if (known == null) {
        entries.add(entry);
      } else if (prefer?.call(work, known.work) ?? false) {
        known.work = work;
      }
      entry.score += 1 / (_rrfK + rank + 1);
      for (final key in keys) {
        byKey[key] = entry;
      }
    }
  }
  entries.sort((a, b) {
    final byScore = b.score.compareTo(a.score);
    return byScore != 0 ? byScore : a.order.compareTo(b.order);
  });
  return [for (final entry in entries) entry.work];
}

/// A title in progress on any server appears once, where it was watched last.
List<WorkSummary> mergeContinueWatching(List<List<WorkSummary>> lists) =>
    mergeRanked(
      lists,
      prefer: (candidate, current) =>
          (candidate.userData?.positionMs ?? 0) >
          (current.userData?.positionMs ?? 0),
    );
