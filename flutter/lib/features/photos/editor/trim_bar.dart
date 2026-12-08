// SPDX-License-Identifier: AGPL-3.0-only
//
// A video with the span it keeps marked on a track below it, as the web's
// `TrimBar.svelte`: drag either end, and play only what's kept. Its poster
// shows until it plays.

import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../services/tokens.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../player/video_surface.dart';
import '../photo_tile.dart';
import 'recipe.dart';

/// The shortest span a trim keeps.
const minTrimMs = 300;

/// [trim] with one end moved to [ms] in a video [durationMs] long; keeping
/// everything is no trim at all.
Trim? movedTrim(
  Trim? trim, {
  required bool start,
  required int ms,
  required int durationMs,
}) {
  final from = trim?.startMs ?? 0;
  final to = trim?.endMs ?? durationMs;
  var nextStart = from, nextEnd = to;
  if (start) {
    nextStart = ms.clamp(0, math.max(0, to - minTrimMs));
  } else {
    nextEnd = ms.clamp(math.min(durationMs, from + minTrimMs), durationMs);
  }
  final whole = nextStart <= 0 && nextEnd >= durationMs - 1;
  if (whole) return null;
  return Trim(nextStart, nextEnd >= durationMs - 1 ? null : nextEnd);
}

String _clock(int ms) {
  final seconds = math.max(0, ms) / 1000;
  final minutes = seconds ~/ 60;
  return '$minutes:${(seconds % 60).toStringAsFixed(1).padLeft(4, '0')}';
}

class TrimBar extends StatefulWidget {
  const TrimBar({
    super.key,
    required this.url,
    required this.trim,
    required this.onChange,
    required this.onCommit,
    this.poster,
  });

  final String url;
  final String? poster;
  final Trim? trim;
  final ValueChanged<Trim?> onChange;
  final VoidCallback onCommit;

  @override
  State<TrimBar> createState() => _TrimBarState();
}

class _TrimBarState extends State<TrimBar> {
  late final Player _player;
  VideoController? _video;
  final _handle = signal<int?>(null);
  final _duration = signal(0);
  final _position = signal(0);
  final _playing = signal(false);
  final _started = signal(false);
  final _subscriptions = <StreamSubscription<Object?>>[];
  bool? _dragging;

  int get _start => widget.trim?.startMs ?? 0;
  int get _end => widget.trim?.endMs ?? _duration.value;

  @override
  void initState() {
    super.initState();
    _player = Player(
      configuration: const PlayerConfiguration(title: 'NoFlex trim'),
    );
    if (nativeVideo) {
      unawaited(
        VideoSurface.attach(_player.platform as NativePlayer).then((surface) {
          if (mounted) _handle.value = surface.handle;
        }),
      );
    } else {
      _video = VideoController(_player);
    }
    // The seam: the player's streams become signals here.
    _subscriptions
      ..add(
        _player.stream.duration.listen((duration) {
          _duration.value = duration.inMilliseconds;
          if (_position.peek() < _start) unawaited(_seek(_start));
        }),
      )
      ..add(
        _player.stream.position.listen((position) {
          _position.value = position.inMilliseconds;
          // Only the kept span plays.
          if (_playing.peek() && position.inMilliseconds >= _end - 20) {
            unawaited(_player.pause());
            unawaited(_seek(_start));
          }
        }),
      )
      ..add(
        _player.stream.playing.listen((playing) {
          _playing.value = playing;
          if (playing) _started.value = true;
        }),
      );
    unawaited(
      _player.open(
        Media(getIt<TokenStore>().absolute(widget.url)),
        play: false,
      ),
    );
  }

  @override
  void dispose() {
    for (final subscription in _subscriptions) {
      unawaited(subscription.cancel());
    }
    unawaited(_player.dispose());
    super.dispose();
  }

  Future<void> _seek(int ms) => _player.seek(Duration(milliseconds: ms));

  Future<void> _toggle() async {
    if (_playing.value) {
      await _player.pause();
      return;
    }
    final at = _position.value;
    if (at < _start || at >= _end - 50) await _seek(_start);
    await _player.play();
  }

  void _set({required bool start, required int ms}) {
    final duration = _duration.value;
    if (duration <= 0) return;
    final next = movedTrim(
      widget.trim,
      start: start,
      ms: ms,
      durationMs: duration,
    );
    widget.onChange(next);
    unawaited(_seek(start ? next?.startMs ?? 0 : next?.endMs ?? duration));
  }

