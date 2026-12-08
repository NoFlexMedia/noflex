// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/admin_local_urls.data.gql.dart';
import '../../graphql/queries/__generated__/admin_local_urls.req.gql.dart';
import '../../graphql/queries/__generated__/admin_local_urls.var.gql.dart';
import '../../graphql/queries/__generated__/set_local_urls.req.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../account/account_widgets.dart';
import 'admin_widgets.dart';

typedef _Settings = GAdminLocalUrlsData_localUrlSettings;

/// Where apps on the server's own network play from (`setLocalUrls`), over
/// the configuration's `local_urls`.
class LocalUrlsPanel extends StatefulWidget {
  const LocalUrlsPanel({super.key});

  @override
  State<LocalUrlsPanel> createState() => _LocalUrlsPanelState();
}

class _LocalUrlsPanelState extends State<LocalUrlsPanel> {
  late final Query<GAdminLocalUrlsData, GAdminLocalUrlsVars> _query;
  late final void Function() _stopSeed;
  final _urls = TextEditingController();
  final _saving = signal(false);
  _Settings? _seeded;

  @override
  void initState() {
    super.initState();
    _query = Query(
      getIt<GraphqlService>().client,
      GAdminLocalUrlsReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
    );
    _stopSeed = effect(() {
      final settings = _query.data.value?.localUrlSettings;
      if (settings != null) untracked(() => _seed(settings));
    });
  }

  // Blank falls back to the server's configuration.
  void _seed(_Settings settings) {
    if (settings == _seeded) return;
    _seeded = settings;
    _urls.text = settings.overridden ? settings.urls.join('\n') : '';
  }

  @override
  void dispose() {
    _stopSeed();
    _query.dispose();
    _urls.dispose();
    super.dispose();
  }

  Future<void> _save(List<String> urls) async {
    _saving.value = true;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetLocalUrlsReq(
          (b) => b.vars.urls = urls.isEmpty ? null : ListBuilder(urls),
        ),
      ),
      success: urls.isEmpty
          ? 'Local URLs left to the configuration'
          : 'Local URLs saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (done != null) _query.refetch();
  }

  List<String> get _draft => _urls.text
      .split(RegExp(r'[\s,]+'))
      .where((url) => url.isNotEmpty)
      .toList();

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final settings = _query.data.value?.localUrlSettings;
      if (settings == null) return const SizedBox.shrink();
      final defaults = settings.defaultUrls;
      return AccountPanel(
        icon: PhosphorIconsRegular.shareNetwork,
        title: 'Local network',
        detail: 'Where apps on the server’s own network play from, rather than going out through the router to the public address and back. Each is tried in order, and used only if it answers as this server.',
        child: AdminStack(
          children: [
            Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                NfField(
                  controller: _urls,
                  label: 'Local URLs',
                  hint: defaults.isEmpty
                      ? 'http://192.168.1.10:28793'
                      : defaults.join('\n'),
                  autocorrect: false,
                  keyboardType: TextInputType.multiline,
                  maxLines: 3,
                ),
                FieldNote(
                  'One a line: a scheme, host and port alone. Left blank, ${defaults.isEmpty ? 'apps get none: the configuration lists none, and the server listens where they can’t reach it, as behind a reverse proxy' : 'apps use the configuration’s, shown faded'}. Saved here, they replace the configuration’s local_urls at once.',
                ),
              ],
            ),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                NfButton(
                  label: 'Save',
                  style: NfButtonStyle.primary,
                  size: NfButtonSize.small,
                  busy: _saving.value,
                  onPressed: () => unawaited(_save(_draft)),
                ),
                if (settings.overridden)
                  NfButton(
                    label: 'Use the configuration’s',
                    style: NfButtonStyle.ghost,
                    size: NfButtonSize.small,
                    onPressed: _saving.value
                        ? null
                        : () => unawaited(_save(const [])),
                  ),
              ],
            ),
          ],
        ),
      );
    },
  );
}
