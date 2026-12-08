// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos, as the web's admin `PhotosTab.svelte`: what each user's library
// takes up against their quota, and the policy behind it (bytes only: what's
// in a library is its owner's), then the key files encrypted libraries and
// Locked Folders are sealed under, and saving a copy of them.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:ferry/ferry.dart';
import 'package:file_picker/file_picker.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/admin_photo_usage.data.gql.dart';
import '../../graphql/queries/__generated__/admin_photo_usage.req.gql.dart';
import '../../graphql/queries/__generated__/export_server_keys.req.gql.dart';
import '../../graphql/queries/__generated__/server_key_files.data.gql.dart';
import '../../graphql/queries/__generated__/server_key_files.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/user_avatar.dart';
import '../photos/photo_saving.dart';
import 'admin_controller.dart';
import 'admin_format.dart';
import 'admin_users.dart';
import 'admin_widgets.dart';

typedef _Row = GAdminPhotoUsageData_photoUsageByUser;
typedef _KeyFile = GServerKeyFilesData_serverKeyFiles;

class PhotosSection extends StatefulWidget {
  const PhotosSection({super.key, required this.controller});
  final AdminController controller;

  @override
  State<PhotosSection> createState() => _PhotosSectionState();
}

class _PhotosSectionState extends State<PhotosSection> {
  final _rows = signal<List<_Row>?>(null);
  final _error = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GAdminPhotoUsageReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      _rows.value = data.photoUsageByUser.toList();
      _error.value = null;
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  Future<void> _policy(_Row row) async {
    final users = widget.controller.admin.data.value?.users;
    final user = users?.where((user) => user.id == row.user.id).firstOrNull;
    if (user == null) return;
    await openRestrictions(user);
    // Policy edits change the quota column.
    unawaited(_load());
  }

  static int _used(_Row row) => row.usage.storedBytes + row.usage.reservedBytes;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final rows = _rows.value;
      final error = _error.value;
      final Widget usage;
      if (rows == null) {
        usage = error != null
            ? NfState.error(
                title: 'Couldn’t read Photos usage',
                message: error,
                retry: () => unawaited(_load()),
              )
            : const NfSkeleton(height: 200);
      } else {
        final allowed = rows.where((row) => row.canCreateLibrary).length;
        final libraries = rows.where((row) => row.hasLibrary).length;
        final total = rows.fold<int>(0, (sum, row) => sum + _used(row));
        usage = AdminStack(
          children: [
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                NfChip('${size(total)} stored'),
                NfChip(
                  '$libraries ${libraries == 1 ? 'library' : 'libraries'}',
                  tone: ChipTone.success,
                ),
                NfChip('$allowed may keep photos', tone: ChipTone.neutral),
              ],
            ),
            if (allowed == 0)
              const NfState(
                icon: PhosphorIconsRegular.images,
                title: 'Nobody keeps photos here yet',
                message:
                    'Let someone create their own Photos library from Users → '
                    'Restrictions. Their photos stay private to them, '
                    'administrators included.',
              )
            else
              NfPanel(
                child: AdminStack(
                  children: [
                    Text('Usage by user', style: NfType.label),
                    Text(
                      'Bytes each library takes up, uploads in flight '
                      'included. What’s in a library is private to its owner.',
                      style: NfType.small,
                    ),
                    AdminTable(
                      columns: const [
                        AdminCol('User', flex: true),
                        AdminCol('Used', numeric: true),
                        AdminCol('Quota', wide: true),
                        AdminCol('Originals'),
                        AdminCol('On disk'),
                        AdminCol(''),
                      ],
                      rows: [for (final row in rows) _row(row)],
                    ),
                  ],
                ),
              ),
          ],
        );
      }
      // The section pane scrolls already.
      return AdminStack(gap: 24, children: [usage, const _KeyBackup()]);
    },
  );

  List<Widget> _row(_Row row) {
    final used = _used(row);
    final quota = row.quotaBytes;
    return [
      Row(
        children: [
          UserAvatar(
            name: row.user.name,
            avatarUrl: row.user.avatarUrl,
            size: 28,
          ),
          const SizedBox(width: 10),
          Flexible(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                cellText(row.user.name, strong: true),
                Text('@${row.user.username}', style: NfType.caption),
              ],
            ),
          ),
        ],
      ),
      row.hasLibrary
          ? cellText(size(used))
          : cellText(
              row.canCreateLibrary ? 'No library yet' : 'Not allowed',
              color: NfColors.text3,
            ),
      quota == null
          ? cellText('No limit', color: NfColors.text3)
          : Row(
              children: [
                SizedBox(
                  width: 120,
                  child: Meter(
                    pct: ratio(used, quota),
                    thin: true,
                    label: 'Share of quota used',
                  ),
                ),
                const SizedBox(width: 10),
                cellText(size(quota), color: NfColors.text3),
              ],
            ),
      cellText(row.allowOriginal ? 'Allowed' : 'Storage saver only'),
      switch (row.encrypted) {
        null => cellText(
          row.requireEncryption ? 'Must encrypt' : '—',
          color: NfColors.text3,
        ),
        true => cellText('Encrypted'),
        false => cellText('Unencrypted', color: NfColors.text3),
      },
      NfButton(
        label: 'Policy…',
        size: NfButtonSize.small,
        style: NfButtonStyle.ghost,
        onPressed: () => unawaited(_policy(row)),
      ),
    ];
  }
}

