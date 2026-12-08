// SPDX-License-Identifier: AGPL-3.0-only
//
// One photo or video at a time over everything: swipe between them, pinch
// or double-tap to zoom, drag down to close, and the details beside it or in
// a sheet. A motion photo's clip plays while held or toggled on, a burst's
// frames sit in a strip, animations play from their originals, panoramas
// open as a sphere, and an album's likes and comments sit by the photo.
// Videos play in the app's player.

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:photo_manager/photo_manager.dart';
import 'package:photo_manager_image_provider/photo_manager_image_provider.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../layout/window.dart';
import '../../services/toast_service.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../player/playback_service.dart';
import 'backup/device_library.dart';
import 'capture_state.dart';
import 'clip_view.dart';
import 'editor/editor_page.dart';
import 'locked/locked_folder.dart';
import 'panorama_view.dart';
import 'photo_details.dart';
import 'photo_models.dart';
import 'photo_tile.dart';
import 'selection_bar.dart';
import 'social/album_social.dart';
import 'social/photo_thread.dart';
import 'thumbhash.dart';
import 'viewer_info.dart';

export 'photo_details.dart' show PhotoDetail;

/// What can be done to the photo shown, given its details once read.
typedef ViewerActions = List<PhotoAction> Function(
  PhotoItem item,
  PhotoDetail? detail,
);

/// The viewer over [items], starting at [item]. [items] follows the view
/// under it: a photo that leaves it (archived, trashed, moved) steps to the
/// next, and the viewer closes when none are left. [onChanged] hears of a
/// photo changed here, an edit saved or reverted, so the view under it
/// shows it. [album] adds that album's likes and comments.
void openPhotoViewer(
  ReadonlySignal<List<PhotoItem>> items,
  PhotoItem item, {
  ViewerActions? actions,
  void Function(List<RemotePhoto> changed)? onChanged,
  AlbumSocial? album,
}) => unawaited(
  getIt<NavService>().pushFullWindow<void>(
    PhotoViewer(
      items: items,
      initialKey: item.key,
      actions: actions,
      onChanged: onChanged,
      album: album,
    ),
  ),
);

enum _Panel { info, comments }

class PhotoViewer extends StatefulWidget {
  const PhotoViewer({
    super.key,
    required this.items,
    required this.initialKey,
    this.actions,
    this.onChanged,
    this.album,
  });

  final ReadonlySignal<List<PhotoItem>> items;
  final String initialKey;
  final ViewerActions? actions;
  final void Function(List<RemotePhoto> changed)? onChanged;
  final AlbumSocial? album;

  @override
  State<PhotoViewer> createState() => _PhotoViewerState();
}

class _PhotoViewerState extends State<PhotoViewer> {
  late final PageController _pages;
  late final ReadonlySignal<int> _index;
  late final Signal<String> _key;
  final _zoomed = signal(false);
  final _chrome = signal(true);
  final _capture = CaptureState();

  /// Panoramas open as a sphere until shown flat.
  final _sphere = signal(true);
  final _panel = signal<_Panel?>(null);
  late final void Function() _stopFollowing;
  late final void Function() _stopCapture;
  var _closing = false;

  /// How far a drag down has pulled the photo, toward closing.
  final _pull = signal(0.0);

  @override
  void initState() {
    super.initState();
    photoDetails.clear();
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
    // Each photo starts as taken, its clip still, once its details say
    // whether it has one.
    String? shownKey;
    _stopCapture = effect(() {
      final key = _key.value;
      final item = untracked(() => _current);
      final detail = item is RemotePhoto
          ? photoDetails.of(item.workId).value
          : null;
      final hasMotion = detail?.motionUrl != null;
      untracked(() {
        if (key != shownKey) {
          shownKey = key;
          _capture.reset(hasMotion: hasMotion);
        } else {
          _capture.hasMotion.value = hasMotion;
        }
      });
    });
  }

