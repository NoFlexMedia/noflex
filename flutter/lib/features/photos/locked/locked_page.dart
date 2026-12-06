// SPDX-License-Identifier: AGPL-3.0-only
//
// The Locked Folder, as the web's `/photos/locked`: setting it up, unlocking
// it, and what's in it while it's open. The window stays out of screenshots
// on Android while it's open, and leaving it (the page, the Photos tab, or
// the app) locks it.

import 'dart:async';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../services/tokens.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_field.dart';
import '../../../widgets/nf_state.dart';
import '../backup/hashing.dart';
import '../backup/photo_api.dart';
import '../backup/transports.dart';
import '../backup/upload_queue.dart';
import '../justify.dart';
import '../photo_models.dart';
import '../photo_saving.dart';
import '../photo_tile.dart';
import '../photo_viewer.dart';
import '../photos_header.dart';
import '../photos_service.dart';
import '../selection_bar.dart';
import '../upload_tray.dart';
import 'locked_folder.dart';

class LockedFolderPage extends StatefulWidget {
  const LockedFolderPage({super.key});

  @override
  State<LockedFolderPage> createState() => _LockedFolderPageState();
}

class _LockedFolderPageState extends State<LockedFolderPage> {
  final _folder = getIt<LockedFolderService>();
  late final void Function() _stopFollowingTab;
  UploadQueue? _uploads;

  /// The queue once anything's been added, for its tray.
  final _shownQueue = signal<UploadQueue?>(null);

  /// What's in it as the viewer steps through, empty once it locks, which
  /// closes the viewer.
  late final _items = computed<List<PhotoItem>>(
    () => _folder.photos.value ?? const [],
  );

  @override
  void initState() {
    super.initState();
    unawaited(setScreenSecure(true));
    unawaited(_folder.load());
    // Another tab hides this one without leaving it: lock as if it had.
    _stopFollowingTab = effect(() {
      if (getIt<NavService>().tab.value != ShellTab.photos) {
        untracked(_lockIfOpen);
      }
    });
  }

  @override
  void dispose() {
    _stopFollowingTab();
    _uploads?.cancel();
    _uploads?.dispose();
    _lockIfOpen();
    unawaited(setScreenSecure(false));
    super.dispose();
  }

  void _lockIfOpen() {
    if (_folder.unlocked.value || _folder.photos.value != null) {
      unawaited(_folder.lockNow().catchError((Object _) {}));
    }
  }

  UploadQueue get _queue => _uploads ??= _shownQueue.value = UploadQueue(
    api: GraphqlPhotoUploadApi(
      getIt<GraphqlService>(),
      getIt<TokenStore>(),
      locked: true,
      restore: true,
      moveIn: _moveInFound,
    ),
    transport: HttpTransport(),
    hasher: sha256OfFile,
    onFinished: (_, status) {
      if (status == UploadStatus.done) unawaited(_folder.loadPhotos());
    },
  );

  /// A file added here that's already out in Photos: that photo comes in.
  Future<void> _moveInFound(String workId) async {
    final moved = (await _folder.moveIn([workId])).toSet();
    final main = getIt<PhotosService>().main;
    // What this device drew of it before stays on its disk otherwise.
    unawaited(
      forgetCachedPictures([
        for (final month in main.months.value)
          for (final photo in month.assets ?? const <RemotePhoto>[])
            if (moved.contains(photo.workId)) photo,
      ]),
    );
    main.drop(moved);
    getIt<PhotosService>().landed();
  }

  Future<void> _add() async {
    // The system's picker hides the app; that mustn't lock it meanwhile.
    final picked = await _folder.holdOpen(
      () => FilePicker.pickFiles(
        type: FileType.custom,
        allowedExtensions: photoExtensions.toList(),
        dialogTitle: 'Add to your Locked Folder',
      ),
    );
    final paths = [
      for (final file in picked)
        if (file.path case final path? when readablePhotoName(path)) path,
    ];
    if (paths.isEmpty) return;
    _queue.add([
      for (final path in paths)
        UploadSource(
          key: path,
          fileName: '',
          size: 0,
          resolve: () async => path,
        ),
    ]);
  }

