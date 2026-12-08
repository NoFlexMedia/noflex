// SPDX-License-Identifier: AGPL-3.0-only
//
// A short clip playing silently in place: a motion photo's or Live Photo's,
// or an AVIF animation, which Flutter can't decode itself. It has a player of
// its own rather than the app's, so it never takes over what's playing.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/tokens.dart';
import '../player/video_surface.dart';

class ClipView extends StatefulWidget {
  const ClipView({
    super.key,
    required this.url,
    this.loop = false,
    this.onEnded,
    this.fit = BoxFit.contain,
  });

  /// A signed `/photos/assets/...` path, or any URL mpv opens.
  final String url;
  final bool loop;

  /// Played through once, without [loop].
  final VoidCallback? onEnded;
  final BoxFit fit;

  @override
  State<ClipView> createState() => _ClipViewState();
}

class _ClipViewState extends State<ClipView> {
  late final Player _player;
  VideoController? _video;
  final _handle = signal<int?>(null);

  /// The first frame is up, so the clip can fade in over the still.
  final _showing = signal(false);

  /// The clip's shape, once it's known: the picture goes on black of
  /// exactly that shape, since the texture's alpha isn't to be trusted.
  final _aspect = signal<double?>(null);
  final _subscriptions = <StreamSubscription<Object?>>[];

  @override
  void initState() {
    super.initState();
    _player = Player(
      configuration: const PlayerConfiguration(
        muted: true,
        title: 'NoFlex clip',
      ),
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
    // The seam: the player's streams become signals and callbacks here.
    _subscriptions
      ..add(
        _player.stream.width.listen((width) {
          if ((width ?? 0) > 0) _showing.value = true;
          _measure();
        }),
      )
      ..add(_player.stream.height.listen((_) => _measure()))
      ..add(
        _player.stream.completed.listen((done) {
          if (done && !widget.loop) widget.onEnded?.call();
        }),
      );
    unawaited(_open());
  }

  void _measure() {
    final width = _player.state.width ?? 0, height = _player.state.height ?? 0;
    if (width > 0 && height > 0) _aspect.value = width / height;
  }

  Future<void> _open() async {
    await _player.setVolume(0);
    await _player.setPlaylistMode(
      widget.loop ? PlaylistMode.single : PlaylistMode.none,
    );
    await _player.open(Media(getIt<TokenStore>().absolute(widget.url)));
  }

  @override
  void didUpdateWidget(ClipView old) {
    super.didUpdateWidget(old);
    if (old.loop != widget.loop) {
      unawaited(
        _player.setPlaylistMode(
          widget.loop ? PlaylistMode.single : PlaylistMode.none,
        ),
      );
    }
    if (old.url != widget.url) {
      _showing.value = false;
      unawaited(_open());
    }
  }

  @override
  void dispose() {
    for (final subscription in _subscriptions) {
      unawaited(subscription.cancel());
    }
    unawaited(_player.dispose());
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final video = _video;
      final handle = _handle.value;
      final aspect = _aspect.value;
      final Widget surface = video != null
          ? Video(
              controller: video,
              controls: NoVideoControls,
              fit: BoxFit.fill,
            )
          : handle != null
          ? NativePicture(handle: handle)
          : const SizedBox.shrink();
      final Widget picture = aspect == null
          ? const SizedBox.shrink()
          : FittedBox(
              fit: widget.fit,
              child: SizedBox(
                width: aspect * 1000,
                height: 1000,
                child: ColoredBox(color: Colors.black, child: surface),
              ),
            );
      return AnimatedOpacity(
        opacity: _showing.value ? 1 : 0,
        duration: MediaQuery.disableAnimationsOf(context)
            ? Duration.zero
            : const Duration(milliseconds: 160),
        child: picture,
      );
    },
  );
}
