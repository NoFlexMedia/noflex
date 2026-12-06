// SPDX-License-Identifier: AGPL-3.0-only
//
// Backing up this phone: whether it's on, where it stands, which albums,
// when it may run, and freeing up the space of what's backed up.

import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../layout/window.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../utils/format.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_overlays.dart';
import '../../../widgets/nf_state.dart';
import '../../account/account_widgets.dart';
import '../../browse/work_browser.dart';
import 'backup_service.dart';
import 'device_library.dart';
import 'free_up.dart';
import 'upload_queue.dart';

class BackupScreen extends StatefulWidget {
  const BackupScreen({super.key});

  @override
  State<BackupScreen> createState() => _BackupScreenState();
}

class _BackupScreenState extends State<BackupScreen> {
  @override
  void initState() {
    super.initState();
    unawaited(getIt<PhotoBackupService>().loadAlbums());
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: const NfPageBar(title: 'Back up this phone'),
    body: SignalBuilder(
      builder: (context) {
        final backup = getIt<PhotoBackupService>();
        final settings = backup.settings.value;
        final access = backup.access.value;
        final gutter = context.gutter;
        return ListView(
          padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 32),
          children: [
            Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 640),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (!settings.enabled)
                      const _Off()
                    else ...[
                      const _Status(),
                      const SizedBox(height: 16),
                      if (access == DeviceAccess.limited) ...[
                        NfPanel(
                          child: Row(
                            children: [
                              const Icon(
                                PhosphorIconsRegular.lockSimple,
                                color: NfColors.text2,
                              ),
                              const SizedBox(width: 12),
                              Expanded(
                                child: Text(
                                  'NoFlex sees only the photos you’ve '
                                  'chosen, so only those back up.',
                                  style: NfType.small,
                                ),
                              ),
                              NfButton(
                                label: 'Choose more',
                                size: NfButtonSize.small,
                                onPressed: () => unawaited(backup.pickMore()),
                              ),
                            ],
                          ),
                        ),
                        const SizedBox(height: 16),
                      ],
                      AccountToggle(
                        title: 'Back up',
                        detail:
                            'Photos and videos go to your library as '
                            'they’re taken.',
                        value: true,
                        onChanged: (_) => unawaited(
                          backup.update(settings.copyWith(enabled: false)),
                        ),
                      ),
                      AccountToggle(
                        title: 'Only on Wi-Fi',
                        detail:
                            'Wait for Wi-Fi or a wired connection rather '
                            'than use mobile data.',
                        value: settings.wifiOnly,
                        onChanged: (value) => unawaited(
                          backup.update(settings.copyWith(wifiOnly: value)),
                        ),
                      ),
                      AccountToggle(
                        title: 'Only while charging',
                        detail: 'Wait until the phone is plugged in.',
                        value: settings.chargingOnly,
                        onChanged: (value) => unawaited(
                          backup.update(settings.copyWith(chargingOnly: value)),
                        ),
                      ),
                      const SizedBox(height: 20),
                      Text('ALBUMS', style: NfType.eyebrow),
                      const SizedBox(height: 6),
                      const _Albums(),
                      const SizedBox(height: 24),
                      const _FreeUpSpace(),
                    ],
                  ],
                ),
              ),
            ),
          ],
        );
      },
    ),
  );
}

class _Off extends StatelessWidget {
  const _Off();

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 24),
    child: NfState(
      icon: PhosphorIconsRegular.cloudArrowUp,
      title: 'Back up this phone',
      message:
          'Photos and videos on this phone go to your library on your '
          'server, as they’re taken. NoFlex asks to see your photos, and '
          'their locations, to keep them as they are.',
      actionLabel: 'Turn on backup',
      onAction: () async {
        final on = await getIt<PhotoBackupService>().enable();
        if (!on) {
          getIt<ToastService>().show(
            Platform.isIOS
                ? 'NoFlex can’t see your photos. Allow it in Settings → '
                      'NoFlex → Photos.'
                : 'NoFlex can’t see your photos. Allow it in the app’s '
                      'settings.',
            kind: ToastKind.error,
          );
        }
      },
    ),
  );
}

class _Status extends SignalWidget {
  const _Status();

