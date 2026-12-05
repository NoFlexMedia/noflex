// SPDX-License-Identifier: AGPL-3.0-only
//
// Memories over the timeline, as the web's `Memories.svelte` and
// `MemoryStory.svelte`: a row of cards, each opening as stories. Tap the
// right of the screen to go on, the left to go back; hold to pause; swipe
// down to close. Videos show as their posters.

import 'dart:async';
import 'dart:ui' show ImageFilter;

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/dismiss_photo_memory.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_memories.data.gql.dart';
import '../../../graphql/queries/__generated__/photo_memories.req.gql.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_overlays.dart';
import '../../../widgets/nf_press.dart';
import '../photo_models.dart';
import '../photo_tile.dart';
import '../thumbhash.dart';
import 'story_clock.dart';

typedef Memory = GPhotoMemoriesData_photoMemories;
typedef MemoryPhoto = GPhotoMemoriesData_photoMemories_assets;

/// The viewer's memories for today, where they are.
class MemoriesController {
  final memories = signal<List<Memory>>(const []);

  Future<void> load() async {
    final now = DateTime.now();
    final today =
        '${now.year.toString().padLeft(4, '0')}-'
        '${now.month.toString().padLeft(2, '0')}-'
        '${now.day.toString().padLeft(2, '0')}';
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoMemoriesReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.today = today,
        ),
      );
      memories.value = data.photoMemories.toList();
    } on Exception {
      // Memories are a nicety: without them the timeline is as it was.
      memories.value = const [];
    }
  }

  Future<bool> hide(Memory memory) async {
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GDismissPhotoMemoryReq((b) => b.vars.id = memory.id),
      ),
      success: 'Memory hidden',
    );
    if (done == null) return false;
    memories.value = [
      for (final each in memories.value)
        if (each.id != memory.id) each,
    ];
    return true;
  }
}

/// "2019 – 2023" on this day, else the day or the days it spans.
String memorySubtitle(Memory memory) {
  final from = DateTime.parse(memory.from), to = DateTime.parse(memory.to);
  if (memory.kind == GPhotoMemoryKind.ON_THIS_DAY) {
    return from.year == to.year ? '${from.year}' : '${from.year} – ${to.year}';
  }
  final format = DateFormat.yMMMd();
  if (memory.from == memory.to) return format.format(from);
  if (from.year == to.year && from.month == to.month) {
    return '${DateFormat.MMMd().format(from)} – ${to.day}, ${to.year}';
  }
  return '${format.format(from)} – ${format.format(to)}';
}

/// How tall the row is in a window this wide, its gap included.
double memoriesExtent(BuildContext context) => _cardWidth(context) * 4 / 3 + 22;

double _cardWidth(BuildContext context) =>
    context.windowClass.isCompact ? 128 : 168;

class MemoriesRow extends StatelessWidget {
  const MemoriesRow({super.key, required this.controller});
  final MemoriesController controller;

  Future<void> _menu(Memory memory) async {
    final choice = await pickOption<String>(
      title: memory.title,
      options: const [
        NfOption(
          'hide',
          'Hide this memory',
          leading: Icon(PhosphorIconsRegular.eyeSlash, size: 20),
        ),
      ],
    );
    if (choice == 'hide') await controller.hide(memory);
  }

  @override
  Widget build(BuildContext context) {
    final width = _cardWidth(context);
    return SignalBuilder(
      builder: (context) {
        final memories = controller.memories.value;
        return SizedBox(
          height: width * 4 / 3 + 22,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.only(top: 4, bottom: 18),
            itemCount: memories.length,
            separatorBuilder: (_, _) => const SizedBox(width: 12),
            itemBuilder: (context, index) {
              final memory = memories[index];
              return SizedBox(
                width: width,
                child: _MemoryCard(
                  memory: memory,
                  onOpen: () =>
                      unawaited(openMemoryStory(controller, start: index)),
                  onMore: () => unawaited(_menu(memory)),
                ),
              );
            },
          ),
        );
      },
    );
  }
}

