// SPDX-License-Identifier: AGPL-3.0-only
//
// A timeline of photos to pick from and act on, with the viewer over it, as
// the web's `ScopeView.svelte`. The kind of view says what can be done: only
// the viewer's own photos change, and anyone else's are only saved.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';
import '../browse/work_browser.dart';
import 'album_sheets.dart';
import 'backup/backup_screen.dart';
import 'backup/backup_service.dart';
import 'backup/device_library.dart';
import 'edit_sheet.dart';
import 'link_sheet.dart';
import 'locked/locked_folder.dart';
import 'locked/unlock_sheet.dart';
import 'photo_actions.dart' as act;
import 'photo_models.dart';
import 'photo_saving.dart';
import 'photo_tile.dart';
import 'photo_viewer.dart';
import 'photos_service.dart';
import 'scoped_timeline.dart';
import 'selection.dart';
import 'selection_bar.dart';
import 'social/album_social.dart';
import 'timeline_view.dart';

enum ScopeKind {
  timeline,
  favorites,
  archive,
  trash,
  album,
  partner,

  /// Photos of the viewer's found some other way: a person's, a place's, a
  /// dot on the map (`PhotoSet`).
  found,
}

/// Actions a view puts first on its selection bar for what's picked, as a
/// person's page offers "Not them".
typedef ExtraActions = List<PhotoAction> Function(List<RemotePhoto> picked);

/// What a view of photos can do to them, from its selection bar or its
/// viewer.
class ScopeController {
  ScopeController({
    required this.source,
    required this.kind,
    this.album,
    this.social,
    this.onChanged,
    this.extraActions,
  });

  final ScopedTimeline source;
  final ScopeKind kind;

  /// The album shown, for [ScopeKind.album].
  final act.AlbumSummary? album;

  /// The album's likes and comments, which its viewer shows.
  final AlbumSocial? social;

  /// Follows anything that changes counts, for the page's heading.
  final VoidCallback? onChanged;

  final ExtraActions? extraActions;

  final selection = PhotoSelection();
  final busy = signal(false);

  String? get _me => getIt<SessionService>().viewer.value?.id;
  bool own(RemotePhoto photo) => photo.ownerId.isEmpty || photo.ownerId == _me;

  /// The photos picked, as read.
  List<RemotePhoto> get chosen {
    final ids = selection.ids.value;
    return [
      for (final item in source.items.value)
        if (item is RemotePhoto && ids.contains(item.workId)) item,
    ];
  }

  /// Whether a photo still belongs in this view after a change.
  bool belongs(RemotePhoto photo) {
    if (photo.locked) return false;
    if (kind == ScopeKind.trash) return photo.trashedAt != null;
    if (photo.trashedAt != null) return false;
    return switch (kind) {
      ScopeKind.favorites => photo.favorite,
      ScopeKind.archive => photo.archived,
      ScopeKind.timeline => !photo.archived,
      _ => true,
    };
  }

  static bool _inTimeline(RemotePhoto photo) =>
      !photo.locked && photo.trashedAt == null && !photo.archived;

  /// Show what a change made of [changed], here and in the timeline.
  void settle(List<RemotePhoto> changed) {
    source.apply(changed, belongs);
    selection.forget([
      for (final photo in changed)
        if (!belongs(photo)) photo.workId,
    ]);
    _changed();
    final photos = getIt<PhotosService>();
    if (!identical(photos.main, source)) {
      photos.main.apply(changed, _inTimeline);
    }
  }

  /// Photos that left for good, or for the Locked Folder.
  void drop(List<String> ids) {
    source.drop(ids);
    selection.forget(ids);
    _changed();
    final photos = getIt<PhotosService>();
    if (!identical(photos.main, source)) photos.main.drop(ids);
  }

  void _changed() {
    onChanged?.call();
    // The timeline's counts, and anything coming back into it.
    getIt<PhotosService>().landed();
  }

  /// Run [task] on [picked]'s photos of the viewer's own, saying when
  /// others were left as they were.
  Future<void> _onOwn<T>(
    List<RemotePhoto> picked,
    Future<T> Function(List<String> ids) task,
    void Function(T result, List<String> ids) done,
  ) async {
    final ids = [
      for (final photo in picked)
        if (own(photo)) photo.workId,
    ];
    final toasts = getIt<ToastService>();
    if (ids.isEmpty) {
      toasts.show(
        'Only your own photos can be changed here.',
        kind: ToastKind.error,
      );
      return;
    }
    busy.value = true;
    final result = await toasts.attempt(() => task(ids));
    busy.value = false;
    if (result == null) return;
    if (ids.length < picked.length) {
      final others = picked.length - ids.length;
      toasts.show(
        '$others of them ${others == 1 ? 'isn’t' : 'aren’t'} yours, so '
        '${others == 1 ? 'it’s' : 'they’re'} as before.',
      );
    }
    done(result, ids);
  }

