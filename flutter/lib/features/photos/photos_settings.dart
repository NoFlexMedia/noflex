// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos settings, in one place: You → Photos, and over any Photos page from
// its gear. The web's `/account?tab=photos`, plus this phone's backup, which
// only this device knows about.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/enums.dart';
import '../../graphql/queries/__generated__/photo_conversion_live.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/photo_library_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../layout/window.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_state.dart';
import '../account/account_widgets.dart';
import '../browse/work_browser.dart';
import 'backup/backup_screen.dart';
import 'backup/device_library.dart';
import 'download_privacy.dart';
import 'encryption_choice.dart';
import 'locked/locked_folder.dart';
import 'locked/locked_page.dart';
import 'photo_saving.dart';
import 'photos_service.dart';
import 'takeout.dart';
import 'video_encoding.dart';

/// Photos settings as a page of its own, over whichever Photos page the
/// gear was on.
class PhotosSettingsPage extends StatelessWidget {
  const PhotosSettingsPage({super.key});

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: const NfPageBar(title: 'Photos settings'),
    body: ListView(
      padding: EdgeInsets.fromLTRB(context.gutter, 12, context.gutter, 40),
      children: const [PhotosSettingsSection()],
    ),
  );
}

/// Everything that applies across the viewer's Photos.
class PhotosSettingsSection extends StatefulWidget {
  const PhotosSettingsSection({super.key});

  @override
  State<PhotosSettingsSection> createState() => _PhotosSettingsSectionState();
}

class _PhotosSettingsSectionState extends State<PhotosSettingsSection> {
  @override
  void initState() {
    super.initState();
    final photos = getIt<PhotosService>();
    if (!photos.loaded.value) unawaited(photos.load());
    unawaited(getIt<LockedFolderService>().load());
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final photos = getIt<PhotosService>();
      final library = photos.library.value;
      if (!photos.loaded.value) {
        if (photos.error.value case final error?) {
          return NfState.error(
            title: 'Photos settings couldn’t load',
            message: error,
            retry: () => unawaited(photos.load()),
          );
        }
        return const AccountColumn(children: [NfSkeletonRows()]);
      }
      return AccountColumn(
        children: [
          if (library != null)
            _LibraryPanel(library: library)
          else
            const _NoLibrary(),
          const _PrivacyPanel(),
          if (library != null) ...[const _LockedPanel(), const _MovePanel()],
          if (library != null && hasCameraRoll)
            const AccountPanel(
              icon: PhosphorIconsRegular.deviceMobile,
              title: 'Back up this phone',
              detail: 'Kept on this phone: each of your devices has its own.',
              child: BackupSettings(),
            ),
        ],
      );
    },
  );
}

class _NoLibrary extends SignalWidget {
  const _NoLibrary();

  @override
  Widget build(BuildContext context) {
    final canCreate =
        getIt<SessionService>().canCreatePhotos.value ||
        (getIt<PhotosService>().policy.value?.canCreateLibrary ?? false);
    return AccountPanel(
      icon: PhosphorIconsRegular.images,
      title: 'Your library',
      detail: canCreate
          ? 'You haven’t started a Photos library yet.'
          : 'An administrator chooses who can keep a Photos library on this '
                'server. What others share with you is under Sharing.',
      child: canCreate
          ? Align(
              alignment: Alignment.centerLeft,
              child: NfButton(
                label: 'Start my library',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                onPressed: () => getIt<NavService>().selectTab(ShellTab.photos),
              ),
            )
          : const SizedBox.shrink(),
    );
  }
}

/// The library's own settings, saved together.
class _LibraryPanel extends StatefulWidget {
  const _LibraryPanel({required this.library});
  final GPhotoLibraryFields library;

  @override
  State<_LibraryPanel> createState() => _LibraryPanelState();
}