class _MemoryCard extends StatelessWidget {
  const _MemoryCard({
    required this.memory,
    required this.onOpen,
    required this.onMore,
  });

  final Memory memory;
  final VoidCallback onOpen;
  final VoidCallback onMore;

  @override
  Widget build(BuildContext context) {
    final cover = memory.cover;
    final subtitle = memorySubtitle(memory);
    return Semantics(
      button: true,
      label: '${memory.title}, $subtitle',
      child: NfPressable(
        builder: (context, onPress) => Material(
          color: NfColors.surface2,
          borderRadius: BorderRadius.circular(NfRadii.l),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onOpen,
            onLongPress: onMore,
            onHighlightChanged: onPress,
            child: Stack(
              fit: StackFit.expand,
              children: [
                if (cover.thumbhash case final hash?)
                  Image(image: ThumbHashImage(hash), fit: BoxFit.cover),
                if (cover.thumbUrl case final url?)
                  Image(
                    image: photoImage(url),
                    fit: BoxFit.cover,
                    errorBuilder: (_, _, _) => const SizedBox.shrink(),
                  ),
                const DecoratedBox(
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      begin: Alignment.topCenter,
                      end: Alignment.bottomCenter,
                      stops: [0.45, 1],
                      colors: [Color(0x00000000), Color(0xB8000000)],
                    ),
                  ),
                ),
                Positioned(
                  left: 12,
                  right: 12,
                  bottom: 12,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Text(
                        memory.title,
                        style: nfText(14.5, weight: 650, color: Colors.white),
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                      ),
                      const SizedBox(height: 2),
                      Text(
                        subtitle,
                        style: nfText(12, color: const Color(0xD1FFFFFF)),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ],
                  ),
                ),
                Positioned(
                  top: 4,
                  right: 4,
                  child: NfIconButton(
                    icon: PhosphorIconsBold.dotsThreeVertical,
                    label: 'More for ${memory.title}',
                    size: 32,
                    iconSize: 16,
                    color: Colors.white,
                    background: const Color(0x59000000),
                    onPressed: onMore,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

Future<void> openMemoryStory(MemoriesController controller, {int start = 0}) =>
    getIt<NavService>().pushFullWindow<void>(
      MemoryStory(controller: controller, start: start),
    );

class MemoryStory extends StatefulWidget {
  const MemoryStory({super.key, required this.controller, this.start = 0});
  final MemoriesController controller;
  final int start;

  @override
  State<MemoryStory> createState() => _MemoryStoryState();
}

class _MemoryStoryState extends State<MemoryStory>
    with SingleTickerProviderStateMixin {
  late final _clock = StoryClock(
    lengths: [
      for (final memory in widget.controller.memories.value)
        memory.assets.length,
    ],
    start: widget.start,
  );
  late final Ticker _ticker;
  Duration _last = Duration.zero;
  Timer? _press;
  Offset _pressedAt = Offset.zero;
  final _pull = signal(0.0);
  late final void Function() _stopClosing;
  late final void Function() _stopPreloading;

  @override
  void initState() {
    super.initState();
    _ticker = createTicker((elapsed) {
      _clock.tick(elapsed - _last);
      _last = elapsed;
    });
    unawaited(_ticker.start());
    _stopClosing = effect(() {
      if (_clock.closed.value) {
        untracked(
          () => scheduleMicrotask(() {
            if (mounted) Navigator.of(context).maybePop();
          }),
        );
      }
    });
    // The next photo starts loading while this one shows.
    _stopPreloading = effect(() {
      final next = _following;
      final url = next == null ? null : _stillOf(next);
      if (url == null) return;
      // After the frame: the context can't be read while this sets up.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) unawaited(precacheImage(photoImage(url), context));
      });
    });
  }

  @override
  void dispose() {
    _stopClosing();
    _stopPreloading();
    _press?.cancel();
    _ticker.dispose();
    super.dispose();
  }

  List<Memory> get _memories => widget.controller.memories.value;

  Memory? get _memory {
    final memories = _memories;
    if (memories.isEmpty) return null;
    return memories[_clock.which.value.clamp(0, memories.length - 1)];
  }

  MemoryPhoto? get _photo {
    final memory = _memory;
    if (memory == null || memory.assets.isEmpty) return null;
    return memory.assets[_clock.step.value.clamp(0, memory.assets.length - 1)];
  }

  MemoryPhoto? get _following {
    final memory = _memory;
    if (memory == null) return null;
    final step = _clock.step.value;
    if (step + 1 < memory.assets.length) return memory.assets[step + 1];
    final which = _clock.which.value;
    final memories = _memories;
    return which + 1 < memories.length && memories[which + 1].assets.isNotEmpty
        ? memories[which + 1].assets.first
        : null;
  }

  /// A video shows as its poster frame.
  static String? _stillOf(MemoryPhoto photo) =>
      photo.posterUrl ?? photo.thumbUrl;

  Future<void> _hide() async {
    final memory = _memory;
    if (memory == null) return;
    _clock.paused.value = true;
    if (await widget.controller.hide(memory)) _clock.hidden();
    _clock.paused.value = false;
  }

  void _down(PointerDownEvent event) {
    _pressedAt = event.localPosition;
    _press?.cancel();
    _press = Timer(storyHold, () => _clock.held.value = true);
  }

  void _move(PointerMoveEvent event) {
    final moved = event.localPosition - _pressedAt;
    if (moved.dy > 12 && moved.dy > moved.dx.abs()) {
      _press?.cancel();
      _pull.value = moved.dy;
    }
  }

  void _up(PointerUpEvent event, double width) {
    _press?.cancel();
    final held = _clock.held.value;
    _clock.held.value = false;
    final pull = _pull.value;
    if (pull > 0) {
      if (pull > 120) {
        Navigator.of(context).pop();
      } else {
        _pull.value = 0;
      }
      return;
    }
    if (held) return;
    if (_pressedAt.dx < width / 3) {
      _clock.back();
    } else {
      _clock.next();
    }
  }

  void _cancel(PointerCancelEvent _) {
    _press?.cancel();
    _clock.held.value = false;
    _pull.value = 0;
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    switch (event.logicalKey) {
      case LogicalKeyboardKey.escape:
        Navigator.of(context).pop();
      case LogicalKeyboardKey.arrowRight:
        _clock.next();
      case LogicalKeyboardKey.arrowLeft:
        _clock.back();
      case LogicalKeyboardKey.space:
        _clock.paused.value = !_clock.paused.value;
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => Focus(
    autofocus: true,
    onKeyEvent: _onKey,
    child: SignalBuilder(
      builder: (context) {
        final memory = _memory;
        final photo = _photo;
        if (memory == null || photo == null) {
          return const ColoredBox(color: Colors.black);
        }
        final pull = _pull.value;
        final still = MediaQuery.disableAnimationsOf(context);
        final step = _clock.step.value;
        final progress = _clock.progress.value;
        return Material(
          color: Color.fromRGBO(0, 0, 0, (1 - pull / 400).clamp(0.0, 1.0)),
          child: Transform.translate(
            offset: Offset(0, pull),
            child: SafeArea(
              child: Column(
                children: [
                  Padding(
                    padding: const EdgeInsets.fromLTRB(12, 10, 12, 0),
                    child: Row(
                      children: [
                        for (var i = 0; i < memory.assets.length; i++)
                          Expanded(
                            child: Padding(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 2,
                              ),
                              child: ClipRRect(
                                borderRadius: BorderRadius.circular(2),
                                child: LinearProgressIndicator(
                                  value: i < step
                                      ? 1
                                      : i == step
                                      ? progress
                                      : 0,
                                  minHeight: 3,
                                  color: Colors.white,
                                  backgroundColor: const Color(0x4DFFFFFF),
                                ),
                              ),
                            ),
                          ),
                      ],
                    ),
                  ),
                  Padding(
                    padding: const EdgeInsets.fromLTRB(16, 8, 8, 8),
                    child: Row(
                      children: [
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                memory.title,
                                style: nfText(
                                  16.5,
                                  weight: 650,
                                  color: Colors.white,
                                ),
                              ),
                              Text(
                                memorySubtitle(memory),
                                style: nfText(
                                  13,
                                  color: const Color(0xBFFFFFFF),
                                ),
                              ),
                            ],
                          ),
                        ),
                        NfIconButton(
                          icon: _clock.paused.value
                              ? PhosphorIconsFill.play
                              : PhosphorIconsFill.pause,
                          label: _clock.paused.value ? 'Play' : 'Pause',
                          color: Colors.white,
                          onPressed: () =>
                              _clock.paused.value = !_clock.paused.value,
                        ),
                        NfIconButton(
                          icon: PhosphorIconsRegular.eyeSlash,
                          label: 'Hide this memory',
                          color: Colors.white,
                          onPressed: () => unawaited(_hide()),
                        ),
                        NfIconButton(
                          icon: PhosphorIconsRegular.x,
                          label: 'Close',
                          color: Colors.white,
                          onPressed: () => Navigator.of(context).pop(),
                        ),
                      ],
                    ),
                  ),
                  Expanded(
                    child: LayoutBuilder(
                      builder: (context, constraints) => ClipRect(
                        child: Listener(
                          behavior: HitTestBehavior.opaque,
                          onPointerDown: _down,
                          onPointerMove: _move,
                          onPointerUp: (event) =>
                              _up(event, constraints.maxWidth),
                          onPointerCancel: _cancel,
                          child: Stack(
                            fit: StackFit.expand,
                            children: [
                              if (photo.thumbhash case final hash?)
                                Opacity(
                                  opacity: 0.5,
                                  child: ImageFiltered(
                                    imageFilter: ImageFilter.blur(
                                      sigmaX: 24,
                                      sigmaY: 24,
                                    ),
                                    child: Image(
                                      image: ThumbHashImage(hash),
                                      fit: BoxFit.cover,
                                    ),
                                  ),
                                ),
                              // A slow push in, as a slideshow does.
                              Transform.scale(
                                scale: still ? 1 : 1 + 0.06 * progress,
                                child: _Still(
                                  key: ValueKey(photo.workId),
                                  url: _stillOf(photo),
                                  onShown: () => _clock.loaded.value = true,
                                ),
                              ),
                              Positioned(
                                left: 16,
                                bottom: 16,
                                child: Container(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 10,
                                    vertical: 4,
                                  ),
                                  decoration: BoxDecoration(
                                    color: const Color(0x73000000),
                                    borderRadius: BorderRadius.circular(
                                      NfRadii.pill,
                                    ),
                                  ),
                                  child: Text(
                                    DateFormat.yMMMMd().format(
                                      takenLocal(RemotePhoto.fromTile(photo)),
                                    ),
                                    style: nfText(13, color: Colors.white),
                                  ),
                                ),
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
          ),
        );
      },
    ),
  );
}

/// One photo of a story, saying when it's on screen so its clock starts.
class _Still extends StatelessWidget {
  const _Still({super.key, required this.url, required this.onShown});
  final String? url;
  final VoidCallback onShown;

  @override
  Widget build(BuildContext context) {
    final url = this.url;
    if (url == null) {
      scheduleMicrotask(onShown);
      return const SizedBox.shrink();
    }
    return Image(
      image: photoImage(url),
      fit: BoxFit.contain,
      frameBuilder: (context, child, frame, synchronous) {
        if (frame != null) scheduleMicrotask(onShown);
        return AnimatedOpacity(
          opacity: frame == null ? 0 : 1,
          duration: synchronous ? Duration.zero : NfMotion.base,
          child: child,
        );
      },
      errorBuilder: (_, _, _) {
        scheduleMicrotask(onShown);
        return const SizedBox.shrink();
      },
    );
  }
}
