// SPDX-License-Identifier: AGPL-3.0-only
//
// Asking for the Locked Folder's passphrase, from anywhere that moves photos
// into it, as the web's `UnlockDialog.svelte`.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_field.dart';
import 'locked_folder.dart';
import 'locked_page.dart';

/// Make sure the Locked Folder is open, asking for its passphrase if need
/// be. One that isn't set up yet offers to set it up instead. Returns
/// whether it's unlocked.
Future<bool> openLockedFolder({String? reason}) async {
  final folder = getIt<LockedFolderService>();
  await folder.load();
  final state = folder.folder.value;
  if (state == null) {
    final error = folder.error.value;
    if (error != null) {
      getIt<ToastService>().show(error, kind: ToastKind.error);
    }
    return false;
  }
  if (!state.setUp) {
    getIt<ToastService>().show(
      'Set up your Locked Folder first.',
      actionLabel: 'Set up',
      action: () =>
          unawaited(getIt<NavService>().push<void>(const LockedFolderPage())),
    );
    return false;
  }
  if (folder.unlocked.value) return true;
  final unlocked = await getIt<NavService>().openSheet<bool>(
    (context) => UnlockSheet(reason: reason),
  );
  return unlocked ?? false;
}

class UnlockSheet extends StatefulWidget {
  const UnlockSheet({super.key, this.reason});

  final String? reason;

  @override
  State<UnlockSheet> createState() => _UnlockSheetState();
}

class _UnlockSheetState extends State<UnlockSheet> {
  final _passphrase = TextEditingController();
  final _busy = signal(false);
  final _error = signal<String?>(null);

  @override
  void dispose() {
    _passphrase.dispose();
    super.dispose();
  }

  Future<void> _unlock() async {
    if (_passphrase.text.isEmpty) return;
    _busy.value = true;
    _error.value = null;
    try {
      await getIt<LockedFolderService>().unlock(_passphrase.text);
      if (mounted) Navigator.of(context).pop(true);
    } on Exception catch (cause) {
      _error.value = cause.toString();
    } finally {
      _passphrase.clear();
      if (mounted) _busy.value = false;
    }
  }

  @override
  Widget build(BuildContext context) => Padding(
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
          Text('Unlock your Locked Folder', style: NfType.sectionTitle),
          const SizedBox(height: 6),
          Text(
            widget.reason ?? 'It stays unlocked here for ten minutes.',
            style: NfType.small,
          ),
          const SizedBox(height: 16),
          NfField(
            controller: _passphrase,
            label: 'Passphrase',
            obscure: true,
            autofocus: true,
            autocorrect: false,
            autofillHints: const [AutofillHints.password],
            onSubmitted: (_) => unawaited(_unlock()),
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
                onPressed: () => Navigator.of(context).pop(false),
              ),
              const SizedBox(width: 10),
              NfButton(
                label: 'Unlock',
                style: NfButtonStyle.primary,
                busy: _busy.value,
                onPressed: () => unawaited(_unlock()),
              ),
            ],
          ),
        ],
      ),
    ),
  );
}
