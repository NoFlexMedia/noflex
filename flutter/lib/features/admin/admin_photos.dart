// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos, as the web's admin `PhotosTab.svelte`: what each user's library
// takes up against their quota, and the policy behind it (bytes only: what's
// in a library is its owner's), what everyone's video copies may be made
// with, then the key files encrypted libraries and Locked Folders are sealed
// under, and saving a copy of them.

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
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/export_server_keys.req.gql.dart';
import '../../graphql/queries/__generated__/photo_video_settings.data.gql.dart';
import '../../graphql/queries/__generated__/photo_video_settings.req.gql.dart';
import '../../graphql/queries/__generated__/server_key_files.data.gql.dart';
import '../../graphql/queries/__generated__/server_key_files.req.gql.dart';
import '../../graphql/queries/__generated__/set_photo_video_policy.req.gql.dart';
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
import '../photos/video_encoding.dart';
import 'admin_controller.dart';
import 'admin_format.dart';
import 'admin_users.dart';
import 'admin_widgets.dart';
import 'photo_models.dart';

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
      return AdminStack(
        gap: 24,
        children: [
          usage,
          const PhotoVideoPolicy(),
          const PhotoModels(),
          const PhotoKeyBackup(),
        ],
      );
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

typedef _VideoSettings = GPhotoVideoSettingsData_photoVideoSettings;

/// What every library may make its video copies with, as the web's
/// `PhotoVideoPolicy.svelte`: which encodings people may pick, which this
/// server's hardware runs, and the most effort on the processor.
class PhotoVideoPolicy extends StatefulWidget {
  const PhotoVideoPolicy({super.key, this.framed = true});

  /// Off inside something framed already.
  final bool framed;

  @override
  State<PhotoVideoPolicy> createState() => _PhotoVideoPolicyState();
}

class _PhotoVideoPolicyState extends State<PhotoVideoPolicy> {
  final _current = signal<_VideoSettings?>(null);
  final _allowed = signal<Set<GPhotoVideoEncoding>>({});
  final _maxEffort = signal(GPhotoVideoEffort.BALANCED);
  final _error = signal<String?>(null);
  final _saving = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoVideoSettingsReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      _reset(data.photoVideoSettings);
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  void _reset(_VideoSettings settings) => batch(() {
    _current.value = settings;
    _allowed.value = {
      for (final row in settings.encodings)
        if (row.allowed) row.encoding,
    };
    _maxEffort.value = settings.maxEffort;
  });