  @override
  Widget build(BuildContext context) {
    final backup = getIt<PhotoBackupService>();
    final queue = backup.queue.value;
    final items = queue?.items.value ?? const <UploadItem>[];
    final summary = UploadSummary.of(items);
    final halted = queue?.halted.value;
    final waiting = backup.waitingFor.value;
    final left = backup.pending.value;
    final failed = [
      for (final item in items)
        if (item.status == UploadStatus.failed) item,
    ];
    final (icon, title, color) = halted != null
        ? (
            PhosphorIconsRegular.warningCircle,
            'Your Photos storage is full',
            NfColors.warning,
          )
        : backup.scanning.value && left == 0
        ? (
            PhosphorIconsRegular.magnifyingGlass,
            'Looking for new photos',
            NfColors.text2,
          )
        : waiting != null && left > 0
        ? (PhosphorIconsRegular.pause, waiting, NfColors.text2)
        : left > 0
        ? (
            PhosphorIconsRegular.cloudArrowUp,
            'Backing up: $left left',
            NfColors.accent,
          )
        : (
            PhosphorIconsRegular.checkCircle,
            'Everything is backed up',
            NfColors.success,
          );
    return NfPanel(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(icon, color: color),
              const SizedBox(width: 12),
              Expanded(child: Text(title, style: NfType.label)),
            ],
          ),
          if (halted != null) ...[
            const SizedBox(height: 8),
            Text(
              '$halted Backup carries on once there’s room: ask your '
              'administrator for more, or free some up.',
              style: NfType.small,
            ),
            const SizedBox(height: 10),
            Align(
              alignment: Alignment.centerLeft,
              child: NfButton(
                label: 'Try again',
                size: NfButtonSize.small,
                onPressed: queue?.retry,
              ),
            ),
          ] else if (summary.bytes > 0 && (queue?.busy.value ?? false)) ...[
            const SizedBox(height: 10),
            NfProgressBar(value: summary.sentBytes / summary.bytes),
            const SizedBox(height: 6),
            Text(
              '${summary.sentBytes > 0 ? bytes(summary.sentBytes) : '0 B'} of ${bytes(summary.bytes)} sent'
              '${summary.skipped > 0 ? ' · ${summary.skipped} already there' : ''}'
              '${summary.restored > 0 ? ' · ${summary.restored} ${summary.restored == 1 ? 'original' : 'originals'} restored' : ''}',
              style: NfType.caption,
            ),
          ],
          if (failed.isNotEmpty) ...[
            const SizedBox(height: 10),
            Text(
              '${failed.length} couldn’t be backed up: '
              '${failed.first.error ?? 'unknown error'}',
              style: nfText(13, color: NfColors.danger),
            ),
            const SizedBox(height: 8),
            Align(
              alignment: Alignment.centerLeft,
              child: NfButton(
                label: 'Retry',
                size: NfButtonSize.small,
                onPressed: queue?.retry,
              ),
            ),
          ],
        ],
      ),
    );
  }
}

class _Albums extends SignalWidget {
  const _Albums();

  @override
  Widget build(BuildContext context) {
    final backup = getIt<PhotoBackupService>();
    final albums = backup.albums.value;
    final settings = backup.settings.value;
    if (albums.isEmpty) return const NfSkeletonRows(count: 3, height: 44);
    final everything = settings.albumIds.isEmpty;
    return Column(
      children: [
        for (final album in albums)
          CheckboxListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(album.name, style: NfType.body),
            subtitle: Text(
              '${album.count} ${album.count == 1 ? 'item' : 'items'}',
              style: NfType.caption,
            ),
            value: album.isAll
                ? everything
                : settings.albumIds.contains(album.id),
            onChanged: (on) {
              final Set<String> next;
              if (album.isAll) {
                next = const {};
              } else if (on ?? false) {
                next = {...settings.albumIds, album.id};
              } else {
                next = {...settings.albumIds}..remove(album.id);
              }
              unawaited(backup.update(settings.copyWith(albumIds: next)));
            },
          ),
      ],
    );
  }
}

class _FreeUpSpace extends SignalWidget {
  const _FreeUpSpace();

  @override
  Widget build(BuildContext context) {
    final backup = getIt<PhotoBackupService>();
    final (:ids, bytes: size) = backup.backedUp.value;
    return NfPanel(
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('Free up space', style: NfType.label),
                const SizedBox(height: 2),
                Text(
                  ids.isEmpty
                      ? 'Nothing on this phone is in your library yet.'
                      : 'Remove the ${ids.length} '
                            '${ids.length == 1 ? 'photo or video' : 'photos and videos'} '
                            'already in your library from this phone'
                            '${size > 0 ? ', freeing ${bytes(size)}' : ''}.',
                  style: NfType.small,
                ),
              ],
            ),
          ),
          const SizedBox(width: 12),
          NfButton(
            label: 'Free up',
            size: NfButtonSize.small,
            onPressed: ids.isEmpty
                ? null
                : () async {
                    final gone = await deleteDeviceCopies(ids);
                    if (gone != null && gone > 0) {
                      getIt<ToastService>().show(
                        'Removed $gone from this phone',
                        kind: ToastKind.success,
                      );
                    }
                  },
          ),
        ],
      ),
    );
  }
}

/// Delete the device's copies of [deviceIds] that the library keeps exactly
/// as they are here, once it has said so just now and the viewer agrees.
/// Returns how many went; null when nothing did.
Future<int?> deleteDeviceCopies(List<String> deviceIds) async {
  final backup = getIt<PhotoBackupService>();
  final toasts = getIt<ToastService>();
  final checked = await toasts.attempt(() => backup.checkDeletion(deviceIds));
  if (checked == null) return null;
  if (checked.ids.isEmpty) {
    toasts.show(
      'Nothing was removed: your library doesn’t have '
      '${deviceIds.length == 1 ? 'it' : 'these'} as '
      '${deviceIds.length == 1 ? 'it is' : 'they are'} on this phone.',
      kind: ToastKind.error,
    );
    return null;
  }
  final (:title, :message) = deviceDeletionPrompt(checked);
  final sure = await confirmAction(
    title: title,
    message: message,
    confirmLabel: 'Remove from phone',
    danger: true,
  );
  if (!sure) return null;
  return toasts.attempt(() => backup.delete(checked));
}
