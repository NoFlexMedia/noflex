// SPDX-License-Identifier: AGPL-3.0-only
//
// One photo or video at a time over everything: swipe between them, pinch
// or double-tap to zoom, drag down to close, and the details in a sheet.
// Videos play in the app's player.

import 'dart:async';
import 'dart:math' as math;

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:photo_manager/photo_manager.dart';
import 'package:photo_manager_image_provider/photo_manager_image_provider.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/photo_asset_detail.data.gql.dart';
import '../../graphql/queries/__generated__/photo_asset_detail.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/tokens.dart';
import '../../layout/window.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_state.dart';
import '../player/playback_service.dart';
import 'backup/device_library.dart';
import 'photo_models.dart';
import 'photo_saving.dart';
import 'photo_tile.dart';
import 'selection_bar.dart';
import 'thumbhash.dart';

typedef PhotoDetail = GPhotoAssetDetailData_photoAsset;

/// Details of photos opened in this viewer, read once each.
final _details = <String, Future<PhotoDetail?>>{};

Future<PhotoDetail?> _detailOf(String workId) =>
    _details[workId] ??= getIt<GraphqlService>()
        .run(
          GPhotoAssetDetailReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.id = workId,
          ),
        )
        .then((data) => data.photoAsset)
        .catchError((Object _) {
          _details.remove(workId);
          return null;
        });

/// What can be done to the photo shown, given its details once read.
typedef ViewerActions = List<PhotoAction> Function(
  PhotoItem item,
  PhotoDetail? detail,
);

/// The viewer over [items], starting at [item]. [items] follows the view
/// under it: a photo that leaves it (archived, trashed, moved) steps to the
/// next, and the viewer closes when none are left.
void openPhotoViewer(
  ReadonlySignal<List<PhotoItem>> items,
  PhotoItem item, {
  ViewerActions? actions,
}) => unawaited(
  getIt<NavService>().pushFullWindow<void>(
    PhotoViewer(items: items, initialKey: item.key, actions: actions),
  ),
);

class PhotoViewer extends StatefulWidget {
  const PhotoViewer({
    super.key,
    required this.items,
    required this.initialKey,
    this.actions,
  });

  final ReadonlySignal<List<PhotoItem>> items;
  final String initialKey;
  final ViewerActions? actions;

  @override
  State<PhotoViewer> createState() => _PhotoViewerState();
}

class _PhotoViewerState extends State<PhotoViewer> {
  late final PageController _pages;
  late final ReadonlySignal<int> _index;
  late final Signal<String> _key;
  final _zoomed = signal(false);
  final _chrome = signal(true);
  late final void Function() _stopFollowing;
  var _closing = false;

  /// How far a drag down has pulled the photo, toward closing.
  final _pull = signal(0.0);

  @override
  void initState() {
    super.initState();
    // Signed URLs live a while; details from an earlier visit may not.
    _details.clear();
    _key = signal(widget.initialKey);
    final start = widget.items.value.indexWhere(
      (item) => item.key == widget.initialKey,
    );
    _pages = PageController(initialPage: start < 0 ? 0 : start);
    var last = start < 0 ? 0 : start;
    // Where the one shown is now; when it's gone, the one that took its
    // place.
    _index = computed(() {
      final items = widget.items.value;
      final at = items.indexWhere((item) => item.key == _key.value);
      if (at >= 0) return last = at;
      return last = last.clamp(0, items.isEmpty ? 0 : items.length - 1);
    });
    _stopFollowing = effect(() {
      final items = widget.items.value;
      final index = _index.value;
      untracked(() {
        if (items.isEmpty) {
          _close();
          return;
        }
        if (items[index].key != _key.value) _key.value = items[index].key;
        if (_pages.hasClients && _pages.page?.round() != index) {
          _pages.jumpToPage(index);
        }
      });
    });
  }

  @override
  void dispose() {
    _stopFollowing();
    _pages.dispose();
    super.dispose();
  }

  void _close() {
    if (_closing) return;
    _closing = true;
    scheduleMicrotask(() {
      if (mounted) Navigator.of(context).pop();
    });
  }

  PhotoItem? get _current {
    final items = widget.items.value;
    return items.isEmpty ? null : items[_index.value];
  }

  final _pointers = <int>{};
  Offset _pressedAt = Offset.zero;
  bool _pulling = false;

  void _down(PointerDownEvent event) {
    _pointers.add(event.pointer);
    _pressedAt = event.position;
    if (_pointers.length > 1) _settle(close: false);
  }