  Future<void> favorite(List<RemotePhoto> picked) {
    final mine = picked.where(own);
    final on = !mine.every((photo) => photo.favorite);
    return _onOwn(
      picked,
      (ids) => act.setFavorite(ids, on),
      (r, _) => settle(r),
    );
  }

  Future<void> archive(List<RemotePhoto> picked, bool archived) =>
      _onOwn(picked, (ids) => act.setArchived(ids, archived), (changed, _) {
        settle(changed);
        getIt<ToastService>().show(
          archived
              ? 'Archived ${changed.length}'
              : 'Back in the timeline: ${changed.length}',
          kind: ToastKind.success,
        );
      });

  Future<void> trash(List<RemotePhoto> picked) =>
      _onOwn(picked, act.trash, (changed, _) {
        settle(changed);
        getIt<ToastService>().show(
          'Moved ${changed.length} to the trash',
          actionLabel: 'Undo',
          action: () => unawaited(_undoTrash(changed)),
        );
      });

  Future<void> _undoTrash(List<RemotePhoto> trashed) async {
    final back = await getIt<ToastService>().attempt(
      () => act.restore([for (final photo in trashed) photo.workId]),
    );
    if (back == null) return;
    unawaited(source.refresh().catchError((Object _) {}));
    _changed();
  }

  Future<void> restore(List<RemotePhoto> picked) =>
      _onOwn(picked, act.restore, (changed, _) {
        settle(changed);
        getIt<ToastService>().show(
          'Restored ${changed.length}',
          kind: ToastKind.success,
        );
      });

  Future<void> deleteForever(List<RemotePhoto> picked) async {
    final count = picked.where(own).length;
    final ok = await confirmAction(
      title: 'Delete $count for good?',
      message:
          'They’re gone from your library and your storage at once, and '
          'can’t be brought back.',
      confirmLabel: 'Delete for good',
      danger: true,
    );
    if (!ok) return;
    await _onOwn(picked, act.deleteForever, (gone, _) => drop(gone));
  }

  Future<void> addToAlbum(List<RemotePhoto> picked) async {
    final ids = [
      for (final photo in picked)
        if (own(photo)) photo.workId,
    ];
    if (ids.isEmpty) {
      getIt<ToastService>().show(
        'Only your own photos can go in an album.',
        kind: ToastKind.error,
      );
      return;
    }
    final album = await openAlbumPicker(ids);
    if (album != null && picked.length > 1) selection.clear();
  }

  Future<void> shareLink(List<RemotePhoto> picked) async {
    final ids = [
      for (final photo in picked)
        if (own(photo)) photo.workId,
    ];
    if (ids.isEmpty) return;
    await openLinkSheet(ids: ids);
  }

  Future<void> edit(List<RemotePhoto> picked, {PhotoDetail? detail}) async {
    final mine = picked.where(own).toList();
    if (mine.isEmpty) return;
    final location = detail?.location;
    final saved = await openEditSheet(
      mine,
      location: location == null
          ? null
          : (location.latitude, location.longitude),
    );
    if (saved == null) return;
    settle(saved);
    // A photo moved to another month comes back there.
    unawaited(source.refresh().catchError((Object _) {}));
  }

  Future<void> removeFromAlbum(List<RemotePhoto> picked) async {
    final album = this.album;
    if (album == null) return;
    busy.value = true;
    final done = await getIt<ToastService>().attempt(
      () => act.removeFromAlbum(album.id, [
        for (final photo in picked) photo.workId,
      ]),
    );
    busy.value = false;
    if (done == null) return;
    // Only what the viewer may take out went; read the album again.
    selection.clear();
    unawaited(source.refresh().catchError((Object _) {}));
    onChanged?.call();
  }