  Future<void> _save() async {
    _saving.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetPhotoVideoPolicyReq(
          (b) => b.vars
            ..allowed.replace(_allowed.value)
            ..maxEffort = _maxEffort.value,
        ),
      ),
      success: 'Video settings saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (data != null) {
      final saved = data.setPhotoVideoPolicy;
      _reset(
        _VideoSettings(
          (b) => b
            ..encodings.replace(
              saved.encodings.map(
                (row) => GPhotoVideoSettingsData_photoVideoSettings_encodings(
                  (r) => r
                    ..encoding = row.encoding
                    ..allowed = row.allowed
                    ..available = row.available
                    ..hardware = row.hardware,
                ),
              ),
            )
            ..maxEffort = saved.maxEffort
            ..recommended = saved.recommended,
        ),
      );
    }
  }

  static String _unavailable(GPhotoVideoEncoding encoding) =>
      switch (encoding) {
        GPhotoVideoEncoding.AV1_HARDWARE =>
          'This server’s graphics hardware can’t encode AV1, or none was '
              'found.',
        GPhotoVideoEncoding.H264_HARDWARE =>
          'No graphics hardware here encodes H.264 for Photos.',
        _ => 'This server’s ffmpeg doesn’t have this encoder.',
      };

  static String _effortNote(GPhotoVideoEffort effort) => switch (effort) {
    GPhotoVideoEffort.THOROUGH =>
      'People may choose the slowest, smallest copies: on a small server one '
          'long 4K video can keep the processor busy for hours.',
    GPhotoVideoEffort.QUICK =>
      'Copies made on the processor take the least time, at a little more '
          'space.',
    _ => 'People may choose Quick or Balanced; Balanced is the default.',
  };

  @override
  Widget build(BuildContext context) => _Frame(
    framed: widget.framed,
    child: SignalBuilder(
      builder: (context) {
        final current = _current.value;
        final allowed = _allowed.value;
        final recommended =
            current?.encodings
                .where((row) => allowed.contains(row.encoding) && row.available)
                .firstOrNull
                ?.encoding ??
            GPhotoVideoEncoding.ORIGINAL;
        final changed =
            current != null &&
            (_maxEffort.value != current.maxEffort ||
                current.encodings.any(
                  (row) => row.allowed != allowed.contains(row.encoding),
                ));
        return AdminStack(
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Icon(
                  PhosphorIconsRegular.filmStrip,
                  color: NfColors.text2,
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text('Videos', style: NfType.label),
                      const SizedBox(height: 4),
                      Text(
                        'How the storage saver may re-encode people’s videos. '
                        'Graphics hardware is quick and spares the processor; '
                        'the processor makes smaller copies, slowly. People '
                        'pick from what you allow in You → Photos.',
                        style: NfType.small,
                      ),
                    ],
                  ),
                ),
              ],
            ),
            if (_error.value case final error?)
              Notice(error)
            else if (current == null)
              const NfSkeletonRows(count: 5, height: 52)
            else ...[
              for (final row in current.encodings)
                Opacity(
                  opacity: row.available ? 1 : 0.6,
                  child: _EncodingToggle(
                    title: encodingInfo(row.encoding).title,
                    isDefault: row.encoding == recommended,
                    detail: row.available
                        ? encodingInfo(row.encoding).hint(row.hardware)
                        : _unavailable(row.encoding),
                    value: allowed.contains(row.encoding),
                    onChanged: (on) => _allowed.value = on
                        ? {...allowed, row.encoding}
                        : ({...allowed}..remove(row.encoding)),
                  ),
                ),
              if (allowed.isEmpty)
                const Notice(
                  'Allow at least one, even if only keeping originals.',
                ),
              Text('Most effort on the processor', style: NfType.label),
              Wrap(
                spacing: 6,
                children: [
                  for (final (effort, label) in videoEfforts)
                    NfChip(
                      label,
                      selected: _maxEffort.value == effort,
                      onTap: () => _maxEffort.value = effort,
                      size: NfChipSize.regular,
                    ),
                ],
              ),
              Text(_effortNote(_maxEffort.value), style: NfType.caption),
              Text(
                'People who haven’t chosen get the first allowed one this '
                'server runs'
                '${recommended == GPhotoVideoEncoding.ORIGINAL ? ': here that’s keeping originals.' : '.'}'
                ' A choice you stop allowing falls back to it. Copies already '
                'made stay.',
                style: NfType.caption,
              ),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  if (changed)
                    NfButton(
                      label: 'Undo',
                      size: NfButtonSize.small,
                      style: NfButtonStyle.ghost,
                      onPressed: () => _reset(current),
                    ),
                  const SizedBox(width: 8),
                  NfButton(
                    label: 'Save',
                    size: NfButtonSize.small,
                    style: NfButtonStyle.primary,
                    busy: _saving.value,
                    onPressed: changed && allowed.isNotEmpty
                        ? () => unawaited(_save())
                        : null,
                  ),
                ],
              ),
            ],
          ],
        );
      },
    ),
  );
}

/// One encoding an administrator allows or doesn't, flagged when it's what
/// people who haven't chosen get.
class _EncodingToggle extends StatelessWidget {
  const _EncodingToggle({
    required this.title,
    required this.isDefault,
    required this.detail,
    required this.value,
    required this.onChanged,
  });

  final String title;
  final bool isDefault;
  final String detail;
  final bool value;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) => Row(
    children: [
      Expanded(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Flexible(child: Text(title, style: nfText(14.5, weight: 550))),
                if (isDefault) ...[
                  const SizedBox(width: 8),
                  const NfChip('Default', tone: ChipTone.success),
                ],
              ],
            ),
            const SizedBox(height: 2),
            Text(detail, style: NfType.caption),
          ],
        ),
      ),
      const SizedBox(width: 12),
      Switch(value: value, onChanged: onChanged),
    ],
  );
}

/// The server's key files, and saving a copy of each: without them its
/// encrypted libraries and Locked Folders can't be read, and with them and
/// its disks anyone can. An unencrypted library's files need neither.
class PhotoKeyBackup extends StatefulWidget {
  const PhotoKeyBackup({super.key});

  @override
  State<PhotoKeyBackup> createState() => _PhotoKeyBackupState();
}

class _PhotoKeyBackupState extends State<PhotoKeyBackup> {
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
      ? 'None: the database isn’t encrypted.'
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

/// A panel, or just its content where it sits in a frame already.
class _Frame extends StatelessWidget {
  const _Frame({required this.framed, required this.child});
  final bool framed;
  final Widget child;

  @override
  Widget build(BuildContext context) => framed ? NfPanel(child: child) : child;
}