  /// A drag mostly down, with one finger and no zoom, pulls toward closing.
  void _move(PointerMoveEvent event) {
    if (_pointers.length != 1 || _zoomed.value) return;
    final moved = event.position - _pressedAt;
    if (!_pulling &&
        moved.dy.abs() > 24 &&
        moved.dy.abs() > moved.dx.abs() * 1.5) {
      _pulling = true;
    }
    if (_pulling) _pull.value = moved.dy;
  }

  void _up(PointerEvent event) {
    _pointers.remove(event.pointer);
    if (_pulling) _settle(close: _pull.value.abs() > 120);
  }

  void _settle({required bool close}) {
    _pulling = false;
    if (close) {
      Navigator.of(context).pop();
    } else {
      _pull.value = 0;
    }
  }

  void _step(int by) {
    final next = _index.value + by;
    if (next < 0 || next >= widget.items.value.length) return;
    unawaited(
      _pages.animateToPage(
        next,
        duration: NfMotion.base,
        curve: NfMotion.easeOut,
      ),
    );
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowRight:
        _step(1);
      case LogicalKeyboardKey.arrowLeft:
        _step(-1);
      case LogicalKeyboardKey.escape:
        Navigator.of(context).pop();
      case LogicalKeyboardKey.keyI:
        unawaited(_showInfo());
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  Future<void> _showInfo() async {
    final item = _current;
    if (item == null) return;
    await getIt<NavService>().openSheet<void>(
      (context) => _InfoSheet(item: item),
    );
  }

  @override
  Widget build(BuildContext context) => Focus(
    autofocus: true,
    onKeyEvent: _onKey,
    child: SignalBuilder(
      builder: (context) {
        final items = widget.items.value;
        final current = _current;
        if (current == null) return const ColoredBox(color: Colors.black);
        final pull = _pull.value;
        final fade = (1 - pull.abs() / 400).clamp(0.0, 1.0);
        return Material(
          color: Color.fromRGBO(0, 0, 0, fade),
          child: Stack(
            children: [
              // Raw pointers, beside the gesture arena: the zoom's own
              // recognizer would win a drag from a mouse.
              Listener(
                onPointerDown: _down,
                onPointerMove: _move,
                onPointerUp: _up,
                onPointerCancel: _up,
                child: GestureDetector(
                  onTap: () => _chrome.value = !_chrome.value,
                  child: Transform.translate(
                    offset: Offset(0, pull),
                    child: Transform.scale(
                      scale: 1 - math.min(pull.abs() / 2000, 0.15),
                      child: PageView.builder(
                        controller: _pages,
                        physics: _zoomed.value
                            ? const NeverScrollableScrollPhysics()
                            : const PageScrollPhysics(),
                        itemCount: items.length,
                        onPageChanged: (index) => batch(() {
                          if (index < widget.items.value.length) {
                            _key.value = widget.items.value[index].key;
                          }
                          _zoomed.value = false;
                        }),
                        itemBuilder: (context, index) => _Page(
                          key: ValueKey(items[index].key),
                          item: items[index],
                          onZoom: (zoomed) => _zoomed.value = zoomed,
                        ),
                      ),
                    ),
                  ),
                ),
              ),
              AnimatedOpacity(
                opacity: _chrome.value && pull == 0 ? 1 : 0,
                duration: NfMotion.fast,
                child: IgnorePointer(
                  ignoring: !_chrome.value,
                  child: _Bar(
                    item: current,
                    onInfo: () => unawaited(_showInfo()),
                    onStep: _step,
                    index: _index.value,
                    count: items.length,
                    actions: widget.actions,
                  ),
                ),
              ),
            ],
          ),
        );
      },
    ),
  );
}

class _Bar extends StatefulWidget {
  const _Bar({
    required this.item,
    required this.onInfo,
    required this.onStep,
    required this.index,
    required this.count,
    this.actions,
  });

  final PhotoItem item;
  final VoidCallback onInfo;
  final void Function(int by) onStep;
  final int index;
  final int count;
  final ViewerActions? actions;

  @override
  State<_Bar> createState() => _BarState();
}

class _BarState extends State<_Bar> {
  /// The shown photo's details, which some actions need (its place).
  final _detail = signal<PhotoDetail?>(null);

  @override
  void initState() {
    super.initState();
    _read();
  }

  @override
  void didUpdateWidget(_Bar old) {
    super.didUpdateWidget(old);
    if (old.item.key != widget.item.key) _read();
  }

