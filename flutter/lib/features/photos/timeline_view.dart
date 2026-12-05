// SPDX-License-Identifier: AGPL-3.0-only
//
// The whole timeline at its full height from the first answer, as on the
// web: a month's photos are read when its rows come near the screen, and as
// months above the screen settle from estimated to real heights, the month
// at the top of the screen holds still. Within a month, photos are grouped
// by day.
//
// With a selection, a long press picks a photo and dragging on picks
// everything it passes, scrolling at the edges; once any are picked a tap
// picks too, and a day's check picks the day.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show ScrollCacheExtent;
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../theme.dart';
import '../../widgets/nf_button.dart';
import 'photo_models.dart';
import 'photo_tile.dart';
import 'scoped_timeline.dart';
import 'scrubber.dart';
import 'selection.dart';
import 'timeline_layout.dart';

/// How near an edge a drag has to be to scroll, and how fast it goes there.
const _edge = 72.0;
const _edgeSpeed = 18.0;

class PhotoTimeline extends StatefulWidget {
  const PhotoTimeline({
    super.key,
    required this.source,
    required this.header,
    required this.headerExtent,
    required this.onOpen,
    required this.gutter,
    this.selection,
    this.picking = false,
    this.canPick,
    this.ownerName,
    this.onDownloadMonth,
    this.bottomInset = 0,
  });

  final ScopedTimeline source;

  /// The page's own heading, scrolled with the photos.
  final Widget header;
  final double headerExtent;
  final void Function(PhotoItem item) onOpen;
  final double gutter;

  /// Where picked photos go; without one nothing can be picked.
  final PhotoSelection? selection;

  /// Picking for something (an album): a tap always picks.
  final bool picking;

  /// Which photos can be picked; the library's by default.
  final bool Function(RemotePhoto photo)? canPick;

  /// Names whoever shared a photo, when it isn't the viewer's.
  final String? Function(String ownerId)? ownerName;

  /// Save a month as a zip, where that's offered.
  final void Function(TimelineMonth month)? onDownloadMonth;

  /// Room left under the last row, for a bar over it.
  final double bottomInset;

  @override
  State<PhotoTimeline> createState() => _PhotoTimelineState();
}

class _PhotoTimelineState extends State<PhotoTimeline> {
  final _scroll = ScrollController();
  final _offset = signal(0.0);
  var _cache = <Object, List<DayRows>>{};
  var _layout = TimelineLayout.empty;
  final _requested = <String>{};

  /// A long press dragging across tiles: where the finger is, and the timer
  /// scrolling while it's near an edge.
  Offset? _dragAt;
  Timer? _edgeScroll;
  double _viewport = 0;
  double _width = 0;

  @override
  void initState() {
    super.initState();
    _scroll.addListener(() => _offset.value = _scroll.offset);
  }

