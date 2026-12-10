// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's seek bar, in the docked bar and Now playing: the track's waveform,
// its peaks as the outline and its RMS as the denser body, what's played in
// the accent and what's read ahead dimmer. Until the waveform arrives (or
// when there's none) it's a plain bar, which the waveform grows out of.
// Dragging scrubs, with the time in a bubble over the finger and a tick
// under it on phones; the seek lands on release.

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../theme.dart';
import '../../../utils/format.dart';
import '../waveform.dart';

/// How far a semantic increase or decrease moves.
const _semanticStep = 10000;

/// Ticks a drag passes across the whole bar, one haptic each.
const _ticks = 24;

class WaveformBar extends StatefulWidget {
  const WaveformBar({
    super.key,
    required this.waveform,
    required this.positionMs,
    required this.durationMs,
    required this.bufferedMs,
    this.onSeek,
    this.onScrub,
    this.height = 44,
    this.compact = false,
  });

  final Waveform? waveform;
  final int positionMs;
  final int durationMs;
  final int bufferedMs;

  /// Where a drag or tap let go; null for a bar that only shows.
  final ValueChanged<int>? onSeek;

  /// Where a drag is now, or null as it ends, for times drawn elsewhere.
  final ValueChanged<int?>? onScrub;
  final double height;

  /// The docked bar's strip: thinner bars, and only a drag seeks, so a tap
  /// still opens Now playing.
  final bool compact;

  @override
  State<WaveformBar> createState() => _WaveformBarState();
}