  @override
  Widget build(BuildContext context) => Column(
    children: [
      Expanded(
        child: ClipRRect(
          borderRadius: BorderRadius.circular(NfRadii.s),
          child: ColoredBox(
            color: Colors.black,
            child: GestureDetector(
              onTap: () => unawaited(_toggle()),
              child: SignalBuilder(
                builder: (context) {
                  final video = _video;
                  final handle = _handle.value;
                  return Stack(
                    fit: StackFit.expand,
                    children: [
                      if (video != null)
                        Video(controller: video, controls: NoVideoControls)
                      else if (handle != null)
                        NativePicture(handle: handle),
                      if (!_started.value && widget.poster != null)
                        Image(
                          image: photoImage(widget.poster!),
                          fit: BoxFit.contain,
                          errorBuilder: (_, _, _) => const SizedBox.shrink(),
                        ),
                    ],
                  );
                },
              ),
            ),
          ),
        ),
      ),
      const SizedBox(height: 14),
      SignalBuilder(
        builder: (context) {
          final duration = _duration.value;
          final start = _start, end = _end;
          final track = LayoutBuilder(
            builder: (context, constraints) {
              final width = constraints.maxWidth;
              double x(int ms) => duration <= 0 ? 0 : ms / duration * width;
              int at(double dx) =>
                  (dx / width * duration).round().clamp(0, duration);
              return GestureDetector(
                behavior: HitTestBehavior.opaque,
                onHorizontalDragStart: (details) {
                  if (duration <= 0) return;
                  final dx = details.localPosition.dx;
                  _dragging = (dx - x(start)).abs() <= (dx - x(end)).abs();
                  unawaited(_player.pause());
                },
                onHorizontalDragUpdate: (details) {
                  final which = _dragging;
                  if (which == null) return;
                  _set(start: which, ms: at(details.localPosition.dx));
                },
                onHorizontalDragEnd: (_) {
                  if (_dragging == null) return;
                  _dragging = null;
                  widget.onCommit();
                },
                child: SizedBox(
                  height: 44,
                  child: Stack(
                    clipBehavior: Clip.none,
                    children: [
                      Positioned.fill(
                        child: DecoratedBox(
                          decoration: BoxDecoration(
                            color: NfColors.surface2,
                            borderRadius: BorderRadius.circular(10),
                          ),
                        ),
                      ),
                      Positioned(
                        left: x(start),
                        width: math.max(0, x(end) - x(start)),
                        top: 0,
                        bottom: 0,
                        child: DecoratedBox(
                          decoration: BoxDecoration(
                            color: NfColors.accentSoft,
                            border: Border.all(
                              color: NfColors.accent,
                              width: 2,
                            ),
                            borderRadius: BorderRadius.circular(10),
                          ),
                        ),
                      ),
                      Positioned(
                        left: x(_position.value) - 1,
                        top: 4,
                        bottom: 4,
                        width: 2,
                        child: const ColoredBox(color: NfColors.text),
                      ),
                      for (final (ms, label) in [
                        (start, 'Start'),
                        (end, 'End'),
                      ])
                        Positioned(
                          left: x(ms) - 11,
                          top: 0,
                          bottom: 0,
                          width: 22,
                          child: Semantics(
                            slider: true,
                            label: label,
                            value: _clock(ms),
                            child: Center(
                              child: Container(
                                width: 6,
                                height: 22,
                                decoration: BoxDecoration(
                                  color: NfColors.accent,
                                  borderRadius: BorderRadius.circular(3),
                                  boxShadow: const [
                                    BoxShadow(
                                      color: Color(0x80000000),
                                      blurRadius: 4,
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
              );
            },
          );
          return Row(
            children: [
              NfIconButton(
                icon: _playing.value
                    ? PhosphorIconsFill.pause
                    : PhosphorIconsFill.play,
                label: _playing.value ? 'Pause' : 'Play the kept part',
                background: NfColors.surface2,
                onPressed: () => unawaited(_toggle()),
              ),
              const SizedBox(width: 14),
              Expanded(child: track),
              const SizedBox(width: 14),
              Text(
                '${_clock(start)} – ${_clock(end)} · ${_clock(end - start)}',
                style: nfText(
                  13,
                  color: NfColors.text2,
                ).copyWith(fontFeatures: NfType.tabular),
              ),
            ],
          );
        },
      ),
    ],
  );
}