  void _read() {
    _detail.value = null;
    final item = widget.item;
    if (widget.actions == null || item is! RemotePhoto) return;
    unawaited(
      _detailOf(item.workId).then((detail) {
        if (mounted && widget.item.key == item.key) _detail.value = detail;
      }),
    );
  }

  /// How many actions sit in the bar before More, by width.
  static int _inline(WindowClass size) => switch (size) {
    WindowClass.compact => 2,
    WindowClass.medium => 4,
    _ => 7,
  };

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final item = widget.item;
      final index = widget.index;
      final count = widget.count;
      final onStep = widget.onStep;
      final actions =
          widget.actions?.call(item, _detail.value) ?? const <PhotoAction>[];
      final limit = _inline(context.windowClass);
      final inline = actions.length > limit + 1
          ? actions.take(limit).toList()
          : actions;
      final rest = actions.skip(inline.length).toList();
      return _layout(context, item, index, count, onStep, inline, rest);
    },
  );

  Widget _layout(
    BuildContext context,
    PhotoItem item,
    int index,
    int count,
    void Function(int by) onStep,
    List<PhotoAction> inline,
    List<PhotoAction> rest,
  ) => Stack(
    children: [
      Container(
        height: 96 + MediaQuery.paddingOf(context).top,
        decoration: const BoxDecoration(
          gradient: LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            colors: [Color(0x8C000000), Color(0x00000000)],
          ),
        ),
      ),
      SafeArea(
        child: Padding(
          padding: const EdgeInsets.all(8),
          child: Row(
            children: [
              NfIconButton(
                icon: PhosphorIconsRegular.arrowLeft,
                label: 'Back to the timeline',
                color: Colors.white,
                onPressed: () => Navigator.of(context).pop(),
              ),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  DateFormat.yMMMd().add_jm().format(item.takenAt.toLocal()),
                  style: nfText(14, weight: 600, color: Colors.white),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (item is LocalPhoto)
                Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: NfBadge('Not backed up'),
                )
              else if (item case RemotePhoto(:final trashedAt?))
                Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: NfBadge(_daysLeft(daysLeftInTrash(trashedAt))),
                ),
              for (final action in inline)
                NfIconButton(
                  icon: action.icon,
                  label: action.label,
                  color: action.lit ? NfColors.heart : Colors.white,
                  onPressed: () => unawaited(action.run()),
                ),
              NfIconButton(
                icon: PhosphorIconsRegular.info,
                label: 'Details',
                color: Colors.white,
                onPressed: widget.onInfo,
              ),
              if (rest.isNotEmpty)
                NfIconButton(
                  icon: PhosphorIconsRegular.dotsThreeVertical,
                  label: 'More',
                  color: Colors.white,
                  onPressed: () => unawaited(runFromMenu('This photo', rest)),
                ),
            ],
          ),
        ),
      ),
      // A pointer can't swipe; arrows step instead.
      if (index > 0)
        Align(
          alignment: Alignment.centerLeft,
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: NfIconButton.glass(
              icon: PhosphorIconsRegular.caretLeft,
              label: 'Newer',
              onPressed: () => onStep(-1),
            ),
          ),
        ),
      if (index < count - 1)
        Align(
          alignment: Alignment.centerRight,
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: NfIconButton.glass(
              icon: PhosphorIconsRegular.caretRight,
              label: 'Older',
              onPressed: () => onStep(1),
            ),
          ),
        ),
    ],
  );
}

class _Page extends StatefulWidget {
  const _Page({super.key, required this.item, required this.onZoom});

  final PhotoItem item;
  final void Function(bool zoomed) onZoom;

  @override
  State<_Page> createState() => _PageState();
}

class _PageState extends State<_Page> with SingleTickerProviderStateMixin {
  final _transform = TransformationController();
  late final _zoomMotion = AnimationController(
    vsync: this,
    duration: NfMotion.base,
  );
  Animation<Matrix4>? _zoomTween;
  Offset _doubleTapAt = Offset.zero;
  final _detail = signal<PhotoDetail?>(null);
  final _previewShown = signal(false);
  var _zoomed = false;

  @override
  void initState() {
    super.initState();
    _transform.addListener(_onTransform);
    _zoomMotion.addListener(() {
      final tween = _zoomTween;
      if (tween != null) _transform.value = tween.value;
    });
    if (widget.item case RemotePhoto(:final workId)) {
      unawaited(
        _detailOf(workId).then((detail) {
          if (mounted) _detail.value = detail;
        }),
      );
    }
  }

