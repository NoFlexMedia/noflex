// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos: the viewer's own library. Without one, it offers to start it, or
// says an administrator hasn't turned Photos on for them.

import 'dart:async';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_state.dart';
import 'backup/backup_screen.dart';
import 'backup/backup_service.dart';
import 'backup/device_library.dart';
import 'backup/upload_queue.dart';
import 'library_settings_sheet.dart';
import 'photo_models.dart';
import 'photo_viewer.dart';
import 'photos_service.dart';
import 'timeline_view.dart';
import 'upload_tray.dart';

const _headerExtent = 104.0;

class PhotosScreen extends StatefulWidget {
  const PhotosScreen({super.key});

  @override
  State<PhotosScreen> createState() => _PhotosScreenState();
}

class _PhotosScreenState extends State<PhotosScreen> {
  late final void Function() _stopVisits;

  @override
  void initState() {
    super.initState();
    // Read when first shown, and again on coming back to it.
    _stopVisits = effect(() {
      if (getIt<NavService>().tab.value == ShellTab.photos &&
          getIt<SessionService>().phase.value == AppPhase.app) {
        untracked(() => unawaited(getIt<PhotosService>().load()));
      }
    });
  }

  @override
  void dispose() {
    _stopVisits();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    body: SafeArea(
      bottom: false,
      child: Stack(
        children: [
          const Positioned.fill(child: _Body()),
          const Positioned(left: 0, right: 0, bottom: 0, child: UploadTray()),
        ],
      ),
    ),
  );
}

class _Body extends SignalWidget {
  const _Body();

  @override
  Widget build(BuildContext context) {
    final photos = getIt<PhotosService>();
    final gutter = context.gutter;
    final error = photos.error.value;
    if (!photos.loaded.value) {
      if (error != null) {
        return NfState.error(
          title: 'Photos couldn’t load',
          message: error,
          retry: () => unawaited(photos.load()),
        );
      }
      return Padding(
        padding: EdgeInsets.fromLTRB(gutter, 24, gutter, 0),
        child: const Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            NfSkeleton(width: 220, height: 56),
            SizedBox(height: 20),
            Expanded(child: NfSkeleton()),
          ],
        ),
      );
    }
    if (photos.library.value == null) {
      final canCreate =
          getIt<SessionService>().canCreatePhotos.value ||
          (photos.policy.value?.canCreateLibrary ?? false);
      return canCreate
          ? const _Welcome()
          : const NfState(
              icon: PhosphorIconsRegular.lockSimple,
              title: 'Photos isn’t on for you yet',
              message:
                  'An administrator chooses who can keep a Photos library on '
                  'this server. Ask them to turn it on for your account.',
            );
    }
    final header = Padding(
      padding: EdgeInsets.fromLTRB(gutter, 20, gutter, 12),
      child: const _Header(),
    );
    if (photos.timeline.value.isEmpty) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(height: _headerExtent, child: header),
          Expanded(
            child: NfState(
              icon: PhosphorIconsRegular.images,
              title: 'Nothing here yet',
              message: hasCameraRoll
                  ? 'Back up this phone’s photos and videos, or upload them '
                        'from the web.'
                  : 'Upload photos and videos from this computer. Your phone '
                        'can back up here too, from the NoFlex app.',
              actionLabel: hasCameraRoll ? 'Set up backup' : 'Upload',
              onAction: hasCameraRoll ? _openBackup : _pickFiles,
            ),
          ),
        ],
      );
    }
    return PhotoTimeline(
      header: header,
      headerExtent: _headerExtent,
      gutter: gutter,
      onOpen: (item) => openPhotoViewer(photos.items.value, item),
    );
  }
}

void _openBackup() => unawaited(getIt<NavService>().push(const BackupScreen()));

Future<void> _pickFiles() async {
  final picked = await FilePicker.pickFiles(
    // By extension: no MIME type names RAW formats.
    type: FileType.custom,
    allowedExtensions: photoExtensions.toList(),
    dialogTitle: 'Upload photos and videos',
  );
  final paths = [
    for (final file in picked)
      if (file.path != null) file.path!,
  ];
  if (paths.isEmpty) return;
  final ignored = getIt<PhotosService>().uploadFiles(paths);
  final toasts = getIt<ToastService>();
  if (ignored == paths.length) {
    toasts.show(
      'None of those are photos or videos NoFlex reads.',
      kind: ToastKind.error,
    );
  } else if (ignored > 0) {
    toasts.show(
      'Left out ${countOf(ignored, 'file')} that '
      '${ignored == 1 ? 'isn’t a photo or video' : 'aren’t photos or videos'}.',
    );
  }
}

class _Header extends SignalWidget {
  const _Header();