class _LibraryPanelState extends State<_LibraryPanel> {
  final _name = TextEditingController();
  final _grace = TextEditingController();
  final _fidelity = signal(GPhotoFidelity.OPTIMIZED);
  final _format = signal(GPhotoImageFormat.AVIF);
  final _size = signal(GPhotoCopySize.MP_50);
  final _video = signal(GPhotoVideoEncoding.AV1_HARDWARE);
  final _effort = signal(GPhotoVideoEffort.BALANCED);
  final _pregenerate = signal(false);
  final _encrypted = signal(true);
  final _saving = signal(false);
  // While the library's files convert, how far they've got: (done, total).
  final _converting = signal<(int, int)?>(null);
  final _encryptedNow = signal(true);
  void Function()? _stopFollow;

  @override
  void initState() {
    super.initState();
    _fill(widget.library);
  }

  void _fill(GPhotoLibraryFields library) {
    _name.text = library.library?.name ?? 'Photos';
    _grace.text = library.originalGraceDays?.toString() ?? '';
    batch(() {
      _fidelity.value = library.defaultFidelity;
      _format.value = library.saverFormat;
      _size.value = library.saverMaxSize;
      _video.value = library.videoEncoding;
      _effort.value = library.videoEffort;
      _pregenerate.value = library.pregeneratePreviews;
      _encrypted.value = library.encrypted;
      _encryptedNow.value = library.encrypted;
    });
    final conversion = library.conversion;
    if (conversion != null) {
      _converting.value = (
        conversion.total - conversion.remaining,
        conversion.total,
      );
      _follow();
    }
  }

  /// Follow conversion progress over `photoConversion`, polling only when the
  /// WebSocket cannot deliver updates.
  void _follow() {
    if (_stopFollow != null || !getIt.isRegistered<GraphqlService>()) return;

    void apply(bool encrypted, int? total, int? remaining) {
      if (!mounted) return;
      _encryptedNow.value = encrypted;
      _converting.value = total == null || remaining == null
          ? null
          : (total - remaining, total);
      if (total == null || remaining == null) {
        _stopFollow?.call();
        _stopFollow = null;
      }
    }

    _stopFollow = followSubscription(
      getIt<GraphqlService>(),
      GPhotoConversionLiveReq(),
      onData: (data) {
        final next = data.photoConversion;
        apply(
          next.encrypted,
          next.conversion?.total,
          next.conversion?.remaining,
        );
      },
      fallBack: () => unawaited(
        getIt<PhotosService>()
            .conversion()
            .then((now) {
              if (now != null) {
                apply(
                  now.encrypted,
                  now.conversion?.total,
                  now.conversion?.remaining,
                );
              }
            })
            .catchError((Object _) {}),
      ),
      every: const Duration(seconds: 2),
    );
  }

