// SPDX-License-Identifier: AGPL-3.0-only
//
// Where the viewer can jump within a title, and the trickplay frame for any
// moment of it. Stops are worked out as `chapterStops` in lib/ts/player.ts,
// which the web and TV players share.

import 'dart:math';

import '../../graphql/queries/fragments/__generated__/edition_full.data.gql.dart';

const _scenes = 12;
const _shortestSceneMs = 30000;

class Stop {
  const Stop(this.positionMs, this.title);
  final int positionMs;
  final String? title;
}

/// The file's chapters, or where it has none, evenly spaced scenes wherever
/// trickplay can show what's there.
List<Stop> chapterStops(GEditionFull? edition) {
  final chapters = edition?.chapters ?? const <GEditionFull_chapters>[];
  if (chapters.isNotEmpty) {
    return [
      for (final chapter in chapters) Stop(chapter.positionMs, chapter.title),
    ];
  }
  final trick = edition?.trickplay;
  final runtime = edition?.runtimeMs ?? 0;
  if (trick == null || trick.sheets.isEmpty || runtime <= 0) return const [];
  final spacing = max(_shortestSceneMs.toDouble(), runtime / _scenes);
  final stops = [
    for (var at = 0.0; at < runtime - spacing / 2; at += spacing)
      Stop(at.round(), null),
  ];
  return stops.length > 1 ? stops : const [];
}

/// The stop playing at [ms]: the last to start by then.
int? stopAt(List<Stop> stops, int ms) {
  int? found;
  for (var index = 0; index < stops.length; index++) {
    if (stops[index].positionMs <= ms) found = index;
  }
  return found;
}

/// One trickplay frame: where it sits on which sheet.
class TrickTile {
  const TrickTile({
    required this.url,
    required this.x,
    required this.y,
    required this.width,
    required this.height,
    required this.sheetWidth,
    required this.sheetHeight,
  });

  final String url;
  final int x;
  final int y;
  final int width;
  final int height;
  final int sheetWidth;
  final int sheetHeight;
}

/// The frame trickplay holds for [ms], if it reaches that far.
TrickTile? tileAt(GEditionFull_trickplay? trick, int ms) {
  if (trick == null || trick.sheets.isEmpty || trick.intervalMs <= 0) {
    return null;
  }
  final perSheet = trick.tileColumns * trick.tileRows;
  if (perSheet <= 0) return null;
  final index = max(0, ms) ~/ trick.intervalMs;
  final sheetIndex = index ~/ perSheet;
  final sheet = trick.sheets.where((s) => s.index == sheetIndex).firstOrNull;
  if (sheet == null) return null;
  final tile = index % perSheet;
  if (tile >= sheet.tileCount) return null;
  return TrickTile(
    url: sheet.url,
    x: (tile % trick.tileColumns) * trick.thumbWidth,
    y: (tile ~/ trick.tileColumns) * trick.thumbHeight,
    width: trick.thumbWidth,
    height: trick.thumbHeight,
    sheetWidth: trick.tileColumns * trick.thumbWidth,
    sheetHeight: trick.tileRows * trick.thumbHeight,
  );
}