  @override
  Widget build(BuildContext context) {
    final photos = getIt<PhotosService>();
    final library = photos.library.value!;
    final used = library.usage.storedBytes + library.usage.reservedBytes;
    final total = photos.total.value;
    final quota = library.quotaBytes;
    final compact = context.windowClass.isCompact;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('Photos', style: NfType.pageTitle),
              const SizedBox(height: 4),
              Text(
                '${countOf(total, 'photo or video', 'photos and videos')} · '
                '${used > 0 ? bytes(used) : '0 B'}'
                '${quota != null ? ' of ${bytes(quota)}' : ''}',
                style: NfType.small,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ],
          ),
        ),
        if (hasCameraRoll) const _BackupChip(),
        if (!Platform.isIOS && !Platform.isAndroid)
          compact
              ? NfIconButton(
                  icon: PhosphorIconsRegular.uploadSimple,
                  label: 'Upload',
                  onPressed: () => unawaited(_pickFiles()),
                )
              : NfButton(
                  label: 'Upload',
                  style: NfButtonStyle.primary,
                  icon: const Icon(PhosphorIconsRegular.uploadSimple),
                  onPressed: () => unawaited(_pickFiles()),
                ),
        const SizedBox(width: 4),
        NfIconButton(
          icon: PhosphorIconsRegular.gearSix,
          label: 'Photos settings',
          onPressed: () => unawaited(openLibrarySettings()),
        ),
      ],
    );
  }
}

/// Where backup stands, and the way to its settings.
class _BackupChip extends SignalWidget {
  const _BackupChip();

  @override
  Widget build(BuildContext context) {
    final backup = getIt<PhotoBackupService>();
    final settings = backup.settings.value;
    final queue = backup.queue.value;
    final left = queue == null
        ? 0
        : queue.items.value.where((item) => item.active).length;
    final (icon, label) = !settings.enabled
        ? (PhosphorIconsRegular.cloudArrowUp, 'Back up')
        : queue?.halted.value != null
        ? (PhosphorIconsRegular.warningCircle, 'Storage full')
        : backup.waitingFor.value != null
        ? (PhosphorIconsRegular.pause, backup.waitingFor.value!)
        : left > 0
        ? (PhosphorIconsRegular.cloudArrowUp, '$left left')
        : (PhosphorIconsRegular.checkCircle, 'Backed up');
    return NfButton(
      label: label,
      size: NfButtonSize.small,
      style: NfButtonStyle.ghost,
      icon: Icon(icon, size: 16),
      onPressed: _openBackup,
    );
  }
}

class _Welcome extends StatefulWidget {
  const _Welcome();

  @override
  State<_Welcome> createState() => _WelcomeState();
}

class _WelcomeState extends State<_Welcome> {
  final _name = TextEditingController(text: 'Photos');
  final _creating = signal(false);

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _create() async {
    _creating.value = true;
    final name = _name.text.trim();
    await getIt<ToastService>().attempt(
      () => getIt<PhotosService>().create(name.isEmpty ? 'Photos' : name),
    );
    if (mounted) _creating.value = false;
  }

  @override
  Widget build(BuildContext context) => Center(
    child: SingleChildScrollView(
      padding: EdgeInsets.all(context.gutter),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 520),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Container(
              width: 60,
              height: 60,
              decoration: BoxDecoration(
                color: NfColors.accentSoft,
                borderRadius: BorderRadius.circular(18),
              ),
              child: const Icon(
                PhosphorIconsRegular.images,
                size: 28,
                color: NfColors.accent,
              ),
            ),
            const SizedBox(height: 16),
            Text('Your photos, on your server', style: NfType.display),
            const SizedBox(height: 10),
            Text(
              'Back up your phone and upload from here. Your library is yours '
              'alone: nobody else on this server can see it, administrators '
              'included, and it’s encrypted on disk.',
              style: NfType.bodyMuted,
            ),
            const SizedBox(height: 20),
            NfField(
              controller: _name,
              label: 'Library name',
              onSubmitted: (_) => unawaited(_create()),
            ),
            const SizedBox(height: 14),
            SignalBuilder(
              builder: (context) => NfButton(
                label: 'Start my library',
                style: NfButtonStyle.primary,
                busy: _creating.value,
                onPressed: () => unawaited(_create()),
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

/// "1 photo", "3 photos".
String countOf(int count, String one, [String? many]) =>
    '$count ${count == 1 ? one : many ?? '${one}s'}';

/// The viewer over everything, starting at [item].
void openPhotoViewer(List<PhotoItem> items, PhotoItem item) {
  final index = items.indexWhere((candidate) => candidate.key == item.key);
  unawaited(
    getIt<NavService>().pushFullWindow<void>(
      PhotoViewer(items: items, initial: index < 0 ? 0 : index),
    ),
  );
}