  @override
  void dispose() {
    _transform.dispose();
    _zoomMotion.dispose();
    super.dispose();
  }

  void _onTransform() {
    final zoomed = _transform.value.getMaxScaleOnAxis() > 1.01;
    if (zoomed == _zoomed) return;
    _zoomed = zoomed;
    widget.onZoom(zoomed);
  }

  void _toggleZoom() {
    final Matrix4 end;
    if (_zoomed) {
      end = Matrix4.identity();
    } else {
      const scale = 2.5;
      final at = _doubleTapAt;
      end = Matrix4.identity()
        ..translateByDouble(-at.dx * (scale - 1), -at.dy * (scale - 1), 0, 1)
        ..scaleByDouble(scale, scale, 1, 1);
    }
    if (MediaQuery.disableAnimationsOf(context)) {
      _transform.value = end;
      return;
    }
    _zoomTween = Matrix4Tween(
      begin: _transform.value,
      end: end,
    ).animate(CurvedAnimation(parent: _zoomMotion, curve: NfMotion.easeOut));
    unawaited(_zoomMotion.forward(from: 0));
  }

  Future<void> _play() async {
    final item = widget.item;
    final String? url;
    switch (item) {
      case RemotePhoto(:final workId):
        final detail = _detail.value ?? await _detailOf(workId);
        final source = detail == null
            ? null
            : detail.originalUrl ?? optimizedCopyOf(detail)?.url;
        url = source == null ? null : getIt<TokenStore>().absolute(source);
      case LocalPhoto():
        url = await originalPathOf(assetOf(item));
    }
    if (url == null) return;
    await getIt<PlaybackService>().playFile(
      url: url,
      title: DateFormat.yMMMd().format(item.takenAt.toLocal()),
    );
  }

  @override
  Widget build(BuildContext context) {
    final item = widget.item;
    return LayoutBuilder(
      builder: (context, constraints) {
        final aspect = item.aspectRatio ?? 1.5;
        final width = math.min(
          constraints.maxWidth,
          constraints.maxHeight * aspect,
        );
        final frame = SizedBox(
          width: width,
          height: width / aspect,
          child: _picture(item),
        );
        if (item.isVideo) {
          return Center(
            child: Stack(
              alignment: Alignment.center,
              children: [
                frame,
                NfIconButton.glass(
                  icon: PhosphorIconsFill.play,
                  label: 'Play',
                  size: 64,
                  iconSize: 28,
                  onPressed: () => unawaited(_play()),
                ),
              ],
            ),
          );
        }
        return GestureDetector(
          onDoubleTapDown: (details) => _doubleTapAt = details.localPosition,
          onDoubleTap: _toggleZoom,
          child: InteractiveViewer(
            transformationController: _transform,
            maxScale: 6,
            panEnabled: true,
            child: SizedBox(
              width: constraints.maxWidth,
              height: constraints.maxHeight,
              child: Center(child: frame),
            ),
          ),
        );
      },
    );
  }

  Widget _picture(PhotoItem item) => switch (item) {
    RemotePhoto(:final thumbhash, :final thumbUrl, :final locked) =>
      SignalBuilder(
        builder: (context) {
          final preview = _detail.value?.previewUrl;
          return Stack(
            fit: StackFit.expand,
            children: [
              if (thumbhash != null)
                Image(image: ThumbHashImage(thumbhash), fit: BoxFit.contain),
              if (thumbUrl != null)
                Image(
                  image: photoImage(thumbUrl, sealed: locked),
                  fit: BoxFit.contain,
                  gaplessPlayback: true,
                  errorBuilder: (_, _, _) => const SizedBox.shrink(),
                ),
              if (preview != null)
                AnimatedOpacity(
                  opacity: _previewShown.value ? 1 : 0,
                  duration: NfMotion.base,
                  child: Image(
                    image: photoImage(preview, sealed: locked),
                    fit: BoxFit.contain,
                    frameBuilder: (context, child, frame, synchronous) {
                      if (frame != null && !_previewShown.value) {
                        scheduleMicrotask(() => _previewShown.value = true);
                      }
                      return child;
                    },
                    errorBuilder: (_, _, _) => const SizedBox.shrink(),
                  ),
                ),
            ],
          );
        },
      ),
    LocalPhoto() => Image(
      image: AssetEntityImageProvider(
        assetOf(item),
        isOriginal: false,
        thumbnailSize: const ThumbnailSize.square(2048),
      ),
      fit: BoxFit.contain,
      errorBuilder: (_, _, _) => const SizedBox.shrink(),
    ),
  };
}

