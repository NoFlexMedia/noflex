// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_state.dart';
import '../account/account_widgets.dart';
import 'encryption_choice.dart';
import 'photo_saving.dart';
import 'photos_service.dart';

Future<void> openLibrarySettings() =>
    getIt<NavService>().openSheet<void>((context) => const _LibrarySettings());

/// The settings across the viewer's whole library, as on the web.
class _LibrarySettings extends StatefulWidget {
  const _LibrarySettings();

  @override
  State<_LibrarySettings> createState() => _LibrarySettingsState();
}

class _LibrarySettingsState extends State<_LibrarySettings> {
  final _name = TextEditingController();
  final _grace = TextEditingController();
  final _fidelity = signal(GPhotoFidelity.OPTIMIZED);
  final _pregenerate = signal(false);
  final _encrypted = signal(true);
  final _saving = signal(false);
  // While the library's files convert, how far they've got: (done, total).
  final _converting = signal<(int, int)?>(null);
  final _encryptedNow = signal(true);
  Timer? _poll;

  @override
  void initState() {
    super.initState();
    final library = getIt<PhotosService>().library.value;
    if (library == null) return;
    _name.text = library.library?.name ?? 'Photos';
    _grace.text = library.originalGraceDays?.toString() ?? '';
    _fidelity.value = library.defaultFidelity;
    _pregenerate.value = library.pregeneratePreviews;
    _encrypted.value = library.encrypted;
    _encryptedNow.value = library.encrypted;
    final conversion = library.conversion;
    if (conversion != null) {
      _converting.value = (
        conversion.total - conversion.remaining,
        conversion.total,
      );
      _follow();
    }
  }

  /// Ask after the conversion every couple of seconds until it's done.
  void _follow() {
    _poll ??= Timer.periodic(const Duration(seconds: 2), (_) async {
      final now = await getIt<PhotosService>().conversion().catchError(
        (_) => null,
      );
      if (!mounted || now == null) return;
      _encryptedNow.value = now.encrypted;
      final conversion = now.conversion;
      _converting.value = conversion == null
          ? null
          : (conversion.total - conversion.remaining, conversion.total);
      if (conversion == null) {
        _poll?.cancel();
        _poll = null;
      }
    });
  }

  @override
  void dispose() {
    _poll?.cancel();
    _name.dispose();
    _grace.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    _saving.value = true;
    final name = _name.text.trim();
    final done = await getIt<ToastService>().attempt(
      () => getIt<PhotosService>().save(
        name: name.isEmpty ? 'Photos' : name,
        fidelity: _fidelity.value,
        graceDays: int.tryParse(_grace.text.trim()),
        pregenerate: _pregenerate.value,
        encrypted:
            _encrypted.value ||
            (getIt<PhotosService>().policy.value?.requireEncryption ?? false),
      ),
      success: 'Photos settings saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (done != null) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final photos = getIt<PhotosService>();
      final library = photos.library.value;
      final policy = photos.policy.value;
      if (library == null) return const SizedBox.shrink();
      final used = library.usage.storedBytes + library.usage.reservedBytes;
      final quota = library.quotaBytes;
      final allowOriginal = policy?.allowOriginal ?? false;
      final allowPregenerated = policy?.allowPregeneratedPreviews ?? false;
      final optimized = _fidelity.value == GPhotoFidelity.OPTIMIZED;
      return SingleChildScrollView(
        padding: const EdgeInsets.all(22),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Photos settings', style: NfType.sectionTitle),
            const SizedBox(height: 4),
            Text('These apply across your whole library.', style: NfType.small),
            const SizedBox(height: 18),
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
                NfChoiceChip(
                  label: 'Storage saver',
                  selected: optimized,
                  onTap: () => _fidelity.value = GPhotoFidelity.OPTIMIZED,
                ),
                if (allowOriginal)
                  NfChoiceChip(
                    label: 'Original',
                    selected: !optimized,
                    onTap: () => _fidelity.value = GPhotoFidelity.ORIGINAL,
                  ),
              ],
            ),
            const SizedBox(height: 6),
            Text(
              '${optimized ? 'As a smaller AVIF or AV1 copy that looks the same; the original goes after the grace period.' : 'Exactly as uploaded, at full size.'}'
              '${allowOriginal ? '' : ' Your administrator keeps originals off.'}',
              style: NfType.caption,
            ),
            if (optimized) ...[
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
            const SizedBox(height: 20),
            Text('YOUR LIBRARY', style: NfType.eyebrow),
            const SizedBox(height: 10),
            Text(
              'Everything but the trash as one zip, laid out like Google '
              'Takeout, with your albums and edits. Importing it brings it '
              'all back.',
              style: NfType.small,
            ),
            const SizedBox(height: 10),
            Align(
              alignment: Alignment.centerLeft,
              child: NfButton(
                label: 'Export your library',
                icon: const Icon(PhosphorIconsRegular.archive),
                onPressed: () {
                  Navigator.of(context).pop();
                  unawaited(exportLibrary());
                },
              ),
            ),
            const SizedBox(height: 20),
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
                  label: 'Save',
                  style: NfButtonStyle.primary,
                  busy: _saving.value,
                  onPressed: () => unawaited(_save()),
                ),
              ],
            ),
          ],
        ),
      );
    },
  );
}