  @override
  void dispose() {
    _stopFollow?.call();
    _stopFollow = null;
    _name.dispose();
    _grace.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    _saving.value = true;
    final name = _name.text.trim();
    final photos = getIt<PhotosService>();
    final converting = _encrypted.value != photos.library.value?.encrypted;
    final before = photos.library.value ?? widget.library;
    final done = await getIt<ToastService>().attempt(
      () => photos.save(
        name: name.isEmpty ? 'Photos' : name,
        fidelity: _fidelity.value,
        graceDays: int.tryParse(_grace.text.trim()),
        pregenerate: _pregenerate.value,
        encrypted:
            _encrypted.value ||
            (photos.policy.value?.requireEncryption ?? false),
        saverFormat: _format.value,
        saverMaxSize: _size.value,
        // Sent only when changed, so a library that never chose keeps
        // following what the server recommends.
        videoEncoding: _video.value != before.videoEncoding
            ? _video.value
            : null,
        videoEffort: _effort.value != before.videoEffort ? _effort.value : null,
      ),
      success: 'Photos settings saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (done == null || !converting) return;
    // Converting starts with the save: show it from the library's answer.
    final library = photos.library.value;
    if (library != null) _fill(library);
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final photos = getIt<PhotosService>();
      final library = photos.library.value ?? widget.library;
      final policy = photos.policy.value;
      final used = library.usage.storedBytes + library.usage.reservedBytes;
      final quota = library.quotaBytes;
      final allowOriginal = policy?.allowOriginal ?? false;
      final allowPregenerated = policy?.allowPregeneratedPreviews ?? false;
      final optimized = _fidelity.value == GPhotoFidelity.OPTIMIZED;
      return AccountPanel(
        icon: PhosphorIconsRegular.images,
        title: 'Your library',
        detail: 'These apply across your whole library.',
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            NfField(controller: _name, label: 'Name'),
            const SizedBox(height: 20),
            Text('STORAGE', style: NfType.eyebrow),
            const SizedBox(height: 10),
            Text(
              '${used > 0 ? bytes(used) : '0 B'}'
              '${quota != null ? ' of ${bytes(quota)} used' : ' used'}',
              style: NfType.small,
            ),
            if (quota != null && quota > 0) ...[
              const SizedBox(height: 8),
              NfProgressBar(value: (used / quota).clamp(0, 1)),
            ],
            const SizedBox(height: 16),
            Text('New photos are kept as', style: NfType.label),
            const SizedBox(height: 8),
            Wrap(
              spacing: 6,
              children: [
                NfChip(
                  'Storage saver',
                  selected: optimized,
                  onTap: () => _fidelity.value = GPhotoFidelity.OPTIMIZED,
                  size: NfChipSize.regular,
                ),
                if (allowOriginal)
                  NfChip(
                    'Original',
                    selected: !optimized,
                    onTap: () => _fidelity.value = GPhotoFidelity.ORIGINAL,
                    size: NfChipSize.regular,
                  ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              '${optimized ? 'As a copy that looks the same, often smaller and shown everywhere; the original goes after the grace period.' : 'Exactly as uploaded, at full size.'}'
              '${allowOriginal ? '' : ' Your administrator keeps originals off.'}',
              style: NfType.caption,
            ),
            if (optimized) ...[
              const SizedBox(height: 14),
              Text('Copies are made as', style: NfType.label),
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                children: [
                  for (final format in GPhotoImageFormat.values.known)
                    NfChip(
                      format.name,
                      selected: _format.value == format,
                      onTap: () => _format.value = format,
                      size: NfChipSize.regular,
                    ),
                ],
              ),
              const SizedBox(height: 6),
              Text(
                _format.value == GPhotoImageFormat.AVIF
                    ? 'Smaller at the same quality, and shown by every current browser and phone.'
                    : 'Opens anywhere, for about a sixth more space.',
                style: NfType.caption,
              ),
              const SizedBox(height: 14),
              Text('Largest copy', style: NfType.label),
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  for (final size in _sizes)
                    NfChip(
                      _sizeLabel(size),
                      selected: _size.value == size,
                      onTap: () => _size.value = size,
                      size: NfChipSize.regular,
                    ),
                ],
              ),
              const SizedBox(height: 6),
              Text(sizeNote(_format.value, _size.value), style: NfType.caption),
              const SizedBox(height: 14),
              Text('Videos are made as', style: NfType.label),
              const SizedBox(height: 8),
              VideoEncodingChoice(
                offered: [
                  for (final option in library.videoChoices.offered)
                    (encoding: option.encoding, hardware: option.hardware),
                ],
                recommended: library.videoChoices.recommended,
                maxEffort: library.videoChoices.maxEffort,
                value: _video.value,
                effort: _effort.value,
                onChanged: (value) => _video.value = value,
                onEffort: (value) => _effort.value = value,
              ),
              const SizedBox(height: 10),
              Text(
                'These apply to copies made from now on; ones already made '
                'stay as they are. RAW files always keep their originals. '
                'HEIC, JPEG XL and TIFF photos are converted so every device '
                'can show them; other photos keep their originals when a copy '
                'would save little.',
                style: NfType.caption,
              ),
              const SizedBox(height: 14),
              NfField(
                controller: _grace,
                label: 'Keep originals for (days)',
                hint: 'Server default',
                keyboardType: TextInputType.number,
                inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              ),
              const SizedBox(height: 4),
              Text(
                'Time to change your mind and keep one at full size.',
                style: NfType.caption,
              ),
            ],
            const SizedBox(height: 12),
            AccountToggle(
              title: 'Make previews ahead of time',
              detail: allowPregenerated
                  ? 'Opening a photo is instant, for a little more disk.'
                  : 'Your administrator has previews made when first opened.',
              value: _pregenerate.value,
              onChanged: allowPregenerated
                  ? (value) => _pregenerate.value = value
                  : null,
            ),
            const SizedBox(height: 20),
            Text('ON THE SERVER’S DISK', style: NfType.eyebrow),
            const SizedBox(height: 10),
            EncryptionChoice(
              value: _encrypted.value,
              required: policy?.requireEncryption ?? false,
              onChanged: (value) => _encrypted.value = value,
            ),
            if (_converting.value case (final done, final total)) ...[
              const SizedBox(height: 12),
              Text(
                '${_encryptedNow.value ? 'Encrypting' : 'Decrypting'} your '
                'photos: $done of $total files',
                style: NfType.small,
              ),
              const SizedBox(height: 8),
              NfProgressBar(value: total == 0 ? 0 : done / total),
              const SizedBox(height: 6),
              Text(
                'Every photo stays viewable meanwhile, and new ones arrive '
                '${_encryptedNow.value ? 'encrypted' : 'unencrypted'}.',
                style: NfType.caption,
              ),
            ] else if (_encrypted.value != library.encrypted) ...[
              const SizedBox(height: 8),
              Text(
                'Saving ${_encrypted.value ? 'encrypts' : 'decrypts'} every '
                'photo already here, in the background.',
                style: NfType.caption,
              ),
            ],
            const SizedBox(height: 18),
            Align(
              alignment: Alignment.centerRight,
              child: NfButton(
                label: 'Save',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                busy: _saving.value,
                onPressed: () => unawaited(_save()),
              ),
            ),
          ],
        ),
      );
    },
  );
}