class _InfoSheet extends StatelessWidget {
  const _InfoSheet({required this.item});

  final PhotoItem item;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(22, 20, 22, 28),
    child: switch (item) {
      RemotePhoto(:final workId) => _RemoteInfo(workId: workId),
      LocalPhoto(:final takenAt, :final width, :final height) => _Rows([
        ('Taken', _fullDate(takenAt, null)),
        if (_megapixels(width, height) case final size?) ('Size', size),
        ('Kept', 'Only on this device; it isn’t backed up yet'),
      ]),
    },
  );
}

class _RemoteInfo extends StatefulWidget {
  const _RemoteInfo({required this.workId});
  final String workId;

  @override
  State<_RemoteInfo> createState() => _RemoteInfoState();
}

class _RemoteInfoState extends State<_RemoteInfo> {
  final _detail = signal<PhotoDetail?>(null);
  final _failed = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(
      _detailOf(widget.workId).then((detail) {
        if (!mounted) return;
        if (detail == null) {
          _failed.value = true;
        } else {
          _detail.value = detail;
        }
      }),
    );
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      if (_failed.value) {
        return Text('This photo’s details couldn’t load.', style: NfType.small);
      }
      final detail = _detail.value;
      if (detail == null) return const NfSkeletonRows(count: 4);
      final camera = [
        detail.cameraMake,
        detail.cameraModel,
      ].whereType<String>().join(' ');
      final location = detail.location;
      final kinds = [
        if (detail.hasMotion) 'Motion photo',
        if (detail.hasGainMap) 'HDR',
        if (detail.isPanorama) 'Panorama',
      ];
      final discard = detail.originalDiscardAt;
      return _Rows([
        if (detail.owner case final owner?
            when owner.id != getIt<SessionService>().viewer.value?.id)
          ('Shared by', owner.name),
        if (detail.fileName.isNotEmpty) ('File', detail.fileName),
        ('Taken', _fullDate(detail.takenAt, detail.takenOffsetMinutes)),
        if (camera.isNotEmpty) ('Camera', camera),
        if (detail.lens case final lens?) ('Lens', lens),
        if (_megapixels(detail.width ?? 0, detail.height ?? 0) case final size?)
          ('Size', size),
        if (location != null)
          (
            'Location',
            '${location.latitude.toStringAsFixed(5)}, '
                '${location.longitude.toStringAsFixed(5)}'
                '${location.altitude != null ? ' · ${location.altitude!.round()} m' : ''}',
          ),
        if (kinds.isNotEmpty) ('Kind', kinds.join(' · ')),
        if (detail.trashedAt case final trashedAt?)
          (
            'In the trash',
            'Deleted for good in ${_daysLeft(daysLeftInTrash(trashedAt))}',
          ),
        (
          'Kept as',
          '${detail.fidelity == GPhotoFidelity.ORIGINAL ? 'Original' : 'Storage saver'}'
              '${discard != null ? ' · original until ${DateFormat.yMMMd().format(discard.toLocal())}' : ''}',
        ),
      ]);
    },
  );
}

class _Rows extends StatelessWidget {
  const _Rows(this.rows);
  final List<(String, String)> rows;

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Text('Details', style: NfType.sectionTitle),
      const SizedBox(height: 14),
      for (final (label, value) in rows) ...[
        Text(label.toUpperCase(), style: NfType.eyebrow),
        const SizedBox(height: 3),
        SelectableText(value, style: NfType.body),
        const SizedBox(height: 14),
      ],
    ],
  );
}

String _daysLeft(int days) => days == 1 ? '1 day' : '$days days';

String? _megapixels(int width, int height) => width > 0 && height > 0
    ? '${(width * height / 1e6).toStringAsFixed(1)} MP · $width × $height'
    : null;

/// Shown in the zone it was taken in, when the camera said.
String _fullDate(DateTime value, int? offsetMinutes) {
  final format = DateFormat.yMMMMEEEEd().add_jm();
  if (offsetMinutes == null) return format.format(value.toLocal());
  final local = value.toUtc().add(Duration(minutes: offsetMinutes));
  final sign = offsetMinutes < 0 ? '−' : '+';
  final abs = offsetMinutes.abs();
  final minutes = abs % 60;
  final zone =
      'UTC$sign${abs ~/ 60}${minutes > 0 ? ':${minutes.toString().padLeft(2, '0')}' : ''}';
  return '${format.format(local)} · $zone';
}