  Future<void> moveToLocked(List<RemotePhoto> picked) async {
    final ids = [
      for (final photo in picked)
        if (own(photo)) photo.workId,
    ];
    if (ids.isEmpty) return;
    if (!await openLockedFolder(
      reason: 'Unlock it to move ${ids.length == 1 ? 'this' : 'these'} there.',
    )) {
      return;
    }
    final moved = await getIt<ToastService>().attempt(
      () => getIt<LockedFolderService>().moveIn(ids),
      success: ids.length == 1
          ? 'Moved to your Locked Folder'
          : 'Moved ${ids.length} to your Locked Folder',
    );
    if (moved == null) return;
    // What this device drew of them before stays on its disk otherwise.
    final gone = moved.toSet();
    unawaited(
      forgetCachedPictures([
        for (final photo in picked)
          if (gone.contains(photo.workId)) photo,
      ]),
    );
    drop(moved);
  }

  /// Device copies of [picked] the library has, by their device ids.
  List<String> _onDevice(List<RemotePhoto> picked) {
    if (!hasCameraRoll || !getIt.isRegistered<PhotoBackupService>()) {
      return const [];
    }
    final backedUp = getIt<PhotoBackupService>().backedUp.value.ids.toSet();
    return [
      for (final photo in picked)
        if (photo.deviceAssetId case final id? when backedUp.contains(id)) id,
    ];
  }

  Future<void> deleteFromDevice(List<RemotePhoto> picked) async {
    final ids = _onDevice(picked);
    if (ids.isEmpty) return;
    final gone = await deleteDeviceCopies(ids);
    if (gone == null || gone == 0) return;
    getIt<ToastService>().show(
      gone == 1
          ? 'Deleted from this phone; it’s still in your library'
          : 'Deleted $gone from this phone; they’re still in your library',
      kind: ToastKind.success,
    );
  }

  /// What the selection bar offers for what's picked.
  List<PhotoAction> selectionActions() {
    final picked = chosen;
    final mine = picked.where(own).toList();
    final ownAny = mine.isNotEmpty;
    if (kind == ScopeKind.trash) {
      return [
        PhotoAction(
          key: 'restore',
          label: 'Restore',
          icon: PhosphorIconsRegular.arrowCounterClockwise,
          run: () => restore(picked),
        ),
        PhotoAction(
          key: 'delete',
          label: 'Delete for good',
          icon: PhosphorIconsRegular.trashSimple,
          danger: true,
          run: () => deleteForever(picked),
        ),
      ];
    }
    final allFavorite = ownAny && mine.every((photo) => photo.favorite);
    return [
      // The view's own come first: they're why it's open.
      ...?extraActions?.call(picked),
      if (ownAny)
        PhotoAction(
          key: 'favorite',
          label: allFavorite ? 'Unfavorite' : 'Favorite',
          icon: allFavorite
              ? PhosphorIconsFill.heart
              : PhosphorIconsRegular.heart,
          run: () => favorite(picked),
        ),
      if (ownAny && kind != ScopeKind.partner)
        PhotoAction(
          key: 'album',
          label: 'Add to album',
          icon: PhosphorIconsRegular.plusSquare,
          run: () => addToAlbum(picked),
        ),
      if (ownAny && kind != ScopeKind.album)
        PhotoAction(
          key: 'link',
          label: 'Share by link',
          icon: PhosphorIconsRegular.linkSimple,
          run: () => shareLink(picked),
        ),
      PhotoAction(
        key: 'download',
        label: hasCameraRoll ? 'Save to phone' : 'Download',
        icon: PhosphorIconsRegular.downloadSimple,
        run: () async {
          busy.value = true;
          await savePhotos(picked);
          busy.value = false;
        },
      ),
      if (ownAny)
        PhotoAction(
          key: 'edit',
          label: 'Edit date and place',
          icon: PhosphorIconsRegular.calendarDots,
          run: () => edit(picked),
        ),
      if (kind == ScopeKind.album && (album?.canAdd ?? false))
        PhotoAction(
          key: 'remove',
          label: 'Remove from album',
          icon: PhosphorIconsRegular.minusCircle,
          run: () => removeFromAlbum(picked),
        ),
      if (ownAny && kind == ScopeKind.archive)
        PhotoAction(
          key: 'unarchive',
          label: 'Unarchive',
          icon: PhosphorIconsRegular.boxArrowUp,
          run: () => archive(picked, false),
        )
      else if (ownAny && kind != ScopeKind.album)
        PhotoAction(
          key: 'archive',
          label: 'Archive',
          icon: PhosphorIconsRegular.archive,
          run: () => archive(picked, true),
        ),
      if (ownAny && kind != ScopeKind.album && kind != ScopeKind.partner)
        PhotoAction(
          key: 'locked',
          label: 'Move to Locked Folder',
          icon: PhosphorIconsRegular.lockSimple,
          run: () => moveToLocked(picked),
        ),
      if (_onDevice(picked).isNotEmpty)
        PhotoAction(
          key: 'device',
          label: 'Delete from this phone',
          icon: PhosphorIconsRegular.deviceMobileSlash,
          run: () => deleteFromDevice(picked),
        ),
      if (ownAny)
        PhotoAction(
          key: 'trash',
          label: 'Move to trash',
          icon: PhosphorIconsRegular.trash,
          danger: true,
          run: () => trash(picked),
        ),
    ];
  }