  Future<void> _moveOut(RemotePhoto photo) async {
    await getIt<ToastService>().attempt(
      () => _folder.moveOut([photo.workId]),
      success: 'Moved back to your photos',
    );
    getIt<PhotosService>().landed();
  }

  List<PhotoAction> _viewerActions(PhotoItem item, PhotoDetail? _) {
    if (item is! RemotePhoto) return const [];
    return [
      PhotoAction(
        key: 'out',
        label: 'Move out of Locked Folder',
        icon: PhosphorIconsRegular.lockSimpleOpen,
        run: () => _moveOut(item),
      ),
      PhotoAction(
        key: 'download',
        label: 'Save a copy',
        icon: PhosphorIconsRegular.downloadSimple,
        run: () => savePhotos([item]),
      ),
    ];
  }

  Future<void> _more() async {
    final photos = _folder.photos.value ?? const <RemotePhoto>[];
    await runFromMenu('Locked Folder', [
      if (photos.isNotEmpty)
        PhotoAction(
          key: 'zip',
          label: 'Save all',
          icon: PhosphorIconsRegular.fileZip,
          run: () => savePhotos(photos),
        ),
      PhotoAction(
        key: 'passphrase',
        label: 'Change passphrase…',
        icon: PhosphorIconsRegular.key,
        run: openChangePassphrase,
      ),
      PhotoAction(
        key: 'reset',
        label: 'Delete Locked Folder…',
        icon: PhosphorIconsRegular.trash,
        danger: true,
        run: _reset,
      ),
    ]);
  }

  Future<void> _reset() => openResetLockedFolder();

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: const PhotosBar(title: 'Locked Folder', uploads: false),
    body: Stack(
      children: [
        Positioned.fill(
          child: SignalBuilder(
            builder: (context) {
              final folder = _folder.folder.value;
              final error = _folder.error.value;
              if (folder == null) {
                if (error != null) {
                  return NfState.error(
                    title: 'The Locked Folder couldn’t load',
                    message: error,
                    retry: () => unawaited(_folder.load()),
                  );
                }
                return const Center(child: CircularProgressIndicator());
              }
              if (!folder.setUp) return const _SetUp();
              if (!_folder.unlocked.value) {
                return _Unlock(onForgot: () => unawaited(_reset()));
              }
              return _Open(
                items: _items,
                onAdd: () => unawaited(_add()),
                onMore: () => unawaited(_more()),
                actions: _viewerActions,
              );
            },
          ),
        ),
        Positioned(
          left: 0,
          right: 0,
          bottom: 0,
          child: SignalBuilder(
            builder: (context) => switch (_shownQueue.value) {
              final queue? => UploadTray(queue: queue),
              null => const SizedBox.shrink(),
            },
          ),
        ),
      ],
    ),
  );
}

/// A form in the middle of the page, at a readable width.
class _Intro extends StatelessWidget {
  const _Intro({required this.children});
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Center(
    child: SingleChildScrollView(
      padding: EdgeInsets.all(context.gutter),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 520),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Align(
              alignment: Alignment.centerLeft,
              child: Container(
                width: 60,
                height: 60,
                decoration: BoxDecoration(
                  color: NfColors.accentSoft,
                  borderRadius: BorderRadius.circular(18),
                ),
                child: const Icon(
                  PhosphorIconsRegular.lockSimple,
                  size: 28,
                  color: NfColors.accent,
                ),
              ),
            ),
            const SizedBox(height: 16),
            ...children,
          ],
        ),
      ),
    ),
  );
}

class _SetUp extends StatefulWidget {
  const _SetUp();

  @override
  State<_SetUp> createState() => _SetUpState();
}

class _SetUpState extends State<_SetUp> {
  final _passphrase = TextEditingController();
  final _again = TextEditingController();
  final _busy = signal(false);
  final _error = signal<String?>(null);

  @override
  void dispose() {
    _passphrase.dispose();
    _again.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final passphrase = _passphrase.text;
    if (passphrase.length < lockedMinChars) {
      _error.value = 'Use at least $lockedMinChars characters.';
      return;
    }
    if (passphrase != _again.text) {
      _error.value = 'The two don’t match.';
      return;
    }
    _busy.value = true;
    _error.value = null;
    try {
      await getIt<LockedFolderService>().setUp(passphrase);
    } on Exception catch (cause) {
      _error.value = cause.toString();
    } finally {
      _passphrase.clear();
      _again.clear();
      if (mounted) _busy.value = false;
    }
  }

