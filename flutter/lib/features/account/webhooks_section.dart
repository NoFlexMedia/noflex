// SPDX-License-Identifier: AGPL-3.0-only
//
// The viewer's own URLs for plugins' per-user webhook routes, as the web's
// Account → Integrations shows them: what a player or service sending events
// for them calls, without signing in.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';
import 'account_controller.dart';
import 'account_widgets.dart';

String _name(AccountWebhook hook) => hook.label ?? hook.routeKey;

class WebhooksSection extends StatelessWidget {
  const WebhooksSection({super.key, required this.controller});
  final AccountController controller;

  Future<void> _make(AccountWebhook hook) async {
    if (hook.createdAt != null &&
        !await confirmAction(
          title: 'Replace the URL for ${_name(hook)}?',
          message: 'The current URL stops working at once, so update the service that sends to it.',
          confirmLabel: 'Replace',
          danger: true,
        )) {
      return;
    }
    final url = await controller.createWebhookUrl(hook);
    if (url == null) return;
    final fill = hook.path.contains('{')
        ? '\n\nReplace each {…} part with what ${hook.pluginName} expects.'
        : '';
    // There's no seeing it again, so this stays up until they've dealt with it.
    final copy = await confirmAction(
      title: 'Your new webhook URL',
      message:
          'Copy it now. NoFlex keeps only a hash, so this is the only time it’s shown.\n\n$url$fill',
      confirmLabel: 'Copy URL',
      cancelLabel: 'Done',
    );
    if (!copy) return;
    await Clipboard.setData(ClipboardData(text: url));
    getIt<ToastService>().show('URL copied', kind: ToastKind.success);
  }

  Future<void> _revoke(AccountWebhook hook) async {
    final confirmed = await confirmAction(
      title: 'Revoke the URL for ${_name(hook)}?',
      message: 'Anything still sending to it reaches nothing. You can make a new one later.',
      confirmLabel: 'Revoke',
      danger: true,
    );
    if (confirmed) await controller.revokeWebhookUrl(hook);
  }

  @override
  Widget build(BuildContext context) => AccountColumn(
    children: [
      AccountPanel(
        icon: PhosphorIconsRegular.webhooksLogo,
        title: 'Webhooks',
        detail: 'Your own URLs for services that send NoFlex events for you',
        child: SignalBuilder(
          builder: (context) {
            final hooks = controller.webhooks.value;
            if (hooks.isEmpty) {
              return Text(
                'No plugin on this server offers a webhook now.',
                style: NfType.small,
              );
            }
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final hook in hooks)
                  AccountRow(
                    title: _name(hook),
                    icon: hook.createdAt == null
                        ? PhosphorIconsRegular.webhooksLogo
                        : PhosphorIconsRegular.check,
                    isCurrent: hook.createdAt != null,
                    detail: hook.createdAt == null
                        ? '${hook.pluginName} · No URL yet'
                        : '${hook.pluginName} · URL made ${formatDate(hook.createdAt)}',
                    trailing: hook.createdAt == null
                        ? NfButton(
                            label: 'Create URL',
                            semanticLabel: 'Create a URL for ${_name(hook)}',
                            size: NfButtonSize.small,
                            icon: const Icon(PhosphorIconsRegular.plus),
                            onPressed: () => unawaited(_make(hook)),
                          )
                        : Wrap(
                            spacing: 4,
                            children: [
                              NfButton(
                                label: 'New URL',
                                semanticLabel:
                                    'Replace the URL for ${_name(hook)}',
                                style: NfButtonStyle.ghost,
                                size: NfButtonSize.small,
                                onPressed: () => unawaited(_make(hook)),
                              ),
                              NfButton(
                                label: 'Revoke',
                                semanticLabel:
                                    'Revoke the URL for ${_name(hook)}',
                                style: NfButtonStyle.ghost,
                                size: NfButtonSize.small,
                                onPressed: () => unawaited(_revoke(hook)),
                              ),
                            ],
                          ),
                  ),
              ],
            );
          },
        ),
      ),
    ],
  );
}