  /// The viewer over this view, at [item].
  void open(PhotoItem item) => openPhotoViewer(
    source.items,
    item,
    actions: viewerActions,
    onChanged: settle,
    album: social,
  );

  /// The viewer at [workId], when it's among what's been read.
  void openById(String workId) {
    for (final item in source.items.value) {
      if (item is RemotePhoto && item.workId == workId) {
        open(item);
        return;
      }
    }
  }

  /// What the viewer offers for the one shown.
  List<PhotoAction> viewerActions(PhotoItem item, PhotoDetail? detail) {
    if (item is! RemotePhoto) return const [];
    final one = [item];
    final save = PhotoAction(
      key: 'download',
      label: hasCameraRoll ? 'Save to phone' : 'Download',
      icon: PhosphorIconsRegular.downloadSimple,
      run: () => saveFromViewer(item, detail),
    );
    if (!own(item)) return [save];
    if (kind == ScopeKind.trash) {
      return [
        PhotoAction(
          key: 'restore',
          label: 'Restore',
          icon: PhosphorIconsRegular.arrowCounterClockwise,
          run: () => restore(one),
        ),
        PhotoAction(
          key: 'delete',
          label: 'Delete for good',
          icon: PhosphorIconsRegular.trashSimple,
          danger: true,
          run: () => deleteForever(one),
        ),
      ];
    }
    return [
      PhotoAction(
        key: 'favorite',
        label: item.favorite ? 'Unfavorite' : 'Favorite',
        icon: item.favorite
            ? PhosphorIconsFill.heart
            : PhosphorIconsRegular.heart,
        lit: item.favorite,
        run: () => favorite(one),
      ),
      PhotoAction(
        key: 'album',
        label: 'Add to album',
        icon: PhosphorIconsRegular.plusSquare,
        run: () => addToAlbum(one),
      ),
      PhotoAction(
        key: 'link',
        label: 'Share by link',
        icon: PhosphorIconsRegular.linkSimple,
        run: () => shareLink(one),
      ),
      save,
      PhotoAction(
        key: 'edit',
        label: 'Edit date and place',
        icon: PhosphorIconsRegular.calendarDots,
        run: () => edit(one, detail: detail),
      ),
      PhotoAction(
        key: 'archive',
        label: item.archived ? 'Unarchive' : 'Archive',
        icon: item.archived
            ? PhosphorIconsRegular.boxArrowUp
            : PhosphorIconsRegular.archive,
        run: () => archive(one, !item.archived),
      ),
      PhotoAction(
        key: 'locked',
        label: 'Move to Locked Folder',
        icon: PhosphorIconsRegular.lockSimple,
        run: () => moveToLocked(one),
      ),
      if (_onDevice(one).isNotEmpty)
        PhotoAction(
          key: 'device',
          label: 'Delete from this phone',
          icon: PhosphorIconsRegular.deviceMobileSlash,
          run: () => deleteFromDevice(one),
        ),
      PhotoAction(
        key: 'trash',
        label: 'Move to trash',
        icon: PhosphorIconsRegular.trash,
        danger: true,
        run: () => trash(one),
      ),
    ];
  }

  void dispose() => busy.dispose();
}

/// A timeline with picking, the selection bar over it, and the viewer.
class ScopeView extends StatelessWidget {
  const ScopeView({
    super.key,
    required this.controller,
    required this.header,
    required this.headerExtent,
    this.ownerName,
  });

  final ScopeController controller;
  final Widget header;
  final double headerExtent;
  final String? Function(String ownerId)? ownerName;

  void _open(PhotoItem item) => controller.open(item);

