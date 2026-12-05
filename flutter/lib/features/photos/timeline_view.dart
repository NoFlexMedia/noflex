// SPDX-License-Identifier: AGPL-3.0-only
//
// The whole timeline at its full height from the first answer, as on the
// web: a month's photos are read when its rows come near the screen, and as
// months above the screen settle from estimated to real heights, the month
// at the top of the screen holds still.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show ScrollCacheExtent;
import 'package:flutter/scheduler.dart';
import 'package:intl/intl.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../theme.dart';
import 'justify.dart';
import 'photo_models.dart';
import 'photo_tile.dart';
import 'photos_service.dart';
import 'scrubber.dart';
import 'timeline_layout.dart';

class PhotoTimeline extends StatefulWidget {
  const PhotoTimeline({
    super.key,
    required this.header,
    required this.headerExtent,
    required this.onOpen,
    required this.gutter,
  });

  /// The page's own heading, scrolled with the photos.
  final Widget header;
  final double headerExtent;
  final void Function(PhotoItem item) onOpen;
  final double gutter;

  @override
  State<PhotoTimeline> createState() => _PhotoTimelineState();
}

class _PhotoTimelineState extends State<PhotoTimeline> {
  final _scroll = ScrollController();
  final _offset = signal(0.0);
  var _cache = <Object, List<JustifiedRow<PhotoItem>>>{};
  var _layout = TimelineLayout.empty;
  final _requested = <String>{};

  @override
  void initState() {
    super.initState();
    _scroll.addListener(() => _offset.value = _scroll.offset);
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  /// Keep the month at the top of the screen where it is when what's above
  /// it changes height.
  void _relayout(TimelineLayout next) {
    final before = _layout;
    _layout = next;
    if (!_scroll.hasClients) return;
    final at = _scroll.offset - widget.headerExtent;
    if (at <= 0) return;
    final month = monthAt(before, at);
    final was = before.starts[month];
    final now = next.starts[month];
    if (month == null || was == null || now == null || was == now) return;
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (_scroll.hasClients) _scroll.jumpTo(_scroll.offset + now - was);
    });
  }

  void _want(TimelineMonth month) {
    if (!_requested.add(month.month)) return;
    // Not mid-build: reading a month writes to signals this build reads.
    scheduleMicrotask(() {
      _requested.remove(month.month);
      unawaited(getIt<PhotosService>().loadMonth(month.month));
    });
  }

  void _jump(double top) {
    if (!_scroll.hasClients) return;
    final position = _scroll.position;
    _scroll.jumpTo(
      (top + widget.headerExtent).clamp(0.0, position.maxScrollExtent),
    );
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final width = constraints.maxWidth - widget.gutter * 2 - scrubberWidth;
      return SignalBuilder(
        builder: (context) {
          final months = getIt<PhotosService>().timeline.value;
          final cache = <Object, List<JustifiedRow<PhotoItem>>>{};
          for (final month in months) {
            final key = (month.items, width);
            final rows = _cache[key];
            if (rows != null) cache[key] = rows;
          }
          _cache = cache;
          final layout = layoutTimeline(months, width, cache: cache);
          _relayout(layout);
          final entries = layout.entries;
          return Stack(
            children: [
              CustomScrollView(
                controller: _scroll,
                // The scrubber stands in for a scrollbar.
                scrollBehavior: ScrollConfiguration.of(context)
                    .copyWith(scrollbars: false),
                // A screen and a half either side is read before it shows.
                scrollCacheExtent: const ScrollCacheExtent.viewport(1.5),
                slivers: [
                  SliverToBoxAdapter(
                    child: SizedBox(
                      height: widget.headerExtent,
                      child: widget.header,
                    ),
                  ),
                  SliverPadding(
                    padding: EdgeInsets.only(
                      left: widget.gutter,
                      right: widget.gutter + scrubberWidth,
                      bottom: 32,
                    ),
                    sliver: SliverVariedExtentList.builder(
                      itemCount: entries.length,
                      itemExtentBuilder: (index, _) =>
                          index < entries.length ? entries[index].extent : null,
                      itemBuilder: (context, index) =>
                          _entry(context, entries[index]),
                    ),
                  ),
                ],
              ),
              if (months.length > 1)
                Positioned(
                  top: widget.headerExtent,
                  bottom: 16,
                  right: 0,
                  width: scrubberWidth + 8,
                  child: TimelineScrubber(
                    layout: layout,
                    offset: _offset,
                    headerExtent: widget.headerExtent,
                    onJump: _jump,
                  ),
                ),
            ],
          );
        },
      );
    },
  );

  Widget _entry(BuildContext context, TimelineEntry entry) {
    switch (entry) {
      case MonthHeading(:final month, :final first):
        return Padding(
          padding: EdgeInsets.only(top: first ? 0 : timelineSpacing),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.baseline,
            textBaseline: TextBaseline.alphabetic,
            children: [
              Text(monthTitle(month.month), style: nfText(17, weight: 650)),
              const SizedBox(width: 12),
              Text(
                '${month.count} ${month.count == 1 ? 'item' : 'items'}',
                style: NfType.caption,
              ),
            ],
          ),
        );
      case PhotoRow(:final row):
        return Stack(
          children: [
            for (final tile in row.tiles)
              Positioned(
                left: tile.x,
                top: 0,
                width: tile.width,
                height: row.height,
                child: PhotoTile(
                  key: ValueKey(tile.item.key),
                  item: tile.item,
                  onOpen: () => widget.onOpen(tile.item),
                ),
              ),
          ],
        );
      case PendingRow(:final month):
        _want(month);
        return const Padding(
          padding: EdgeInsets.only(bottom: timelineGap),
          child: ColoredBox(color: NfColors.surface),
        );
      case FailedRow(:final month):
        return Align(
          alignment: Alignment.centerLeft,
          child: TextButton(
            onPressed: () => unawaited(
              getIt<PhotosService>().loadMonth(month.month, again: true),
            ),
            child: Text(
              'Couldn’t load this month. Try again',
              style: NfType.small,
            ),
          ),
        );
    }
  }
}

final _now = DateTime.now();

/// "July", or "July 2024" for another year.
String monthTitle(String key) {
  final date = DateTime.tryParse('$key-15');
  if (date == null) return key;
  return DateFormat(date.year == _now.year ? 'MMMM' : 'MMMM y').format(date);
}