  @override
  Widget build(BuildContext context) => _Intro(
    children: [
      Text('Locked Folder', style: NfType.display),
      const SizedBox(height: 10),
      Text(
        'Photos you move here are sealed under a passphrase only you know. '
        'They leave your timeline, search and everywhere else, and show only '
        'here, while you’ve unlocked it.',
        style: NfType.bodyMuted,
      ),
      const SizedBox(height: 14),
      Container(
        padding: const EdgeInsets.all(14),
        decoration: BoxDecoration(
          color: NfColors.dangerSoft,
          borderRadius: BorderRadius.circular(NfRadii.m),
        ),
        child: Text(
          'Nobody can recover the passphrase, administrators included. '
          'Forget it and the only way back in is to delete everything in the '
          'folder.',
          style: nfText(14, height: 1.45),
        ),
      ),
      const SizedBox(height: 18),
      NfField(
        controller: _passphrase,
        label: 'Passphrase',
        obscure: true,
        autocorrect: false,
        autofillHints: const [AutofillHints.newPassword],
      ),
      const SizedBox(height: 12),
      NfField(
        controller: _again,
        label: 'Again',
        obscure: true,
        autocorrect: false,
        autofillHints: const [AutofillHints.newPassword],
        onSubmitted: (_) => unawaited(_submit()),
      ),
      SignalBuilder(
        builder: (context) => Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (_error.value case final error?) ...[
              const SizedBox(height: 8),
              Text(error, style: nfText(13, color: NfColors.danger)),
            ],
            const SizedBox(height: 16),
            NfButton(
              label: 'Set up Locked Folder',
              style: NfButtonStyle.primary,
              busy: _busy.value,
              onPressed: () => unawaited(_submit()),
            ),
          ],
        ),
      ),
      const SizedBox(height: 16),
      Text(
        'It protects these photos from someone with the server’s disks and '
        'from its administrators browsing them. It can’t protect them from '
        'whoever runs the server changing it to watch while you’ve unlocked '
        'it.',
        style: NfType.caption,
      ),
    ],
  );
}

class _Unlock extends StatefulWidget {
  const _Unlock({required this.onForgot});
  final VoidCallback onForgot;

  @override
  State<_Unlock> createState() => _UnlockState();
}

class _UnlockState extends State<_Unlock> {
  final _passphrase = TextEditingController();
  final _busy = signal(false);
  final _error = signal<String?>(null);

  @override
  void dispose() {
    _passphrase.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_passphrase.text.isEmpty) return;
    _busy.value = true;
    _error.value = null;
    try {
      await getIt<LockedFolderService>().unlock(_passphrase.text);
    } on Exception catch (cause) {
      _error.value = cause.toString();
    } finally {
      _passphrase.clear();
      if (mounted) _busy.value = false;
    }
  }

  @override
  Widget build(BuildContext context) => _Intro(
    children: [
      Text('Locked Folder', style: NfType.display),
      const SizedBox(height: 10),
      Text(
        'Enter your passphrase to see what’s in it. It stays unlocked here '
        'for ten minutes, until you leave it, or until NoFlex goes to the '
        'background.',
        style: NfType.bodyMuted,
      ),
      const SizedBox(height: 18),
      NfField(
        controller: _passphrase,
        label: 'Passphrase',
        obscure: true,
        autofocus: true,
        autocorrect: false,
        autofillHints: const [AutofillHints.password],
        onSubmitted: (_) => unawaited(_submit()),
      ),
      SignalBuilder(
        builder: (context) => Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (_error.value case final error?) ...[
              const SizedBox(height: 8),
              Text(error, style: nfText(13, color: NfColors.danger)),
            ],
            const SizedBox(height: 16),
            NfButton(
              label: 'Unlock',
              style: NfButtonStyle.primary,
              busy: _busy.value,
              onPressed: () => unawaited(_submit()),
            ),
          ],
        ),
      ),
      const SizedBox(height: 10),
      Align(
        alignment: Alignment.centerLeft,
        child: TextButton(
          onPressed: widget.onForgot,
          child: Text(
            'Forgot your passphrase?',
            style: nfText(14, weight: 600, color: NfColors.accent),
          ),
        ),
      ),
    ],
  );
}