/// The server's key files, and saving a copy of each: without them its
/// encrypted libraries and Locked Folders can't be read, and with them and
/// its disks anyone can. An unencrypted library's files need neither.
class _KeyBackup extends StatefulWidget {
  const _KeyBackup();

  @override
  State<_KeyBackup> createState() => _KeyBackupState();
}

class _KeyBackupState extends State<_KeyBackup> {
  final _files = signal<List<_KeyFile>?>(null);
  final _error = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GServerKeyFilesReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      _files.value = data.serverKeyFiles.toList();
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  // Neither key is made until something needs it.
  static String _missing(_KeyFile file) => file.name == 'database.key'
      ? 'None: this database was made before NoFlex encrypted its database, '
            'so it isn’t encrypted.'
      : 'Not made yet: it’s made when an encrypted library stores its first '
            'photo or a Locked Folder is set up.';

  @override
  Widget build(BuildContext context) => NfPanel(
    child: SignalBuilder(
      builder: (context) {
        final files = _files.value;
        return AdminStack(
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Icon(PhosphorIconsRegular.key, color: NfColors.text2),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text('Encryption keys', style: NfType.label),
                      const SizedBox(height: 4),
                      Text(
                        'The database, every encrypted Photos library and '
                        'every Locked Folder are encrypted on disk under '
                        'these files. Lose them and those are gone for good, '
                        'backups of the disks included; unencrypted '
                        'libraries are ordinary files that need no key. Keep '
                        'a copy somewhere apart from the server.',
                        style: NfType.small,
                      ),
                    ],
                  ),
                ),
              ],
            ),
            if (_error.value case final error?)
              Notice(error)
            else if (files == null)
              const NfSkeletonRows(count: 2, height: 52)
            else ...[
              for (final file in files)
                Container(
                  padding: const EdgeInsets.all(12),
                  decoration: BoxDecoration(
                    color: NfColors.surface,
                    borderRadius: BorderRadius.circular(NfRadii.m),
                    border: Border.all(color: NfColors.line),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(file.name, style: NfType.mono),
                      Text(
                        file.path,
                        style: NfType.caption,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      const SizedBox(height: 4),
                      Text(
                        file.exists ? file.protects : _missing(file),
                        style: NfType.caption,
                      ),
                    ],
                  ),
                ),
              Align(
                alignment: Alignment.centerLeft,
                child: NfButton(
                  label: 'Back up keys…',
                  icon: const Icon(PhosphorIconsRegular.downloadSimple),
                  onPressed: files.any((file) => file.exists)
                      ? () => unawaited(
                          getIt<NavService>().openSheet<void>(
                            (context) => const _ExportKeys(),
                          ),
                        )
                      : null,
                ),
              ),
            ],
          ],
        );
      },
    ),
  );
}

