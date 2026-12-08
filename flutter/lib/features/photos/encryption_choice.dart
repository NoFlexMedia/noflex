// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';

import '../../theme.dart';
import '../account/account_widgets.dart';

/// Whether a Photos library's files are encrypted on disk, and what each
/// way costs, as on the web. `required` is the administrator insisting.
class EncryptionChoice extends StatelessWidget {
  const EncryptionChoice({
    super.key,
    required this.value,
    required this.onChanged,
    this.required = false,
  });

  final bool value;
  final ValueChanged<bool> onChanged;
  final bool required;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      AccountToggle(
        title: 'Encrypt photos on disk',
        detail: required
            ? 'Your administrator requires it on this server.'
            : value
            ? 'On: someone who takes the server’s disk or browses its folders '
                  'sees only scrambled files.'
            : 'Off: your photos are ordinary files on the server.',
        value: value || required,
        onChanged: required ? null : onChanged,
      ),
      const SizedBox(height: 8),
      Container(
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: NfColors.surface2,
          borderRadius: BorderRadius.circular(NfRadii.s),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text.rich(
              TextSpan(
                children: [
                  TextSpan(
                    text: 'Encrypted ',
                    style: NfType.caption.copyWith(color: NfColors.text),
                  ),
                  const TextSpan(
                    text:
                        'photos open only with the server’s key file, '
                        'photos.key. If it’s lost, so are they, backups of the '
                        'photos included, so the server’s administrator must '
                        'keep a copy of it somewhere safe.',
                  ),
                ],
              ),
              style: NfType.caption,
            ),
            const SizedBox(height: 6),
            Text.rich(
              TextSpan(
                children: [
                  TextSpan(
                    text: 'Unencrypted ',
                    style: NfType.caption.copyWith(color: NfColors.text),
                  ),
                  const TextSpan(
                    text:
                        'photos can be backed up and opened by any tool, with '
                        'nothing to lose. The server’s own disk encryption, if '
                        'it has it, still keeps them from a stolen disk.',
                  ),
                ],
              ),
              style: NfType.caption,
            ),
          ],
        ),
      ),
    ],
  );
}
