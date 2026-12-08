// SPDX-License-Identifier: AGPL-3.0-only
//
// Where the server keeps its data, cache and transcodes, changed from here
// when its config file is the server's to write. A location set in the
// environment or a read-only system config (NixOS) says where to change it
// instead. Changes apply at the next start, which `restartServer` brings now.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/restart_server.req.gql.dart';
import '../../graphql/queries/__generated__/server_info.req.gql.dart';
import '../../graphql/queries/__generated__/set_storage_folder.req.gql.dart';
import '../../graphql/queries/__generated__/storage_settings.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/storage_settings_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';
import 'admin_widgets.dart';
import 'folder_picker.dart';

typedef StorageLocation = GStorageSettingsFields_locations;

const _about = {
  'DATA': (
    title: 'Data',
    detail: 'The database, sign-in keys, recordings and optimized copies. Moves with everything in it.',
    icon: PhosphorIconsRegular.database,
  ),
  'CACHE': (
    title: 'Cache',
    detail: 'Artwork, search and subtitles. Nothing moves: it fills again as needed.',
    icon: PhosphorIconsRegular.archive,
  ),
  'TRANSCODE': (
    title: 'Transcodes',
    detail: 'Video being converted for playback. A fast disk with room helps.',
    icon: PhosphorIconsRegular.filmStrip,
  ),
};

String _sourceLabel(GConfigSource source) => switch (source) {
  GConfigSource.ENVIRONMENT => 'Environment',
  GConfigSource.CONFIG_FILE => 'Config file',
  GConfigSource.SYSTEM_FILE => 'System config',
  _ => 'Default',
};

/// The parent of a server path, for the picker to open beside it.
String? _parentOf(String path) {
  final trimmed = path.replaceAll(RegExp(r'[/\\]+$'), '');
  final cut = trimmed.lastIndexOf(RegExp(r'[/\\]'));
  if (cut < 0) return null;
  return cut == 0 ? trimmed.substring(0, 1) : trimmed.substring(0, cut + 1);
}

/// One card per storage location, with what changing it means, and a restart
/// to apply what's changed.
class StorageFolders extends StatefulWidget {
  const StorageFolders({super.key});

  @override
  State<StorageFolders> createState() => _StorageFoldersState();
}

class _StorageFoldersState extends State<StorageFolders> {
  final _settings = signal<GStorageSettingsFields?>(null);
  final _failure = signal<String?>(null);
  final _busy = signal<GStorageFolderKey?>(null);
  final _restarting = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GStorageSettingsReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      if (!mounted) return;
      batch(() {
        _settings.value = data.storageSettings;
        _failure.value = null;
      });
    } on Exception catch (cause) {
      if (mounted) _failure.value = _message(cause);
    }
  }

  static String _message(Exception cause) => switch (cause) {
    ApiError(:final message) => message,
    ServerUnreachable(:final message) => message,
    _ => cause.toString(),
  };

  Future<void> _set(StorageLocation location, String? path) async {
    _busy.value = location.key;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetStorageFolderReq(
          (b) => b.vars
            ..key = location.key
            ..path = path,
        ),
      ),
    );
    if (!mounted) return;
    batch(() {
      _busy.value = null;
      if (data != null) _settings.value = data.setStorageFolder;
    });
  }

  Future<void> _change(StorageLocation location) async {
    final chosen = await pickServerFolder(
      from: _parentOf(location.pending),
      allowNew: true,
    );
    if (chosen == null || chosen == location.pending || !mounted) return;
    await _set(location, chosen);
  }

  Future<void> _restart() async {
    final graphql = getIt<GraphqlService>();
    _restarting.value = true;
    try {
      await graphql.run(GRestartServerReq());
    } on ApiError catch (cause) {
      if (!mounted) return;
      _restarting.value = false;
      getIt<ToastService>().show(cause.message, kind: ToastKind.error);
      return;
    } on Exception {
      // The server may stop before its answer arrives; waiting tells.
    }
    // Give it a moment to stop, or the old process answers the first ask.
    await Future<void>.delayed(const Duration(seconds: 1));
    while (mounted) {
      try {
        await graphql.run(
          GServerInfoReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
          timeout: const Duration(seconds: 3),
        );
        break;
      } on Exception {
        await Future<void>.delayed(const Duration(seconds: 1));
      }
    }
    if (!mounted) return;
    await _load();
    if (!mounted) return;
    _restarting.value = false;
    final error = _settings.value?.lastError;
    if (error == null) {
      getIt<ToastService>().show('Server restarted', kind: ToastKind.success);
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final settings = _settings.value;
      if (_restarting.value) {
        return Padding(
          padding: const EdgeInsets.symmetric(vertical: 24),
          child: Column(
            children: [
              const SizedBox.square(
                dimension: 26,
                child: CircularProgressIndicator(strokeWidth: 2.2),
              ),
              const SizedBox(height: 14),
              Text(
                'Restarting… (moving the data folder can take a while)',
                textAlign: TextAlign.center,
                style: NfType.bodyMuted,
              ),
            ],
          ),
        );
      }
      if (settings == null) {
        final failure = _failure.value;
        return failure == null
            ? const NfSkeletonRows(count: 3, height: 96)
            : NfState.error(
                title: 'Couldn’t read the storage settings',
                message: failure,
                retry: () => unawaited(_load()),
              );
      }
      return AdminStack(
        gap: 10,
        children: [
          if (settings.lastError != null)
            _Banner(
              tone: NfColors.danger,
              background: NfColors.dangerSoft,
              icon: PhosphorIconsRegular.warningCircle,
              text: settings.lastError!,
            ),
          if (settings.restartRequired)
            _Banner(
              tone: NfColors.accent,
              background: NfColors.accentSoft,
              icon: PhosphorIconsRegular.arrowsClockwise,
              text: 'Restart to apply',
              action: NfButton(
                label: 'Restart now',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                onPressed: () => unawaited(_restart()),
              ),
            ),
          for (final location in settings.locations)
            _LocationCard(
              location: location,
              busy: _busy.value == location.key,
              onChange: () => unawaited(_change(location)),
              onDefault: () => unawaited(_set(location, null)),
            ),
        ],
      );
    },
  );
}

