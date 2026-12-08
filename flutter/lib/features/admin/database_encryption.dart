// SPDX-License-Identifier: AGPL-3.0-only
//
// Whether the database is encrypted at rest, as the web's
// `DatabaseEncryption.svelte`: Administration → General and the setup guide's
// Keys step both show this one. Changing it rewrites the database whole while
// the server restarts, so it's confirmed first and the server is waited out
// after.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/admin_database_encryption.req.gql.dart';
import '../../graphql/queries/__generated__/server_info.req.gql.dart';
import '../../graphql/queries/__generated__/set_database_encryption.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_choices.dart';
import '../../widgets/nf_state.dart';
import 'admin_widgets.dart';

typedef _State = ({bool encrypted, bool? pending, String? lastError});

class DatabaseEncryption extends StatefulWidget {
  const DatabaseEncryption({super.key});

  @override
  State<DatabaseEncryption> createState() => _DatabaseEncryptionState();
}

class _DatabaseEncryptionState extends State<DatabaseEncryption> {
  final _state = signal<_State?>(null);
  final _error = signal<String?>(null);
  final _choice = signal<bool?>(null);
  final _restarting = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GAdminDatabaseEncryptionReq(
          (b) => b..fetchPolicy = FetchPolicy.NoCache,
        ),
      );
      if (!mounted) return;
      final got = data.databaseEncryption;
      batch(() {
        _state.value = (
          encrypted: got.encrypted,
          pending: got.pending,
          lastError: got.lastError,
        );
        _choice.value = got.encrypted;
        _error.value = null;
      });
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  Future<void> _pick(bool encrypted) async {
    final state = _state.value;
    if (state == null || encrypted == state.encrypted) return;
    _choice.value = encrypted;
    final confirmed = await getIt<NavService>().openSheet<bool>(
      (context) => _Confirm(encrypted: encrypted),
    );
    if (!mounted) return;
    if (confirmed != true) {
      _choice.value = _state.value?.encrypted;
      return;
    }
    await _apply(encrypted);
  }

  Future<void> _apply(bool encrypted) async {
    final graphql = getIt<GraphqlService>();
    final toasts = getIt<ToastService>();
    final done = await toasts.attempt(
      () => graphql.run(
        GSetDatabaseEncryptionReq((b) => b.vars.encrypted = encrypted),
      ),
    );
    if (!mounted) return;
    if (done == null) {
      _choice.value = _state.value?.encrypted;
      return;
    }
    _restarting.value = true;
    // The server answers, then restarts and rewrites the database before it
    // opens again.
    await Future<void>.delayed(const Duration(milliseconds: 1500));
    while (mounted) {
      try {
        await graphql.run(
          GServerInfoReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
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
    final state = _state.value;
    if (state?.lastError != null) {
      toasts.show(
        'The database couldn’t be rewritten, so it was left as it was.',
        kind: ToastKind.error,
      );
    } else {
      toasts.show(
        state?.encrypted ?? encrypted
            ? 'The database is encrypted. Back up database.key.'
            : 'The database is no longer encrypted.',
        kind: ToastKind.success,
      );
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final state = _state.value;
      if (state == null) {
        if (_error.value case final error?) {
          return NfState.error(
            title: 'Couldn’t read the database’s encryption',
            message: error,
            retry: () => unawaited(_load()),
          );
        }
        return const NfSkeleton(height: 96, radius: NfRadii.l);
      }
      final restarting = _restarting.value;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 12,
        children: [
          NfChoices<bool>(
            label: 'Database encryption',
            columns: 2,
            value: _choice.value,
            enabled: !restarting,
            onChanged: (value) => unawaited(_pick(value)),
            items: const [
              NfChoice(
                value: true,
                title: 'Encrypted',
                body:
                    'A stolen disk or a copied backup gives nothing away '
                    'without database.key.',
                icon: PhosphorIconsRegular.lockSimple,
                note: 'Recommended',
              ),
              NfChoice(
                value: false,
                title: 'Not encrypted',
                body:
                    'Anything that can read the data folder can read accounts '
                    'and history, but there’s no key to lose.',
                icon: PhosphorIconsRegular.lockSimpleOpen,
              ),
            ],
          ),
          if (restarting)
            Semantics(
              liveRegion: true,
              child: Row(
                children: [
                  const SizedBox.square(
                    dimension: 14,
                    child: CircularProgressIndicator(strokeWidth: 1.8),
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Text(
                      'Restarting and rewriting the database. This takes a '
                      'few seconds on a new server, longer on a big one.',
                      style: NfType.small,
                    ),
                  ),
                ],
              ),
            )
          else if (state.lastError case final error?)
            Notice('The last change didn’t apply, so nothing was lost: $error'),
        ],
      );
    },
  );
}

class _Confirm extends StatelessWidget {
  const _Confirm({required this.encrypted});
  final bool encrypted;

  @override
  Widget build(BuildContext context) => AdminSheet(
    title: encrypted
        ? 'Encrypt the database?'
        : 'Stop encrypting the database?',
    footer: [
      NfButton(
        label: 'Cancel',
        style: NfButtonStyle.ghost,
        onPressed: () => Navigator.of(context).pop(false),
      ),
      NfButton(
        label: encrypted ? 'Encrypt and restart' : 'Stop and restart',
        style: NfButtonStyle.primary,
        onPressed: () => Navigator.of(context).pop(true),
      ),
    ],
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 12,
      children: [
        Text(
          encrypted
              ? 'The server restarts and rewrites its database encrypted under '
                    'a new database.key. It’s unreachable while it does: '
                    'seconds now, longer once it holds a big library.'
              : 'The server restarts and rewrites its database unencrypted, '
                    'then sets database.key aside as database.key.retired-…, '
                    'which backups made until now still need. It’s unreachable '
                    'while it does: seconds now, longer once it holds a big '
                    'library.',
          style: NfType.bodyMuted,
        ),
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
          decoration: BoxDecoration(
            color: NfColors.warningSoft,
            borderRadius: BorderRadius.circular(NfRadii.m),
          ),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Padding(
                padding: EdgeInsets.only(top: 2),
                child: Icon(
                  PhosphorIconsFill.warning,
                  size: 18,
                  color: NfColors.warning,
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Text(
                  encrypted
                      ? 'From then on the database opens only with that key. '
                            'Back it up below once the server is back.'
                      : 'Anyone who can read the data folder, or one of its '
                            'backups, can then read accounts, watch history '
                            'and the keys plugins keep. Encrypted photos stay '
                            'encrypted under their own key.',
                  style: nfText(14, height: 1.5),
                ),
              ),
            ],
          ),
        ),
      ],
    ),
  );
}