  @override
  Widget build(BuildContext context) {
    final controller = this.controller;
    final source = controller.source;
    final desktop = !hasCameraRoll;
    // Hidden tabs still register PopScopes with the shared route.
    final visible = Visibility.of(context);
    return SignalBuilder(
      builder: (context) {
        final active = controller.selection.active.value;
        final handlesBack = active && visible;
        return PopScope<void>(
          canPop: !handlesBack,
          onPopInvokedWithResult: (didPop, _) {
            if (!didPop && handlesBack) controller.selection.clear();
          },
          child: Stack(
            children: [
              Positioned.fill(
                child: PhotoTimeline(
                  source: source,
                  header: header,
                  headerExtent: headerExtent,
                  gutter: context.gutter,
                  selection: controller.selection,
                  onOpen: _open,
                  ownerName: ownerName,
                  onDownloadMonth: desktop
                      ? (month) {
                          final photos = [
                            for (final item in month.items ?? const [])
                              if (item is RemotePhoto) item,
                          ];
                          final others = photos.any(
                            (photo) => !controller.own(photo),
                          );
                          unawaited(
                            controller.kind == ScopeKind.timeline
                                ? saveZip(
                                    month: month.month,
                                    othersIncluded: others,
                                  )
                                : saveZip(
                                    workIds: [
                                      for (final photo in photos) photo.workId,
                                    ],
                                    othersIncluded: others,
                                  ),
                          );
                        }
                      : null,
                ),
              ),
              Positioned(
                top: 0,
                left: 0,
                right: 0,
                child: IgnorePointer(
                  ignoring: !active,
                  child: AnimatedSlide(
                    offset: active ? Offset.zero : const Offset(0, -1),
                    duration: MediaQuery.disableAnimationsOf(context)
                        ? Duration.zero
                        : const Duration(milliseconds: 220),
                    curve: Curves.easeOutCubic,
                    child: AnimatedOpacity(
                      opacity: active ? 1 : 0,
                      duration: const Duration(milliseconds: 160),
                      child: active
                          ? SelectionBar(
                              count: controller.selection.size.value,
                              actions: controller.selectionActions(),
                              busy: controller.busy.value,
                              onClear: controller.selection.clear,
                            )
                          : const SizedBox(height: 60),
                    ),
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

/// Pick photos of the viewer's own from their timeline to add to [album].
class AddToAlbumPage extends StatefulWidget {
  const AddToAlbumPage({super.key, required this.album, this.onAdded});

  final act.AlbumSummary album;
  final VoidCallback? onAdded;

  @override
  State<AddToAlbumPage> createState() => _AddToAlbumPageState();
}

class _AddToAlbumPageState extends State<AddToAlbumPage> {
  final _selection = PhotoSelection();
  final _busy = signal(false);

  Future<void> _add() async {
    final ids = _selection.ids.value.toList();
    if (ids.isEmpty) return;
    _busy.value = true;
    final done = await getIt<ToastService>().attempt(
      () => act.addToAlbum(widget.album.id, ids),
      success: 'Added ${ids.length} to ${widget.album.title}',
    );
    if (!mounted) return;
    _busy.value = false;
    if (done == null) return;
    widget.onAdded?.call();
    Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    final photos = getIt<PhotosService>();
    final me = getIt<SessionService>().viewer.value?.id;
    // A veto disables the iOS edge swipe before it can reach this page.
    final interceptBack = Theme.of(context).platform != TargetPlatform.iOS;
    return Scaffold(
      appBar: NfPageBar(
        title: 'Add to ${widget.album.title}',
        actions: [
          SignalBuilder(
            builder: (context) => Padding(
              padding: const EdgeInsets.only(right: 12),
              child: NfButton(
                label: _selection.active.value
                    ? 'Add ${_selection.size.value}'
                    : 'Add',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                busy: _busy.value,
                onPressed: _selection.active.value
                    ? () => unawaited(_add())
                    : null,
              ),
            ),
          ),
        ],
      ),
      body: SignalBuilder(
        builder: (context) {
          final handlesBack = interceptBack && _selection.active.value;
          return PopScope<void>(
            canPop: !handlesBack,
            onPopInvokedWithResult: (didPop, _) {
              if (!didPop && handlesBack) _selection.clear();
            },
            child: PhotoTimeline(
              source: photos.main,
              header: const SizedBox.shrink(),
              headerExtent: 0,
              gutter: context.gutter,
              selection: _selection,
              picking: true,
              canPick: (photo) => photo.ownerId.isEmpty || photo.ownerId == me,
              ownerName: photos.ownerName,
              onOpen: (_) {},
            ),
          );
        },
      ),
    );
  }
}

/// Push a page of the app's content area.
Future<void> pushPhotosPage(Widget page) =>
    getIt<NavService>().push<void>(page);