/// What's in the folder while it's open.
class _Open extends SignalWidget {
  const _Open({
    required this.items,
    required this.onAdd,
    required this.onMore,
    required this.actions,
  });

  final ReadonlySignal<List<PhotoItem>> items;
  final VoidCallback onAdd;
  final VoidCallback onMore;
  final ViewerActions actions;

  @override
  Widget build(BuildContext context) {
    final folder = getIt<LockedFolderService>();
    final photos = folder.photos.value;
    final gutter = context.gutter;
    final count = photos?.length ?? 0;
    final head = Padding(
      padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 14),
      child: Row(
        children: [
          Expanded(
            child: Text(
              '$count ${count == 1 ? 'item' : 'items'} · locks in '
              '${folder.remaining.value}',
              style: nfText(
                14,
                color: NfColors.text2,
              ).copyWith(fontFeatures: NfType.tabular),
            ),
          ),
          NfIconButton(
            icon: PhosphorIconsRegular.plus,
            label: 'Add',
            onPressed: onAdd,
          ),
          const SizedBox(width: 4),
          NfButton(
            label: 'Lock now',
            style: NfButtonStyle.primary,
            size: NfButtonSize.small,
            icon: const Icon(PhosphorIconsRegular.lockSimple, size: 16),
            onPressed: () =>
                unawaited(getIt<ToastService>().attempt(folder.lockNow)),
          ),
          NfIconButton(
            icon: PhosphorIconsRegular.dotsThreeVertical,
            label: 'More',
            onPressed: onMore,
          ),
        ],
      ),
    );
    if (photos == null) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          head,
          Padding(
            padding: EdgeInsets.symmetric(horizontal: gutter),
            child: const NfSkeleton(height: 240),
          ),
        ],
      );
    }
    if (photos.isEmpty) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          head,
          const Expanded(
            child: NfState(
              icon: PhosphorIconsRegular.lockSimple,
              title: 'Nothing locked away yet',
              message:
                  'Add photos here, or pick some in your timeline and choose '
                  'Move to Locked Folder.',
            ),
          ),
        ],
      );
    }
    return LayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.maxWidth - gutter * 2;
        final target = width >= 1100 ? 220.0 : (width >= 640 ? 170.0 : 112.0);
        final rows = justify<PhotoItem>(
          photos,
          (item) => item.aspectRatio,
          width: width,
          target: target,
          gap: 4,
        );
        return ListView.builder(
          padding: EdgeInsets.only(bottom: 32 + context.gutter),
          itemCount: rows.length + 1,
          itemBuilder: (context, index) {
            if (index == 0) return head;
            final row = rows[index - 1];
            return Padding(
              padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 4),
              child: SizedBox(
                height: row.height,
                child: Stack(
                  children: [
                    for (final tile in row.tiles)
                      Positioned(
                        left: tile.x,
                        width: tile.width,
                        top: 0,
                        bottom: 0,
                        child: PhotoTile(
                          key: ValueKey(tile.item.key),
                          item: tile.item,
                          onOpen: () => openPhotoViewer(
                            items,
                            tile.item,
                            actions: actions,
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            );
          },
        );
      },
    );
  }
}

/// Change the folder's passphrase, from its page or from Photos settings.
Future<void> openChangePassphrase() =>
    getIt<NavService>().openSheet<void>((context) => const _ChangePassphrase());

/// Delete the folder and what's in it, which is also how a forgotten
/// passphrase starts over.
Future<void> openResetLockedFolder() =>
    getIt<NavService>().openSheet<void>((context) => const _ResetFolder());

class _ChangePassphrase extends StatefulWidget {
  const _ChangePassphrase();

  @override
  State<_ChangePassphrase> createState() => _ChangePassphraseState();
}

class _ChangePassphraseState extends State<_ChangePassphrase> {
  final _current = TextEditingController();
  final _next = TextEditingController();
  final _again = TextEditingController();
  final _error = signal<String?>(null);
  final _busy = signal(false);

  @override
  void dispose() {
    _current.dispose();
    _next.dispose();
    _again.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    if (_next.text.length < lockedMinChars) {
      _error.value = 'Use at least $lockedMinChars characters.';
      return;
    }
    if (_next.text != _again.text) {
      _error.value = 'The new ones don’t match.';
      return;
    }
    _busy.value = true;
    try {
      await getIt<LockedFolderService>().change(_current.text, _next.text);
      getIt<ToastService>().show('Passphrase changed', kind: ToastKind.success);
      if (mounted) Navigator.of(context).pop();
    } on Exception catch (cause) {
      _error.value = cause.toString();
    } finally {
      if (mounted) _busy.value = false;
    }
  }

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
    padding: EdgeInsets.fromLTRB(
      22,
      20,
      22,
      22 + MediaQuery.viewInsetsOf(context).bottom,
    ),
    child: SignalBuilder(
      builder: (context) => Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Change passphrase', style: NfType.sectionTitle),
          const SizedBox(height: 4),
          Text('What’s in the folder stays as it is.', style: NfType.small),
          const SizedBox(height: 16),
          NfField(
            controller: _current,
            label: 'Current passphrase',
            obscure: true,
          ),
          const SizedBox(height: 12),
          NfField(controller: _next, label: 'New passphrase', obscure: true),
          const SizedBox(height: 12),
          NfField(
            controller: _again,
            label: 'New passphrase again',
            obscure: true,
            onSubmitted: (_) => unawaited(_save()),
          ),
          if (_error.value case final error?) ...[
            const SizedBox(height: 8),
            Text(error, style: nfText(13, color: NfColors.danger)),
          ],
          const SizedBox(height: 18),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              NfButton(
                label: 'Cancel',
                style: NfButtonStyle.ghost,
                onPressed: () => Navigator.of(context).pop(),
              ),
              const SizedBox(width: 10),
              NfButton(
                label: 'Change',
                style: NfButtonStyle.primary,
                busy: _busy.value,
                onPressed: () => unawaited(_save()),
              ),
            ],
          ),
        ],
      ),
    ),
  );
}

