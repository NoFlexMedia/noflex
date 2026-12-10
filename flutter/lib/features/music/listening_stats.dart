// SPDX-License-Identifier: AGPL-3.0-only
//
// Your listening (`myListeningStats`): the periods a listener picks between,
// how long they listened as words, and the server's day-by-day series put
// into as many bars as a chart can show. A port of `lib/ts/music/stats.ts`:
// change both together.

import '../../graphql/__generated__/schema.schema.gql.dart';

/// What the period picker offers.
const listeningPeriods = [
  (range: GStatsRange.LAST_7_DAYS, label: 'Week', long: 'the last 7 days'),
  (range: GStatsRange.LAST_30_DAYS, label: 'Month', long: 'the last 30 days'),
  (range: GStatsRange.LAST_YEAR, label: 'Year', long: 'the last year'),
  (range: GStatsRange.ALL_TIME, label: 'All time', long: 'all time'),
];

typedef ListeningPoint = ({DateTime start, int listens, int listenedMs});

/// Past this many days a bar is a week, and past [_weeksUpTo] a month, so a
/// chart never holds hundreds of slivers.
const _daysUpTo = 45;
const _weeksUpTo = 400;

/// The days (oldest first, each starting at local midnight in the asked
/// offset, which is this device's) as bars: one a day for a month, a week
/// each for up to a year, else a calendar month each. A bar starts where its
/// first day does.
({String bucket, List<ListeningPoint> points}) listeningSeries(
  List<ListeningPoint> days,
) {
  final bucket = days.length <= _daysUpTo
      ? 'DAY'
      : days.length <= _weeksUpTo
      ? 'WEEK'
      : 'MONTH';
  final points = <ListeningPoint>[];
  String? key;
  for (var index = 0; index < days.length; index++) {
    final day = days[index];
    final local = day.start.toLocal();
    final next = switch (bucket) {
      'DAY' => '$index',
      'WEEK' => '${index ~/ 7}',
      _ => '${local.year}-${local.month}',
    };
    if (points.isNotEmpty && next == key) {
      final last = points.removeLast();
      points.add((
        start: last.start,
        listens: last.listens + day.listens,
        listenedMs: last.listenedMs + day.listenedMs,
      ));
    } else {
      points.add(day);
      key = next;
    }
  }
  return (bucket: bucket, points: points);
}

/// Time listened in words: "0 min", "45 min", "3 h 20 min", "128 h".
String listenedTime(int ms) {
  final minutes = (ms / 60000).round();
  if (ms > 0 && minutes < 1) return '<1 min';
  if (minutes < 60) return '$minutes min';
  if (minutes >= 600) return '${grouped((minutes / 60).round())} h';
  final rest = minutes % 60;
  return rest == 0 ? '${minutes ~/ 60} h' : '${minutes ~/ 60} h $rest min';
}

/// "1 listen", "12 listens".
String listensLabel(int count) =>
    '${grouped(count)} ${count == 1 ? 'listen' : 'listens'}';

/// 1234 → "1,234", as the web's `toLocaleString("en-US")`.
String grouped(int value) => value.toString().replaceAllMapped(
  RegExp(r'\B(?=(\d{3})+(?!\d))'),
  (_) => ',',
);