class _WaveformBarState extends State<WaveformBar>
    with TickerProviderStateMixin {
  /// 0 while plain, 1 once the waveform has grown out of the bar; linear,
  /// as each column eases on its own.
  late final _reveal = AnimationController(
    vsync: this,
    // Long enough to read as a wave crossing the bar rather than a pop.
    duration: const Duration(milliseconds: 1100),
    value: widget.waveform == null ? 0 : 1,
  );

  /// The bubble springing out of the drag point.
  late final _bubble = AnimationController(
    vsync: this,
    duration: NfMotion.slow,
    reverseDuration: NfMotion.fast,
  );
  late final _bubbleSize = CurvedAnimation(
    parent: _bubble,
    curve: NfMotion.spring,
    reverseCurve: NfMotion.easeOut.flipped,
  );

  final _portal = OverlayPortalController();
  final _link = LayerLink();

  /// The drag's place, in ms; null when not dragging.
  final _scrub = signal<int?>(null);
  var _lastTick = -1;

  bool get _still => MediaQuery.disableAnimationsOf(context);

  bool get _haptic =>
      !kIsWeb &&
      (defaultTargetPlatform == TargetPlatform.android ||
          defaultTargetPlatform == TargetPlatform.iOS);

  @override
  void didUpdateWidget(WaveformBar old) {
    super.didUpdateWidget(old);
    final now = widget.waveform;
    if (identical(now, old.waveform)) return;
    if (now == null) {
      _reveal.value = 0;
    } else if (_still) {
      _reveal.value = 1;
    } else {
      unawaited(_reveal.forward(from: 0));
    }
  }

  @override
  void dispose() {
    _bubbleSize.dispose();
    _bubble.dispose();
    _reveal.dispose();
    super.dispose();
  }

  int _msAt(double dx, double width) {
    if (width <= 0) return 0;
    return ((dx / width).clamp(0.0, 1.0) * widget.durationMs).round();
  }

  void _move(double dx, double width) {
    final ms = _msAt(dx, width);
    _scrub.value = ms;
    widget.onScrub?.call(ms);
    final tick = (ms * _ticks / math.max(widget.durationMs, 1)).floor();
    if (tick != _lastTick) {
      _lastTick = tick;
      if (_haptic) unawaited(HapticFeedback.selectionClick());
    }
  }

  void _start(double dx, double width) {
    _lastTick = -1;
    _move(dx, width);
    _portal.show();
    if (_still) {
      _bubble.value = 1;
    } else {
      unawaited(_bubble.forward());
    }
  }

  void _end() {
    final ms = _scrub.peek();
    _scrub.value = null;
    widget.onScrub?.call(null);
    if (ms != null) widget.onSeek?.call(ms);
    if (_still) {
      _bubble.value = 0;
      _portal.hide();
    } else {
      unawaited(
        _bubble.reverse().then((_) {
          if (mounted && _scrub.peek() == null) _portal.hide();
        }),
      );
    }
  }

  void _cancel() {
    _scrub.value = null;
    widget.onScrub?.call(null);
    _bubble.value = 0;
    _portal.hide();
  }

  void _step(int by) {
    final seek = widget.onSeek;
    if (seek == null || widget.durationMs <= 0) return;
    seek((widget.positionMs + by).clamp(0, widget.durationMs));
  }

  @override
  Widget build(BuildContext context) {
    final length = widget.durationMs;
    final seekable = widget.onSeek != null && length > 0;
    return LayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.maxWidth;
        final bar = SizedBox(
          height: widget.height,
          width: double.infinity,
          child: SignalBuilder(
            builder: (context) {
              final scrub = _scrub.value;
              return AnimatedBuilder(
                animation: _reveal,
                builder: (context, _) => CustomPaint(
                  painter: WaveformPainter(
                    waveform: widget.waveform,
                    reveal: _reveal.value,
                    playedMs: scrub ?? widget.positionMs,
                    bufferedMs: widget.bufferedMs,
                    durationMs: length,
                    compact: widget.compact,
                    scrubbing: scrub != null,
                  ),
                ),
              );
            },
          ),
        );
        final shown = _scrub.peek() ?? widget.positionMs;
        return Semantics(
          slider: true,
          label: 'Seek',
          value: '${timecode(shown)} of ${timecode(length)}',
          increasedValue: timecode(
            (shown + _semanticStep).clamp(0, math.max(length, 0)),
          ),
          decreasedValue: timecode(
            (shown - _semanticStep).clamp(0, math.max(length, 0)),
          ),
          onIncrease: seekable ? () => _step(_semanticStep) : null,
          onDecrease: seekable ? () => _step(-_semanticStep) : null,
          child: OverlayPortal(
            controller: _portal,
            overlayChildBuilder: (_) => _bubbleFor(width),
            child: CompositedTransformTarget(
              link: _link,
              child: !seekable
                  ? bar
                  : GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onHorizontalDragStart: (d) =>
                          _start(d.localPosition.dx, width),
                      onHorizontalDragUpdate: (d) =>
                          _move(d.localPosition.dx, width),
                      onHorizontalDragEnd: (_) => _end(),
                      onHorizontalDragCancel: _cancel,
                      onTapDown: widget.compact
                          ? null
                          : (d) => _start(d.localPosition.dx, width),
                      onTapUp: widget.compact ? null : (_) => _end(),
                      onTapCancel: widget.compact ? null : _cancel,
                      child: bar,
                    ),
            ),
          ),
        );
      },
    );
  }

  /// The time under the finger, over the bar where the finger is.
  Widget _bubbleFor(double width) => SignalBuilder(
    builder: (context) {
      final ms = _scrub.value ?? widget.positionMs;
      final length = math.max(widget.durationMs, 1);
      final x = (ms / length * width)
          .clamp(28.0, math.max(28.0, width - 28.0))
          .toDouble();
      final style = nfText(
        12.5,
        weight: 650,
        color: NfColors.bg,
        height: 1,
        features: NfType.tabular,
      );
      return Positioned(
        left: 0,
        top: 0,
        child: CompositedTransformFollower(
          link: _link,
          offset: Offset(x, -8),
          child: FractionalTranslation(
            translation: const Offset(-0.5, -1),
            child: IgnorePointer(
              child: ScaleTransition(
                scale: _bubbleSize,
                alignment: Alignment.bottomCenter,
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 6,
                  ),
                  decoration: BoxDecoration(
                    color: NfColors.text,
                    borderRadius: BorderRadius.circular(NfRadii.pill),
                    boxShadow: const [
                      BoxShadow(color: Color(0x66000000), blurRadius: 12),
                    ],
                  ),
                  child: Text(timecode(ms), style: style),
                ),
              ),
            ),
          ),
        ),
      );
    },
  );
}