class _ResetFolder extends StatefulWidget {
  const _ResetFolder();

  @override
  State<_ResetFolder> createState() => _ResetFolderState();
}

class _ResetFolderState extends State<_ResetFolder> {
  final _typed = TextEditingController();
  final _password = TextEditingController();
  final _matches = signal(false);

  @override
  void dispose() {
    _typed.dispose();
    _password.dispose();
    super.dispose();
  }

  Future<void> _reset() async {
    final done = await getIt<ToastService>().attempt(() async {
      await getIt<LockedFolderService>().reset(
        _typed.text.trim(),
        _password.text,
      );
      return true;
    }, success: 'Locked Folder deleted');
    if (done != null && mounted) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.fromLTRB(
      22,
      20,
      22,
      22 + MediaQuery.viewInsetsOf(context).bottom,
    ),
    child: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('Delete Locked Folder', style: NfType.sectionTitle),
        const SizedBox(height: 6),
        Text(
          'Everything in it is deleted for good, and you set it up again '
          'with a new passphrase.',
          style: NfType.small,
        ),
        const SizedBox(height: 16),
        Text.rich(
          TextSpan(
            text: 'Type ',
            children: [
              TextSpan(text: lockedResetPhrase, style: nfText(14, weight: 650)),
              const TextSpan(text: ' to confirm'),
            ],
          ),
          style: nfText(14, color: NfColors.text2),
        ),
        const SizedBox(height: 8),
        NfField(
          controller: _typed,
          autocorrect: false,
          onChanged: (value) =>
              _matches.value = value.trim() == lockedResetPhrase,
        ),
        const SizedBox(height: 12),
        NfField(
          controller: _password,
          label: 'Your account password',
          obscure: true,
          autofillHints: const [AutofillHints.password],
        ),
        const SizedBox(height: 18),
        Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            NfButton(
              label: 'Cancel',
              style: NfButtonStyle.ghost,
              onPressed: () => Navigator.of(context).pop(),
            ),
            const SizedBox(width: 10),
            SignalBuilder(
              builder: (context) => NfButton(
                label: 'Delete everything in it',
                style: NfButtonStyle.danger,
                onPressed: _matches.value ? () => unawaited(_reset()) : null,
              ),
            ),
          ],
        ),
      ],
    ),
  );
}
