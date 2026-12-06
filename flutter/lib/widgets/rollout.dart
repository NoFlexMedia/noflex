// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:math';

import 'package:flutter/widgets.dart';

import '../theme.dart';

/// A list rolling out as it appears, as the web's `.stagger` does: each
/// [RolloutItem] under it fades up into place a step after the one before.
///
/// The clock starts when this mounts, not when an item does, so an item a lazy
/// list builds later (scrolled to, or back into view) is simply there, as the
/// web's would long since have finished. Put one around a page's content as it
/// replaces the page's skeleton, and give it a new key to roll out again, as a
/// season does when it changes.
///
/// A paged list passes its [length]: a page appended to it rolls out on its
/// own, counting from that page's first item.
class Rollout extends StatefulWidget {
  const Rollout({super.key, required this.child, this.length});

  final Widget child;
  final int? length;

  /// Brings the item around [context] to rest at once. A card calls it as it
  /// opens its page: a page covering the list stops its clock, and the poster
  /// flying back on Back would land on a card still part-way in.
  static void settle(BuildContext context) =>
      context.findAncestorStateOfType<_RolloutItemState>()?._settle();

  @override
  State<Rollout> createState() => _RolloutState();
}

class _RolloutState extends State<Rollout> with SingleTickerProviderStateMixin {
  /// How long the last item waits and fades: past it, a wave is over.
  static final _window =
      NfMotion.staggerStep * NfMotion.staggerCap + NfMotion.slow;

  /// Frame time, not wall time, and only while the list is shown: an item
  /// built behind another page hasn't had its turn yet.
  late final _ticker = createTicker(_tick);
  var _ran = Duration.zero;
  var _now = Duration.zero;

  /// Each page's first index and when it arrived, oldest first.
  final _waves = <(int, Duration)>[(0, Duration.zero)];

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // With nothing to time, no frames to spend timing it.
    if (_ran == Duration.zero && !_ticker.isActive) {
      if (!MediaQuery.disableAnimationsOf(context)) unawaited(_ticker.start());
    }
  }

  void _tick(Duration elapsed) {
    _now = _ran + elapsed;
    if (_now - _waves.last.$2 < _window) return;
    _ran = _now;
    _ticker.stop();
  }

  @override
  void didUpdateWidget(Rollout oldWidget) {
    super.didUpdateWidget(oldWidget);
    final length = widget.length;
    final was = oldWidget.length;
    if (length == null || was == null || length == was) return;
    if (length < was) {
      _waves.removeWhere((wave) => wave.$1 > 0 && wave.$1 >= length);
      return;
    }
    _waves.add((was, _now));
    if (!_ticker.isActive) unawaited(_ticker.start());
  }

  @override
  void dispose() {
    _ticker.dispose();
    super.dispose();
  }

  /// Item [index]'s place in its page, and how long ago that page arrived.
  (int, Duration) _timing(int index) {
    final (start, at) = _waves.lastWhere((wave) => wave.$1 <= index);
    return (index - start, _now - at);
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

/// One item of a [Rollout], the [index]th in its list. Outside one it rolls out
/// from when it mounts.
class RolloutItem extends StatefulWidget {
  const RolloutItem({super.key, required this.index, required this.child});

  final int index;
  final Widget child;

  @override
  State<RolloutItem> createState() => _RolloutItemState();
}

class _RolloutItemState extends State<RolloutItem>
    with SingleTickerProviderStateMixin {
  AnimationController? _controller;
  CurvedAnimation? _curve;
  Animation<double> _progress = kAlwaysCompleteAnimation;
  var _timed = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final still = MediaQuery.disableAnimationsOf(context);
    if (_timed) {
      if (still) _settle();
      return;
    }
    _timed = true;
    if (still) return;
    final (place, since) =
        context.findAncestorStateOfType<_RolloutState>()?._timing(
          widget.index,
        ) ??
        (widget.index, Duration.zero);
    final delay = NfMotion.staggerStep * min(place, NfMotion.staggerCap);
    final total = delay + NfMotion.slow;
    if (since >= total) return;
    final controller = _controller = AnimationController(
      vsync: this,
      duration: total,
    );
    _progress = _curve = CurvedAnimation(
      parent: controller,
      curve: Interval(
        delay.inMicroseconds / total.inMicroseconds,
        1,
        curve: NfMotion.easeOut,
      ),
    );
    controller.forward(from: since.inMicroseconds / total.inMicroseconds);
  }

  void _settle() => _controller?.value = 1;

  @override
  void dispose() {
    _curve?.dispose();
    _controller?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => FadeTransition(
    opacity: _progress,
    child: _Rise(progress: _progress, child: widget.child),
  );
}

class _Rise extends AnimatedWidget {
  const _Rise({required Animation<double> progress, required this.child})
    : super(listenable: progress);

  final Widget child;

  @override
  Widget build(BuildContext context) => Transform.translate(
    offset: Offset(
      0,
      NfMotion.rise * (1 - (listenable as Animation<double>).value),
    ),
    child: child,
  );
}