class _Banner extends StatelessWidget {
  const _Banner({
    required this.tone,
    required this.background,
    required this.icon,
    required this.text,
    this.action,
  });

  final Color tone;
  final Color background;
  final IconData icon;
  final String text;
  final Widget? action;

  @override
  Widget build(BuildContext context) => DecoratedBox(
    decoration: BoxDecoration(
      color: background,
      borderRadius: BorderRadius.circular(NfRadii.m),
    ),
    child: Padding(
      padding: EdgeInsets.fromLTRB(14, 10, action == null ? 14 : 8, 10),
      child: Row(
        children: [
          Icon(icon, size: 17, color: tone),
          const SizedBox(width: 10),
          Expanded(
            child: Text(text, style: nfText(13.5, weight: 550, color: tone)),
          ),
          ?action,
        ],
      ),
    ),
  );
}

class _LocationCard extends StatelessWidget {
  const _LocationCard({
    required this.location,
    required this.busy,
    required this.onChange,
    required this.onDefault,
  });

  final StorageLocation location;
  final bool busy;
  final VoidCallback onChange;
  final VoidCallback onDefault;

  @override
  Widget build(BuildContext context) {
    final about = _about[location.key.name]!;
    final moving = location.pending != location.path;
    final locked = !location.editable;
    final source = NfChip(
      _sourceLabel(location.source),
      tone: location.source == GConfigSource.DEFAULT
          ? ChipTone.neutral
          : ChipTone.progress,
    );
    return NfPanel(
      padding: const EdgeInsets.all(16),
      child: LayoutBuilder(
        builder: (context, constraints) {
          // Beside the explainer, the chip squeezes it to a sliver on a phone.
          final narrow = constraints.maxWidth <= 480;
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Container(
                    width: 36,
                    height: 36,
                    decoration: BoxDecoration(
                      color: NfColors.surface2,
                      borderRadius: BorderRadius.circular(NfRadii.s),
                    ),
                    child: Icon(about.icon, size: 18, color: NfColors.text2),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(about.title, style: NfType.label),
                        const SizedBox(height: 2),
                        Text(about.detail, style: NfType.small),
                        if (narrow) ...[const SizedBox(height: 8), source],
                      ],
                    ),
                  ),
                  if (!narrow) ...[const SizedBox(width: 8), source],
                ],
              ),
              const SizedBox(height: 12),
              DecoratedBox(
                decoration: BoxDecoration(
                  color: const Color(0x40000000),
                  borderRadius: BorderRadius.circular(NfRadii.s),
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 8,
                  ),
                  child: Text(location.path, style: NfType.mono),
                ),
              ),
              if (moving) ...[
                const SizedBox(height: 8),
                Row(
                  children: [
                    const Icon(
                      PhosphorIconsRegular.arrowRight,
                      size: 14,
                      color: NfColors.accent,
                    ),
                    const SizedBox(width: 6),
                    Expanded(
                      child: Text.rich(
                        TextSpan(
                          children: [
                            const TextSpan(text: 'Moves to '),
                            TextSpan(
                              text: location.pending,
                              style: NfType.mono,
                            ),
                            const TextSpan(text: ' after a restart'),
                          ],
                        ),
                        style: nfText(13, color: NfColors.accent),
                      ),
                    ),
                  ],
                ),
              ],
              const SizedBox(height: 12),
              if (locked)
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Padding(
                      padding: EdgeInsets.only(top: 1),
                      child: Icon(
                        PhosphorIconsRegular.lock,
                        size: 15,
                        color: NfColors.text3,
                      ),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        location.lockedReason ?? 'This can’t be changed here.',
                        style: NfType.small,
                      ),
                    ),
                  ],
                )
              else
                Wrap(
                  alignment: WrapAlignment.end,
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    if (location.source == GConfigSource.CONFIG_FILE)
                      NfButton(
                        label: 'Use default',
                        style: NfButtonStyle.ghost,
                        size: NfButtonSize.small,
                        onPressed: busy ? null : onDefault,
                      ),
                    NfButton(
                      label: 'Change…',
                      size: NfButtonSize.small,
                      icon: const Icon(PhosphorIconsRegular.folderOpen),
                      busy: busy,
                      onPressed: busy ? null : onChange,
                    ),
                  ],
                ),
            ],
          );
        },
      ),
    );
  }
}