/// What saving and downloading leave out to begin with, on this device. Each
/// save still asks, starting from these.
class _PrivacyPanel extends StatefulWidget {
  const _PrivacyPanel();

  @override
  State<_PrivacyPanel> createState() => _PrivacyPanelState();
}

class _PrivacyPanelState extends State<_PrivacyPanel> {
  final _download = signal<PhotoStripChoice?>(null);
  final _export = signal<PhotoStripChoice?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_read());
  }

  Future<void> _read() async {
    final download = await rememberedStrip(PhotoSaveKind.download);
    final export = await rememberedStrip(PhotoSaveKind.export);
    if (!mounted) return;
    batch(() {
      _download.value = download;
      _export.value = export;
    });
  }

  void _choose(PhotoSaveKind kind, PhotoStripChoice choice) {
    (kind == PhotoSaveKind.download ? _download : _export).value = choice;
    unawaited(rememberStrip(kind, choice));
  }

  Widget _choices(PhotoSaveKind kind, PhotoStripChoice? current) => Wrap(
    spacing: 6,
    runSpacing: 6,
    children: [
      for (final (choice, label) in const [
        (PhotoStripChoice.none, 'Keep everything'),
        (PhotoStripChoice.location, 'Remove location'),
        (PhotoStripChoice.all, 'Remove all details'),
      ])
        NfChip(
          label,
          selected: current == choice,
          onTap: () => _choose(kind, choice),
          size: NfChipSize.regular,
        ),
    ],
  );

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) => AccountPanel(
      icon: PhosphorIconsRegular.shieldCheck,
      title: 'Privacy',
      detail:
          'What leaves your photos’ files when they leave your library. '
          'Each save asks, starting from these, which this device remembers.',
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Saving and downloading', style: NfType.label),
          const SizedBox(height: 8),
          _choices(PhotoSaveKind.download, _download.value),
          const SizedBox(height: 16),
          Text('Exporting your library', style: NfType.label),
          const SizedBox(height: 8),
          _choices(PhotoSaveKind.export, _export.value),
          const SizedBox(height: 14),
          Text(
            'Albums and your partner share leave out where photos were '
            'taken unless you turn it on for each, in its sharing settings.',
            style: NfType.caption,
          ),
        ],
      ),
    ),
  );
}

