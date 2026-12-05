// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos chosen on a timeline for acting on together, as the web's
// `lib/photos/selection.svelte.ts`, plus a long press dragged across tiles:
// everything between where it started and where the finger is, as Google
// Photos does.

import 'package:signals_flutter/signals_flutter.dart';

class PhotoSelection {
  final ids = signal<Set<String>>(const {});
  late final size = computed(() => ids.value.length);
  late final active = computed(() => ids.value.isNotEmpty);

  /// Where a range starts: the last photo picked on its own.
  String? _anchor;

  /// While dragging: what was picked before it began, where it began, and
  /// whether it picks (from an unpicked photo) or unpicks.
  Set<String>? _before;
  String? _from;
  var _picking = true;

  bool has(String id) => ids.value.contains(id);
  bool get dragging => _before != null;

  /// Pick or unpick one photo. With [range], everything between the last
  /// one picked and this one in [order] (the timeline as read) is picked.
  void toggle(String id, List<String> order, {bool range = false}) {
    final next = {...ids.value};
    final from = _anchor == null ? -1 : order.indexOf(_anchor!);
    final to = order.indexOf(id);
    if (range && from != -1 && to != -1) {
      next.addAll(_between(order, from, to));
    } else if (!next.remove(id)) {
      next.add(id);
    }
    _anchor = id;
    ids.value = next;
  }

  /// Pick all of [group] (a day), or unpick it when it's all picked.
  void toggleAll(List<String> group) {
    final next = {...ids.value};
    if (group.every(next.contains)) {
      next.removeAll(group);
    } else {
      next.addAll(group);
    }
    ids.value = next;
  }

  /// A long press on [id]: it's picked, or unpicked if it was, and dragging
  /// on does the same to everything it passes.
  void startDrag(String id) {
    _before = ids.value;
    _from = id;
    _picking = !ids.value.contains(id);
    _anchor = id;
    ids.value = _picking ? {...ids.value, id} : ({...ids.value}..remove(id));
  }

  /// The finger is over [id]: everything from where it started to here
  /// takes the drag's side, and whatever it passed and came back from is as
  /// it was before.
  void dragTo(String id, List<String> order) {
    final before = _before;
    final from = _from;
    if (before == null || from == null) return;
    final start = order.indexOf(from);
    final end = order.indexOf(id);
    if (start == -1 || end == -1) return;
    final range = _between(order, start, end);
    ids.value = _picking
        ? {...before, ...range}
        : ({...before}..removeAll(range));
  }

  void endDrag() {
    _before = null;
    _from = null;
  }

  /// Forget [gone], which have left the view.
  void forget(Iterable<String> gone) {
    final next = {...ids.value}..removeAll(gone);
    if (next.length != ids.value.length) ids.value = next;
  }

  void clear() {
    ids.value = const {};
    _anchor = null;
    endDrag();
  }

  static Iterable<String> _between(List<String> order, int a, int b) =>
      order.sublist(a < b ? a : b, (a < b ? b : a) + 1);
}