  @override
  void dispose() {
    _stopFollowing();
    _stopCapture();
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

  PhotoDetail? get _detail => switch (_current) {
    RemotePhoto(:final workId) => photoDetails.of(workId).value,
    _ => null,
  };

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
    if (_pointers.length != 1 || _zoomed.value || _looking) return;
    final moved = event.position - _pressedAt;
    if (!_pulling &&
        moved.dy.abs() > 24 &&
        moved.dy.abs() > moved.dx.abs() * 1.5) {
      _pulling = true;
      _capture.release();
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

  /// A sphere takes every drag for looking about.
  bool get _looking {
    final detail = _detail;
    return detail != null &&
        detail.isPanorama &&
        detail.media == GPhotoMedia.STILL &&
        _sphere.value;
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

  bool _editable(PhotoItem item, PhotoDetail? detail) =>
      item is RemotePhoto &&
      !item.locked &&
      detail != null &&
      detail.ownerId == getIt<SessionService>().viewer.value?.id &&
      detail.trashedAt == null &&
      (detail.media == GPhotoMedia.VIDEO || detail.originalPreviewUrl != null);

  Future<void> _edit() async {
    final item = _current;
    final detail = _detail;
    if (item is! RemotePhoto || !_editable(item, detail)) return;
    final saved = await openPhotoEditor(detail!);
    if (saved == null || !mounted) return;
    widget.onChanged?.call([RemotePhoto.fromTile(saved)]);
    // Its pictures are made just after: read it until they are, and the
    // view under the viewer then shows them too.
    await photoDetails.read(item.workId);
    photoDetails.follow(
      item.workId,
      done: (detail) => widget.onChanged?.call([RemotePhoto.fromTile(detail)]),
    );
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowRight when !_looking:
        _step(1);
      case LogicalKeyboardKey.arrowLeft when !_looking:
        _step(-1);
      case LogicalKeyboardKey.escape:
        if (_panel.value != null) {
          _panel.value = null;
        } else {
          Navigator.of(context).pop();
        }
      case LogicalKeyboardKey.keyI:
        _toggle(_Panel.info);
      case LogicalKeyboardKey.keyM when _capture.hasMotion.value:
        _capture.toggleMotion();
      case LogicalKeyboardKey.keyE:
        unawaited(_edit());
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  /// Beside the photo with room, else in a sheet over it.
  void _toggle(_Panel panel) {
    final item = _current;
    if (item == null) return;
    if (!context.windowClass.isCompact &&
        context.windowClass != WindowClass.medium) {
      _panel.value = _panel.value == panel ? null : panel;
      return;
    }
    unawaited(
      getIt<NavService>().openSheet<void>(
        (context) => switch (panel) {
          _Panel.info => SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(22, 20, 22, 28),
            child: PhotoInfo(item: item),
          ),
          _Panel.comments => SizedBox(
            height: MediaQuery.sizeOf(context).height * 0.7,
            child: PhotoThread(
              thread: widget.album!.threadFor((item as RemotePhoto).workId),
            ),
          ),
        },
      ),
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
        final detail = _detail;
        final panel = _panel.value;
        final stage = Stack(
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
                      physics: _zoomed.value || _looking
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
                        capture: items[index].key == current.key
                            ? _capture
                            : null,
                        sphere: _sphere,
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
                child: Stack(
                  children: [
                    _Bar(
                      item: current,
                      detail: detail,
                      capture: _capture,
                      sphere: _sphere,
                      album: widget.album,
                      panel: panel,
                      onPanel: _toggle,
                      onEdit: _editable(current, detail)
                          ? () => unawaited(_edit())
                          : null,
                      onStep: _step,
                      index: _index.value,
                      count: items.length,
                      actions: widget.actions,
                    ),
                    if (detail != null && current is RemotePhoto)
                      _Strip(
                        detail: detail,
                        capture: _capture,
                        locked: current.locked,
                      ),
                  ],
                ),
              ),
            ),
          ],
        );
        final body = Material(
          color: Color.fromRGBO(0, 0, 0, fade),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(child: stage),
              if (panel != null && pull == 0)
                _SidePanel(
                  child: switch (panel) {
                    _Panel.info => SingleChildScrollView(
                      padding: const EdgeInsets.fromLTRB(22, 64, 22, 22),
                      child: PhotoInfo(item: current),
                    ),
                    _Panel.comments
                        when current is RemotePhoto && widget.album != null =>
                      Padding(
                        padding: const EdgeInsets.only(top: 52),
                        child: PhotoThread(
                          thread: widget.album!.threadFor(current.workId),
                        ),
                      ),
                    _Panel.comments => const SizedBox.shrink(),
                  },
                ),
            ],
          ),
        );
        return PopScope<void>(
          canPop: panel == null,
          onPopInvokedWithResult: (didPop, _) {
            if (!didPop && panel != null) _panel.value = null;
          },
          child: body,
        );
      },
    ),
  );
}