class _LockedPanel extends SignalWidget {
  const _LockedPanel();

  @override
  Widget build(BuildContext context) {
    final folder = getIt<LockedFolderService>().folder.value;
    final setUp = folder?.setUp ?? false;
    return AccountPanel(
      icon: PhosphorIconsRegular.lockSimple,
      title: 'Locked Folder',
      detail: setUp
          ? 'Behind a passphrase of its own, and kept out of everything else.'
          : 'Photos behind a passphrase of their own, kept out of your '
                'timeline, albums and searches.',
      child: Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          NfButton(
            label: setUp ? 'Open' : 'Set up',
            size: NfButtonSize.small,
            icon: const Icon(PhosphorIconsRegular.lockSimpleOpen),
            onPressed: () => unawaited(
              getIt<NavService>().push<void>(const LockedFolderPage()),
            ),
          ),
          if (setUp) ...[
            NfButton(
              label: 'Change passphrase…',
              size: NfButtonSize.small,
              icon: const Icon(PhosphorIconsRegular.key),
              onPressed: () => unawaited(openChangePassphrase()),
            ),
            NfButton(
              label: 'Delete Locked Folder…',
              size: NfButtonSize.small,
              style: NfButtonStyle.danger,
              onPressed: () => unawaited(openResetLockedFolder()),
            ),
          ],
        ],
      ),
    );
  }
}

/// Bringing a library in and taking it out.
class _MovePanel extends StatelessWidget {
  const _MovePanel();

  @override
  Widget build(BuildContext context) => AccountPanel(
    icon: PhosphorIconsRegular.archive,
    title: 'Export and import',
    detail:
        'Everything but the trash as one zip, laid out like Google Takeout, '
        'with your albums and edits. Importing it, or a Takeout from Google '
        'Photos, brings it all back.',
    child: Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        NfButton(
          label: 'Export your library',
          size: NfButtonSize.small,
          icon: const Icon(PhosphorIconsRegular.export),
          onPressed: () => unawaited(exportLibrary()),
        ),
        NfButton(
          label: 'Import from Google Takeout…',
          size: NfButtonSize.small,
          icon: const Icon(PhosphorIconsRegular.fileZip),
          onPressed: () => unawaited(openTakeoutImport()),
        ),
      ],
    ),
  );
}

const _sizes = [
  GPhotoCopySize.MP_16,
  GPhotoCopySize.MP_24,
  GPhotoCopySize.MP_50,
  GPhotoCopySize.MP_100,
  GPhotoCopySize.FULL,
];

String _sizeLabel(GPhotoCopySize size) =>
    size == GPhotoCopySize.FULL ? 'Full' : '${_megapixels(size)} MP';

int? _megapixels(GPhotoCopySize size) => switch (size) {
  GPhotoCopySize.MP_16 => 16,
  GPhotoCopySize.MP_24 => 24,
  GPhotoCopySize.MP_50 => 50,
  GPhotoCopySize.MP_100 => 100,
  _ => null,
};

/// What a copy of `size` in `format` keeps: an AVIF copy has at most 88
/// MP, which the server's encoder takes.
String sizeNote(GPhotoImageFormat format, GPhotoCopySize size) {
  final most = _megapixels(size);
  if (format == GPhotoImageFormat.AVIF && (most == null || most > 88)) {
    return 'Larger photos are scaled down to 88 megapixels, the most an AVIF copy has.';
  }
  return most == null
      ? 'Copies keep every pixel.'
      : 'Larger photos are scaled down to $most megapixels.';
}