  @override
  void dispose() {
    _edgeScroll?.cancel();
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
      unawaited(widget.source.loadMonth(month.month));
    });
  }

  void _jump(double top) {
    if (!_scroll.hasClients) return;
    final position = _scroll.position;
    _scroll.jumpTo(
      (top + widget.headerExtent).clamp(0.0, position.maxScrollExtent),
    );
  }

  bool _pickable(PhotoItem item) =>
      item is RemotePhoto && (widget.canPick?.call(item) ?? true);

  /// The photo under [local] (in this widget), if it can be picked.
  RemotePhoto? _photoAt(Offset local) {
    final scroll = _scroll.hasClients ? _scroll.offset : 0.0;
    final item = itemAt(
      _layout,
      Offset(local.dx - widget.gutter, local.dy + scroll - widget.headerExtent),
    );
    return item is RemotePhoto && _pickable(item) ? item : null;
  }

  void _tap(PhotoItem item) {
    final selection = widget.selection;
    if (selection != null &&
        _pickable(item) &&
        (widget.picking || selection.active.value)) {
      selection.toggle(
        (item as RemotePhoto).workId,
        widget.source.order.value,
        range: HardwareKeyboard.instance.isShiftPressed,
      );
      return;
    }
    if (selection != null && selection.active.value) return;
    widget.onOpen(item);
  }

  void _pick(RemotePhoto photo) => widget.selection?.toggle(
    photo.workId,
    widget.source.order.value,
    range: HardwareKeyboard.instance.isShiftPressed,
  );

  void _dragStart(LongPressStartDetails details) {
    // Not from the scrubber, beside the photos.
    if (details.localPosition.dx > _width + widget.gutter) return;
    final photo = _photoAt(details.localPosition);
    final selection = widget.selection;
    if (photo == null || selection == null) return;
    unawaited(HapticFeedback.selectionClick());
    selection.startDrag(photo.workId);
    _dragAt = details.localPosition;
  }

  void _dragMove(LongPressMoveUpdateDetails details) {
    if (_dragAt == null) return;
    _dragAt = details.localPosition;
    _dragOver();
    final y = details.localPosition.dy;
    final nearEdge = y < _edge || y > _viewport - _edge;
    if (nearEdge && _edgeScroll == null) {
      _edgeScroll = Timer.periodic(
        const Duration(milliseconds: 16),
        (_) => _scrollAtEdge(),
      );
    } else if (!nearEdge) {
      _edgeScroll?.cancel();
      _edgeScroll = null;
    }
  }

  void _scrollAtEdge() {
    final at = _dragAt;
    if (at == null || !_scroll.hasClients) return;
    final position = _scroll.position;
    final by = at.dy < _edge
        ? -_edgeSpeed * (1 - at.dy / _edge).clamp(0.2, 1.0)
        : _edgeSpeed * (1 - (_viewport - at.dy) / _edge).clamp(0.2, 1.0);
    final to = (_scroll.offset + by).clamp(0.0, position.maxScrollExtent);
    if (to == _scroll.offset) return;
    _scroll.jumpTo(to);
    _dragOver();
  }

  void _dragOver() {
    final at = _dragAt;
    final selection = widget.selection;
    if (at == null || selection == null) return;
    final photo = _photoAt(at);
    if (photo != null) {
      selection.dragTo(photo.workId, widget.source.order.value);
    }
  }

  void _dragEnd() {
    _dragAt = null;
    _edgeScroll?.cancel();
    _edgeScroll = null;
    widget.selection?.endDrag();
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      _viewport = constraints.maxHeight;
      final width = _width =
          constraints.maxWidth - widget.gutter * 2 - scrubberWidth;
      final list = SignalBuilder(
        builder: (context) {
          final months = widget.source.timeline.value;
          final cache = <Object, List<DayRows>>{};
          for (final month in months) {
            final key = (month.items, width);
            final days = _cache[key];
            if (days != null) cache[key] = days;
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
                      bottom: 32 + widget.bottomInset,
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
                  bottom: 16 + widget.bottomInset,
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
      if (widget.selection == null) return list;
      return GestureDetector(
        onLongPressStart: _dragStart,
        onLongPressMoveUpdate: _dragMove,
        onLongPressEnd: (_) => _dragEnd(),
        onLongPressCancel: _dragEnd,
        child: list,
      );
    },
  );

  Widget _entry(BuildContext context, TimelineEntry entry) {
    switch (entry) {
      case MonthHeading(:final month, :final first):
        final download = widget.onDownloadMonth;
        return Padding(
          padding: EdgeInsets.only(top: first ? 0 : timelineSpacing),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Text(monthTitle(month.month), style: nfText(17, weight: 650)),
              const SizedBox(width: 12),
              Text(
                '${month.count} ${month.count == 1 ? 'item' : 'items'}',
                style: NfType.caption,
              ),
              const Spacer(),
              if (download != null)
                NfIconButton(
                  icon: PhosphorIconsRegular.fileZip,
                  label: 'Download ${monthTitle(month.month)} as a zip',
                  size: 34,
                  iconSize: 18,
                  color: NfColors.text3,
                  onPressed: () => download(month),
                ),
            ],
          ),
        );
      case DayHeading(:final day, :final ids, :final first):
        return Padding(
          padding: EdgeInsets.only(top: first ? 0 : daySpacing),
          child: _DayRow(day: day, ids: ids, selection: widget.selection),
        );
      case PhotoRow(:final row):
        final selection = widget.selection;
        return SignalBuilder(
          builder: (context) {
            final selecting =
                selection != null && (widget.picking || selection.active.value);
            return Stack(
              children: [
                for (final tile in row.tiles)
                  Positioned(
                    left: tile.x,
                    top: 0,
                    width: tile.width,
                    height: row.height,
                    child: _tile(tile.item, selection, selecting),
                  ),
              ],
            );
          },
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
            onPressed: () =>
                unawaited(widget.source.loadMonth(month.month, again: true)),
            child: Text(
              'Couldn’t load this month. Try again',
              style: NfType.small,
            ),
          ),
        );
    }
  }

  Widget _tile(PhotoItem item, PhotoSelection? selection, bool selecting) {
    final photo = item is RemotePhoto ? item : null;
    final pickable = selection != null && _pickable(item);
    return PhotoTile(
      key: ValueKey(item.key),
      item: item,
      onOpen: () => _tap(item),
      selecting: selecting,
      selected: photo != null && (selection?.has(photo.workId) ?? false),
      onPick: pickable ? () => _pick(photo!) : null,
      owner: photo == null ? null : widget.ownerName?.call(photo.ownerId),
    );
  }
}

/// A day's heading, with its check while picking.
class _DayRow extends StatelessWidget {
  const _DayRow({required this.day, required this.ids, this.selection});

  final String day;
  final List<String> ids;
  final PhotoSelection? selection;

  @override
  Widget build(BuildContext context) {
    final title = Text(
      dayTitle(day),
      style: nfText(13.5, weight: 600, color: NfColors.text2),
    );
    final selection = this.selection;
    if (selection == null || ids.isEmpty) {
      return Align(alignment: Alignment.centerLeft, child: title);
    }
    return SignalBuilder(
      builder: (context) {
        final active = selection.active.value;
        final all = active && ids.every(selection.ids.value.contains);
        return Row(
          children: [
            AnimatedSize(
              duration: NfMotion.fast,
              curve: NfMotion.easeOut,
              child: active
                  ? Padding(
                      padding: const EdgeInsets.only(right: 4),
                      child: NfIconButton(
                        icon: all
                            ? PhosphorIconsFill.checkCircle
                            : PhosphorIconsRegular.circle,
                        label:
                            '${all ? 'Unselect' : 'Select'} '
                            '${dayTitle(day)}',
                        size: 30,
                        iconSize: 20,
                        color: all ? NfColors.accent : NfColors.text3,
                        onPressed: () => selection.toggleAll(ids),
                      ),
                    )
                  : const SizedBox.shrink(),
            ),
            title,
          ],
        );
      },
    );
  }
}

final _now = DateTime.now();

/// "July", or "July 2024" for another year.
String monthTitle(String key) {
  final date = DateTime.tryParse('$key-15');
  if (date == null) return key;
  return DateFormat(date.year == _now.year ? 'MMMM' : 'MMMM y').format(date);
}

/// "Sat, Jul 5", or "Sat, Jul 5, 2024" for another year.
String dayTitle(String key) {
  final date = DateTime.tryParse(key);
  if (date == null) return key;
  return DateFormat(date.year == _now.year ? 'EEE, MMM d' : 'EEE, MMM d, y')
      .format(date);
}