class _SidePanel extends StatelessWidget {
  const _SidePanel({required this.child});
  final Widget child;

  @override
  Widget build(BuildContext context) => Container(
    width: 340,
    decoration: const BoxDecoration(
      color: NfColors.bgRaised,
      border: Border(left: BorderSide(color: NfColors.line)),
    ),
    child: child,
  );
}

class _Bar extends StatelessWidget {
  const _Bar({
    required this.item,
    required this.detail,
    required this.capture,
    required this.sphere,
    required this.album,
    required this.panel,
    required this.onPanel,
    required this.onEdit,
    required this.onStep,
    required this.index,
    required this.count,
    this.actions,
  });

  final PhotoItem item;
  final PhotoDetail? detail;
  final CaptureState capture;
  final Signal<bool> sphere;
  final AlbumSocial? album;
  final _Panel? panel;
  final void Function(_Panel panel) onPanel;
  final VoidCallback? onEdit;
  final void Function(int by) onStep;
  final int index;
  final int count;
  final ViewerActions? actions;

  /// How many actions sit in the bar before More, by width.
  static int _inline(WindowClass size) => switch (size) {
    WindowClass.compact => 1,
    WindowClass.medium => 3,
    _ => 6,
  };

  @override
  Widget build(BuildContext context) {
    final item = this.item;
    final detail = this.detail;
    final all = actions?.call(item, detail) ?? const <PhotoAction>[];
    // An album's heart is its like; a favorite moves under More.
    final social = album != null && item is RemotePhoto
        ? album!.threadFor(item.workId)
        : null;
    final listed = social == null
        ? all
        : [
            for (final action in all)
              if (action.key != 'favorite') action,
            for (final action in all)
              if (action.key == 'favorite') action,
          ];
    final limit = _inline(context.windowClass);
    final inline = listed.length > limit + 1
        ? listed.take(limit).toList()
        : listed;
    final rest = listed.skip(inline.length).toList();
    final still = detail != null && detail.media == GPhotoMedia.STILL;
    final raw =
        detail?.files.any((file) => file.role == GPhotoFileRole.RAW) ?? false;
    final compact = context.windowClass.isCompact;
    return Stack(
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
                  label: 'Back',
                  color: Colors.white,
                  onPressed: () => Navigator.of(context).pop(),
                ),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    compact
                        ? DateFormat.yMMMd().format(takenLocal(item))
                        : DateFormat.yMMMd().add_jm().format(takenLocal(item)),
                    style: nfText(14, weight: 600, color: Colors.white),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                if (item is LocalPhoto)
                  Padding(
                    padding: const EdgeInsets.only(right: 6),
                    child: NfChip('Not backed up', solid: true),
                  )
                else if (item case RemotePhoto(:final trashedAt?))
                  Padding(
                    padding: const EdgeInsets.only(right: 6),
                    child: NfChip(
                      daysLeft(daysLeftInTrash(trashedAt)),
                      solid: true,
                    ),
                  ),
                if (raw)
                  const Padding(
                    padding: EdgeInsets.only(right: 4),
                    child: Tooltip(
                      message: 'Shot with a RAW file beside it',
                      child: NfChip(
                        'RAW',
                        shape: NfChipShape.square,
                        look: NfChipLook.outline,
                        solid: true,
                      ),
                    ),
                  ),
                if (still && detail.isPanorama)
                  SignalBuilder(
                    builder: (context) => _Toggle(
                      icon: PhosphorIconsRegular.globe,
                      label: sphere.value
                          ? 'Show it flat'
                          : 'Look around in 360°',
                      on: sphere.value,
                      onPressed: () => sphere.value = !sphere.value,
                    ),
                  ),
                if (onEdit != null)
                  NfIconButton(
                    icon: PhosphorIconsRegular.slidersHorizontal,
                    label: still ? 'Edit' : 'Trim',
                    color: Colors.white,
                    onPressed: onEdit,
                  ),
                if (detail?.motionUrl != null)
                  SignalBuilder(
                    builder: (context) => _Toggle(
                      icon: capture.motionOn.value
                          ? PhosphorIconsRegular.pauseCircle
                          : PhosphorIconsRegular.playCircle,
                      label: capture.motionOn.value
                          ? 'Stop the motion'
                          : 'Play the motion',
                      on: capture.motionOn.value,
                      onPressed: capture.toggleMotion,
                    ),
                  ),
                if (social != null) ...[
                  LikeButton(thread: social, color: Colors.white),
                  SignalBuilder(
                    builder: (context) => _Toggle(
                      icon: PhosphorIconsRegular.chatCircle,
                      label: 'Comments',
                      on: panel == _Panel.comments,
                      count: social.comments.value?.length ?? 0,
                      onPressed: () => onPanel(_Panel.comments),
                    ),
                  ),
                ],
                for (final action in inline)
                  NfIconButton(
                    icon: action.icon,
                    label: action.label,
                    color: action.lit ? NfColors.heart : Colors.white,
                    onPressed: () => unawaited(action.run()),
                  ),
                _Toggle(
                  icon: PhosphorIconsRegular.info,
                  label: 'Details',
                  on: panel == _Panel.info,
                  onPressed: () => onPanel(_Panel.info),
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
}

/// A bar button that stays lit while what it shows is on.
class _Toggle extends StatelessWidget {
  const _Toggle({
    required this.icon,
    required this.label,
    required this.on,
    required this.onPressed,
    this.count = 0,
  });

  final IconData icon;
  final String label;
  final bool on;
  final VoidCallback onPressed;
  final int count;

  @override
  Widget build(BuildContext context) => Semantics(
    toggled: on,
    child: Material(
      color: on ? NfColors.surface3 : Colors.transparent,
      shape: const StadiumBorder(),
      clipBehavior: Clip.antiAlias,
      child: Tooltip(
        message: label,
        child: InkWell(
          onTap: onPressed,
          child: Container(
            height: 44,
            constraints: const BoxConstraints(minWidth: 44),
            padding: EdgeInsets.symmetric(horizontal: count > 0 ? 10 : 0),
            alignment: Alignment.center,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(icon, size: 20, color: Colors.white, semanticLabel: label),
                if (count > 0) ...[
                  const SizedBox(width: 6),
                  Text(
                    '$count',
                    style: nfText(
                      13,
                      weight: 600,
                      color: Colors.white,
                    ).copyWith(fontFeatures: NfType.tabular),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    ),
  );
}

/// A burst's frames and Top Shot's other shots along the bottom: picking
/// one shows it in the cover's place.
class _Strip extends StatelessWidget {
  const _Strip({
    required this.detail,
    required this.capture,
    required this.locked,
  });

  final PhotoDetail detail;
  final CaptureState capture;
  final bool locked;

  @override
  Widget build(BuildContext context) {
    final frames = stripFramesFor(detail);
    if (frames.isEmpty) return const SizedBox.shrink();
    return Align(
      alignment: Alignment.bottomCenter,
      child: SafeArea(
        child: Padding(
          padding: const EdgeInsets.only(bottom: 14, left: 12, right: 12),
          child: ClipRRect(
            borderRadius: BorderRadius.circular(12),
            child: Container(
              color: const Color(0x73000000),
              padding: const EdgeInsets.all(6),
              child: SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: SignalBuilder(
                  builder: (context) {
                    final picked = capture.picked.value;
                    return Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        for (final frame in frames)
                          Padding(
                            padding: const EdgeInsets.symmetric(horizontal: 3),
                            child: _StripThumb(
                              frame: frame,
                              locked: locked,
                              current: frame.cover
                                  ? picked == null
                                  : picked == frame.key,
                              onTap: () => capture.pick(frame),
                            ),
                          ),
                      ],
                    );
                  },
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// [detail]'s strip: its burst, then Top Shot's other frames.
List<StripFrame> stripFramesFor(PhotoDetail detail) =>
    stripFramesOf(
      coverId: detail.workId,
      burst: [
        for (final frame in detail.burstFrames)
          (
            workId: frame.workId,
            thumbUrl: frame.thumbUrl,
            thumbhash: frame.thumbhash,
            previewUrl: frame.previewUrl,
          ),
      ],
      frames: [
        for (final file in detail.files)
          if (file.role == GPhotoFileRole.FRAME)
            (id: file.id, url: file.url, mime: file.mime),
      ],
    ).map((frame) {
      // The cover of a capture that's only Top Shot frames is its own thumb.
      if (frame.cover && frame.thumbUrl == null && frame.thumbhash == null) {
        return StripFrame(
          key: frame.key,
          label: frame.label,
          thumbUrl: detail.thumbUrl,
          thumbhash: detail.thumbhash,
          cover: true,
        );
      }
      return frame;
    }).toList();

class _StripThumb extends StatelessWidget {
  const _StripThumb({
    required this.frame,
    required this.locked,
    required this.current,
    required this.onTap,
  });

  final StripFrame frame;
  final bool locked;
  final bool current;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final url = frame.thumbUrl ?? frame.pictureUrl;
    return Semantics(
      button: true,
      selected: current,
      label: frame.label,
      child: GestureDetector(
        onTap: onTap,
        child: AnimatedContainer(
          duration: NfMotion.fast,
          width: 52,
          height: 52,
          decoration: BoxDecoration(
            color: NfColors.surface2,
            borderRadius: BorderRadius.circular(8),
            border: Border.all(
              color: current ? NfColors.accent : Colors.transparent,
              width: 2,
            ),
          ),
          child: ClipRRect(
            borderRadius: BorderRadius.circular(6),
            child: Stack(
              fit: StackFit.expand,
              children: [
                if (frame.thumbhash case final hash?)
                  Image(image: ThumbHashImage(hash), fit: BoxFit.cover),
                if (url != null)
                  Image(
                    // A Top Shot frame is full size: decode it small.
                    image: ResizeImage(
                      photoImage(url, sealed: locked),
                      width: 128,
                      policy: ResizeImagePolicy.fit,
                    ),
                    fit: BoxFit.cover,
                    errorBuilder: (_, _, _) => const SizedBox.shrink(),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _Page extends StatefulWidget {
  const _Page({
    super.key,
    required this.item,
    required this.capture,
    required this.sphere,
    required this.onZoom,
  });

  final PhotoItem item;

  /// The clip and frame state, while this is the page shown.
  final CaptureState? capture;
  final ReadonlySignal<bool> sphere;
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
  final _previewShown = signal(false);
  var _zoomed = false;

  ReadonlySignal<PhotoDetail?>? get _detail => switch (widget.item) {
    RemotePhoto(:final workId) => photoDetails.of(workId),
    _ => null,
  };

  @override
  void initState() {
    super.initState();
    _transform.addListener(_onTransform);
    _zoomMotion.addListener(() {
      final tween = _zoomTween;
      if (tween != null) _transform.value = tween.value;
    });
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
    if (zoomed) widget.capture?.release();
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
    final title = DateFormat.yMMMd().format(takenLocal(item));
    final playback = getIt<PlaybackService>();
    switch (item) {
      case RemotePhoto(:final workId):
        final detail = _detail?.value ?? await photoDetails.read(workId);
        final sealed = item.locked;
        // Locked while its details were read: nothing of it may play now.
        if (sealed && !getIt<LockedFolderService>().unlocked.value) return;
        // A trimmed video plays as its trimmed cut.
        if (detail?.edit?.trimmedUrl case final trimmed?) {
          await playback.playFile(
            url: getIt<TokenStore>().absolute(trimmed),
            title: title,
            sealed: sealed,
          );
          return;
        }
        await getIt<ToastService>().attempt(
          () =>
              playback.playPhoto(workId: workId, title: title, sealed: sealed),
        );
      case LocalPhoto():
        final path = await originalPathOf(assetOf(item));
        if (path == null) return;
        await playback.playFile(url: path, title: title);
    }
  }

  @override
  Widget build(BuildContext context) {
    final item = widget.item;
    return LayoutBuilder(
      builder: (context, constraints) {
        if (item.isVideo) {
          return Center(
            child: Stack(
              alignment: Alignment.center,
              children: [
                _frame(constraints, item),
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
        return SignalBuilder(
          builder: (context) {
            final detail = _detail?.value;
            if (detail != null && detail.isPanorama && widget.sphere.value) {
              return PanoramaView(
                url: sphereSourceOf(detail),
                sealed: detail.locked,
                label: detail.fileName.isEmpty ? 'Panorama' : detail.fileName,
              );
            }
            return _zoomable(constraints, item);
          },
        );
      },
    );
  }

  Widget _frame(BoxConstraints constraints, PhotoItem item) {
    final aspect = item.aspectRatio ?? 1.5;
    final width = math.min(
      constraints.maxWidth,
      constraints.maxHeight * aspect,
    );
    return SizedBox(
      width: width,
      height: width / aspect,
      child: _picture(item),
    );
  }

  Widget _zoomable(BoxConstraints constraints, PhotoItem item) {
    final capture = widget.capture;
    return RawGestureDetector(
      gestures: {
        // Holding a motion photo plays its clip, as on a phone.
        if (capture != null)
          LongPressGestureRecognizer:
              GestureRecognizerFactoryWithHandlers<LongPressGestureRecognizer>(
                () => LongPressGestureRecognizer(
                  duration: const Duration(milliseconds: 280),
                ),
                (recognizer) => recognizer
                  ..onLongPressStart = (_) {
                    if (!_zoomed) capture.hold();
                  }
                  ..onLongPressEnd = (_) {
                    capture.release();
                  }
                  ..onLongPressCancel = capture.release,
              ),
        DoubleTapGestureRecognizer:
            GestureRecognizerFactoryWithHandlers<DoubleTapGestureRecognizer>(
              DoubleTapGestureRecognizer.new,
              (recognizer) => recognizer
                ..onDoubleTapDown = (details) {
                  _doubleTapAt = details.localPosition;
                }
                ..onDoubleTap = _toggleZoom,
            ),
      },
      child: InteractiveViewer(
        transformationController: _transform,
        maxScale: 6,
        panEnabled: true,
        child: SizedBox(
          width: constraints.maxWidth,
          height: constraints.maxHeight,
          child: Center(child: _frame(constraints, item)),
        ),
      ),
    );
  }

  Widget _picture(PhotoItem item) => switch (item) {
    RemotePhoto(:final thumbhash, :final thumbUrl, :final locked) =>
      SignalBuilder(
        builder: (context) {
          final detail = _detail?.value;
          final capture = widget.capture;
          final picked = capture?.picked.value;
          final frame = picked == null || detail == null
              ? null
              : stripFramesFor(detail)
                    .where((frame) => frame.key == picked)
                    .firstOrNull;
          final animated = detail != null && _animates(detail);
          final picture = item.isVideo
              ? detail?.posterUrl
              : animated
              ? null
              : detail?.previewUrl;
          final motion = detail?.motionUrl;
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
              if (picture != null) _fadeIn(photoImage(picture, sealed: locked)),
              if (animated) _animation(detail, locked),
              if (frame?.pictureUrl case final url?)
                Image(
                  key: ValueKey(url),
                  image: photoImage(url, sealed: locked),
                  fit: BoxFit.contain,
                  gaplessPlayback: true,
                  errorBuilder: (_, _, _) => const SizedBox.shrink(),
                ),
              if (capture != null && motion != null && capture.playing.value)
                ClipView(
                  url: motion,
                  loop: capture.looping.value,
                  onEnded: capture.ended,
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

  Widget _fadeIn(ImageProvider image) => AnimatedOpacity(
    opacity: _previewShown.value ? 1 : 0,
    duration: NfMotion.base,
    child: Image(
      image: image,
      fit: BoxFit.contain,
      frameBuilder: (context, child, frame, synchronous) {
        if (frame != null && !_previewShown.value) {
          scheduleMicrotask(() => _previewShown.value = true);
        }
        return child;
      },
      errorBuilder: (_, _, _) => const SizedBox.shrink(),
    ),
  );

  /// An animation plays from its original; Flutter draws GIF and WebP
  /// frames itself, and an AVIF's through the player.
  Widget _animation(PhotoDetail detail, bool locked) {
    final url = detail.originalUrl!;
    if (_isAvif(detail)) return ClipView(url: url, loop: true);
    return _fadeIn(photoImage(url, sealed: locked));
  }
}

/// Whether [detail] plays as an animation: an unedited one whose original
/// is still kept, as an edit or the optimized copy is one still frame.
bool _animates(PhotoDetail detail) =>
    detail.isAnimated && detail.edit == null && detail.originalUrl != null;

bool _isAvif(PhotoDetail detail) =>
    detail.fileName.toLowerCase().endsWith('.avif');

/// What a sphere is drawn from: the edit full size, or the original where
/// Flutter decodes it itself, else the preview. A sphere needs every pixel.
String sphereSourceOf(PhotoDetail detail) {
  final edited = detail.edit?.editedUrl;
  if (edited != null) return edited;
  final original = detail.originalUrl;
  if (original != null &&
      RegExp(
        r'\.(jpe?g|png|webp)$',
        caseSensitive: false,
      ).hasMatch(detail.fileName)) {
    return original;
  }
  return detail.previewUrl ?? detail.thumbUrl ?? '';
}