/// Paints the bar: plain while [reveal] is 0, the waveform grown out of it
/// at 1, left to right in between.
class WaveformPainter extends CustomPainter {
  const WaveformPainter({
    required this.waveform,
    required this.reveal,
    required this.playedMs,
    required this.bufferedMs,
    required this.durationMs,
    this.compact = false,
    this.scrubbing = false,
  });

  final Waveform? waveform;
  final double reveal;
  final int playedMs;
  final int bufferedMs;
  final int durationMs;
  final bool compact;
  final bool scrubbing;

  static const _played = NfColors.accent;
  static const _buffered = Color(0x8CF4F5F1);
  static const _rest = Color(0x3DF4F5F1);

  /// The pitch of one column and its bar's width.
  double get _pitch => compact ? 3 : 4;
  double get _barWidth => compact ? 2 : 2.5;

  @override
  void paint(Canvas canvas, Size size) {
    final length = math.max(durationMs, 1);
    final playedX = (playedMs / length).clamp(0.0, 1.0) * size.width;
    final bufferedX =
        (math.max(bufferedMs, playedMs) / length).clamp(0.0, 1.0) * size.width;
    final mid = size.height / 2;
    final plain = compact ? 2.0 : 4.0;

    void layer(Color color, double right) {
      if (right <= 0) return;
      canvas
        ..save()
        ..clipRect(Rect.fromLTRB(0, 0, right, size.height));
      _paintShape(canvas, size, color, plain, mid);
      canvas.restore();
    }

    layer(_rest, size.width);
    layer(_buffered, bufferedX);
    layer(_played, playedX);

    if (scrubbing) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromCenter(
            center: Offset(playedX, mid),
            width: 2,
            height: size.height,
          ),
          const Radius.circular(1),
        ),
        Paint()..color = NfColors.text,
      );
    }
  }

  void _paintShape(
    Canvas canvas,
    Size size,
    Color color,
    double plain,
    double mid,
  ) {
    final wave = waveform;
    // The plain bar fades as the waveform grows out of it.
    final lineAlpha = wave == null ? 1.0 : 1 - reveal;
    if (lineAlpha > 0) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(0, mid - plain / 2, size.width, plain),
          Radius.circular(plain / 2),
        ),
        Paint()..color = color.withValues(alpha: color.a * lineAlpha),
      );
    }
    if (wave == null || reveal <= 0) return;
    final count = (size.width / _pitch).floor();
    if (count <= 0) return;
    final cols = wave.columns(
      count,
      durationMs > 0 ? durationMs : wave.durationMs,
    );
    final reach = size.height / 2;
    final outline = Paint()
      ..color = color.withValues(alpha: color.a * 0.45)
      ..strokeWidth = _barWidth
      ..strokeCap = StrokeCap.round;
    final body = Paint()
      ..color = color
      ..strokeWidth = _barWidth
      ..strokeCap = StrokeCap.round;
    final floor = plain / 2;
    final gap = (size.width - count * _pitch) / 2;
    for (var c = 0; c < count; c++) {
      // Each column grows a little after the one to its left, easing out.
      final at = c / count;
      final grown = Curves.easeOutCubic.transform(
        (reveal * 1.6 - at * 0.6).clamp(0.0, 1.0),
      );
      if (grown <= 0) continue;
      final x = gap + c * _pitch + _pitch / 2;
      final peak = math.max(floor, cols.peaks[c] * reach - _barWidth / 2);
      final rms = math.max(floor, cols.rms[c] * reach - _barWidth / 2);
      final p = floor + (peak - floor) * grown;
      final r = floor + (rms - floor) * grown;
      canvas
        ..drawLine(Offset(x, mid - p), Offset(x, mid + p), outline)
        ..drawLine(Offset(x, mid - r), Offset(x, mid + r), body);
    }
  }

  @override
  bool shouldRepaint(WaveformPainter old) =>
      !identical(old.waveform, waveform) ||
      old.reveal != reveal ||
      old.playedMs != playedMs ||
      old.bufferedMs != bufferedMs ||
      old.durationMs != durationMs ||
      old.compact != compact ||
      old.scrubbing != scrubbing;
}
