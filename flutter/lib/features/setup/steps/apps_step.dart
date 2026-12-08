// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/authorize_device_code.req.gql.dart';
import '../../../services/graphql.dart';
import '../../../services/toast_service.dart';
import '../../../services/tokens.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_field.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

const _download = 'noflex.dev/download';

/// Every way to watch, and signing a TV in from here while it's in front of
/// them.
class AppsStep extends StatefulWidget {
  const AppsStep(this.guide, {super.key});
  final StepContext guide;

  @override
  State<AppsStep> createState() => _AppsStepState();
}

class _AppsStepState extends State<AppsStep> {
  final _code = TextEditingController();
  final _typed = signal(0);
  final _linking = signal(false);
  final _linked = signal(false);
  final _copied = signal<String?>(null);
  Timer? _uncopy;

  @override
  void dispose() {
    _uncopy?.cancel();
    _code.dispose();
    super.dispose();
  }

  Future<void> _copy(String text) async {
    await Clipboard.setData(ClipboardData(text: text));
    if (!mounted) return;
    _copied.value = text;
    _uncopy?.cancel();
    _uncopy = Timer(const Duration(milliseconds: 1600), () {
      if (mounted) _copied.value = null;
    });
  }

  Future<void> _link() async {
    final code = _code.text.trim();
    if (code.length < 4 || _linking.value) return;
    _linking.value = true;
    final toasts = getIt<ToastService>();
    final data = await toasts.attempt(
      () => getIt<GraphqlService>().run(
        // Codes are capitals, and the server matches them exactly.
        GAuthorizeDeviceCodeReq((b) => b.vars.code = code.toUpperCase()),
      ),
    );
    if (!mounted) return;
    _linking.value = false;
    if (data == null) return;
    if (data.authorizeDeviceCode) {
      _code.clear();
      batch(() {
        _typed.value = 0;
        _linked.value = true;
      });
      toasts.show('Signed in on the TV', kind: ToastKind.success);
    } else {
      toasts.show(
        'That code didn’t match a screen waiting to sign in. Check it, or '
        'show a new one on the TV.',
        kind: ToastKind.error,
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final origin = getIt<TokenStore>().origin.value ?? '';
    final platform = defaultTargetPlatform;
    final onPhone =
        platform == TargetPlatform.android || platform == TargetPlatform.iOS;
    return SignalBuilder(
      builder: (context) => StepPage(
        eyebrow: 'Watch anywhere',
        title: 'The apps',
        lead:
            'This server is what you set up once. To watch, people open it in '
            'a browser or one of the apps, which sign in to it and remember '
            'it.',
        wide: true,
        children: [
          SGrid(
            minWidth: 340,
            stagger: true,
            children: [
              SCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: 10,
                  children: [
                    const SCardHead(
                      icon: PhosphorIconsRegular.browser,
                      tone: SIconTone.on,
                      title: 'Any browser',
                      subtitle: 'Nothing to install',
                    ),
                    const SText(
                      'Phones and computers alike. Share this address with '
                      'the people you invite:',
                    ),
                    _Copyable(
                      text: origin,
                      copied: _copied.value == origin,
                      onCopy: () => unawaited(_copy(origin)),
                      label: 'Copy the address',
                    ),
                  ],
                ),
              ),
              SCard(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: 10,
                  children: [
                    const SCardHead(
                      icon: PhosphorIconsRegular.television,
                      tone: SIconTone.on,
                      title: 'Your TV',
                      subtitle: 'Google TV, Android TV and LG webOS',
                    ),
                    const SText(
                      'Open NoFlex on the TV and choose this server. It shows '
                      'a short code: type it here and the TV signs in as you, '
                      'no remote typing needed.',
                    ),
                    if (_linked.value)
                      const FadeUp(
                        child: SStatus(
                          'The TV is signed in. Link another the same way.',
                          tone: SStatusTone.ok,
                        ),
                      ),
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.end,
                      children: [
                        Expanded(
                          child: NfField(
                            controller: _code,
                            hint: 'Code on the TV',
                            autocorrect: false,
                            textCapitalization: TextCapitalization.characters,
                            textInputAction: TextInputAction.done,
                            onChanged: (value) =>
                                _typed.value = value.trim().length,
                            onSubmitted: (_) => unawaited(_link()),
                          ),
                        ),
                        const SizedBox(width: 8),
                        NfButton(
                          label: 'Sign in the TV',
                          busy: _linking.value,
                          onPressed: _typed.value < 4
                              ? null
                              : () => unawaited(_link()),
                        ),
                      ],
                    ),
                    Text(
                      'Later, the same is in You → Devices.',
                      style: NfType.caption,
                    ),
                  ],
                ),
              ),
            ],
          ),
          SGrid(
            minWidth: 240,
            stagger: true,
            children: [
              _App(
                icon: PhosphorIconsRegular.deviceMobile,
                title: 'Phones and tablets',
                subtitle: onPhone ? 'You’re using it now' : 'Android and iOS',
                body:
                    'Downloads to watch offline, photo backup from the camera '
                    'roll, and picture-in-picture.',
                download: onPhone ? null : _download,
                copied: _copied.value == _download,
                onCopy: () => unawaited(_copy(_download)),
              ),
              _App(
                icon: PhosphorIconsRegular.desktopTower,
                title: 'Computers',
                subtitle: onPhone
                    ? 'macOS, Windows and Linux'
                    : 'You’re using it now',
                body:
                    'The same app as on phones, for a bigger screen with a '
                    'keyboard, and plays what browsers can’t.',
                download: onPhone ? _download : null,
                copied: _copied.value == _download,
                onCopy: () => unawaited(_copy(_download)),
              ),
              const _App(
                icon: PhosphorIconsRegular.screencast,
                title: 'Cast and AirPlay',
                subtitle: 'From the browser or the apps',
                body:
                    'Send what’s playing to a Chromecast or Google TV from its '
                    'Play on button, and keep the phone as the remote.',
              ),
            ],
          ),
        ],
      ),
    );
  }
}