class _ExportKeys extends StatefulWidget {
  const _ExportKeys();

  @override
  State<_ExportKeys> createState() => _ExportKeysState();
}

class _ExportKeysState extends State<_ExportKeys> {
  final _password = TextEditingController();
  final _busy = signal(false);
  final _error = signal<String?>(null);

  @override
  void dispose() {
    _password.dispose();
    super.dispose();
  }

  /// Save one key file: into Downloads on a computer, wherever the viewer
  /// chooses on a phone. Returns where it went, or null if they didn't.
  static Future<String?> _save(String name, Uint8List bytes) async {
    if (Platform.isAndroid || Platform.isIOS) {
      final uri = await FilePicker.saveFile(fileName: name, bytes: bytes);
      return uri?.toString();
    }
    final folder = await downloadsFolder();
    var path = p.join(folder.path, name);
    for (var n = 2; File(path).existsSync(); n++) {
      path = p.join(folder.path, '$name ($n)');
    }
    await File(path).writeAsBytes(bytes, flush: true);
    return path;
  }

  Future<void> _export() async {
    _busy.value = true;
    _error.value = null;
    try {
      final data = await getIt<GraphqlService>().run(
        GExportServerKeysReq((b) => b.vars.password = _password.text),
      );
      final keys = data.exportServerKeys;
      if (keys.isEmpty) {
        _error.value = 'There’s nothing to back up yet: no key has been made.';
        return;
      }
      final saved = <String>[];
      for (final key in keys) {
        final where = await _save(key.name, base64Decode(key.base64));
        if (where != null) saved.add(where);
      }
      if (saved.isEmpty) return;
      getIt<ToastService>().show(
        Platform.isAndroid || Platform.isIOS
            ? 'Saved ${saved.length} key ${saved.length == 1 ? 'file' : 'files'}'
            : 'Saved to Downloads: ${saved.map(p.basename).join(', ')}',
        kind: ToastKind.success,
      );
      if (mounted) Navigator.of(context).pop();
    } on Exception catch (cause) {
      _error.value = cause.toString();
    } finally {
      _password.clear();
      if (mounted) _busy.value = false;
    }
  }

  @override
  Widget build(BuildContext context) => AdminSheet(
    title: 'Back up encryption keys',
    footer: [
      NfButton(
        label: 'Cancel',
        style: NfButtonStyle.ghost,
        onPressed: () => Navigator.of(context).pop(),
      ),
      SignalBuilder(
        builder: (context) => NfButton(
          label: 'Download',
          style: NfButtonStyle.primary,
          busy: _busy.value,
          onPressed: () => unawaited(_export()),
        ),
      ),
    ],
    child: SignalBuilder(
      builder: (context) => Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Container(
            padding: const EdgeInsets.all(14),
            decoration: BoxDecoration(
              color: NfColors.dangerSoft,
              borderRadius: BorderRadius.circular(NfRadii.m),
            ),
            child: Text(
              'Anyone with these files and a copy of the server’s disks can '
              'read the database and every encrypted library’s photos, Locked '
              'Folders aside. Store them like '
              'a password: offline, or in a password manager, never beside '
              'the server’s own backups.',
              style: nfText(14, height: 1.45),
            ),
          ),
          const SizedBox(height: 14),
          NfField(
            controller: _password,
            label: 'Your password',
            obscure: true,
            autofillHints: const [AutofillHints.password],
            onSubmitted: (_) => unawaited(_export()),
          ),
          const SizedBox(height: 8),
          Text(
            'To put one back, copy it into the server’s data folder under the '
            'same name, readable only by the server.',
            style: NfType.caption,
          ),
          if (_error.value case final error?) ...[
            const SizedBox(height: 10),
            Notice(error),
          ],
        ],
      ),
    ),
  );
}