/// An address to share, with a button that copies it.
class _Copyable extends StatelessWidget {
  const _Copyable({
    required this.text,
    required this.copied,
    required this.onCopy,
    required this.label,
  });

  final String text;
  final bool copied;
  final VoidCallback onCopy;
  final String label;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.fromLTRB(12, 4, 4, 4),
    decoration: BoxDecoration(
      color: NfColors.bg,
      borderRadius: BorderRadius.circular(NfRadii.m),
      border: Border.all(color: NfColors.line),
    ),
    child: Row(
      children: [
        Expanded(
          child: SelectableText(
            text,
            maxLines: 1,
            style: nfText(14, weight: 550),
          ),
        ),
        AnimatedSwitcher(
          duration: NfMotion.fast,
          transitionBuilder: (child, animation) =>
              ScaleTransition(scale: animation, child: child),
          child: NfIconButton(
            key: ValueKey(copied),
            icon: copied ? PhosphorIconsBold.check : PhosphorIconsRegular.copy,
            label: copied ? 'Copied' : label,
            color: copied ? NfColors.success : NfColors.text,
            size: 38,
            iconSize: 16,
            onPressed: onCopy,
          ),
        ),
      ],
    ),
  );
}

class _App extends StatelessWidget {
  const _App({
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.body,
    this.download,
    this.copied = false,
    this.onCopy,
  });

  final IconData icon;
  final String title;
  final String subtitle;
  final String body;

  /// Where to get it, shown to copy: only provider credits open a browser.
  final String? download;
  final bool copied;
  final VoidCallback? onCopy;

  @override
  Widget build(BuildContext context) => SCard(
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 10,
      children: [
        SCardHead(icon: icon, title: title, subtitle: subtitle),
        SText(body),
        if (download case final download?) ...[
          const Spacer(),
          _Copyable(
            text: download,
            copied: copied,
            onCopy: onCopy!,
            label: 'Copy where to get it',
          ),
        ],
      ],
    ),
  );
}
