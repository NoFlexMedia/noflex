// SPDX-License-Identifier: AGPL-3.0-only
//
// Everything before the shell but choosing who's watching: choosing a server,
// signing in, first-run setup, redeeming an invite, and approving this device
// from a signed-in browser for accounts without a password (external sign-in).

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/create_device_code.req.gql.dart';
import '../../graphql/queries/__generated__/poll_device_code.req.gql.dart';
import '../../services/device_identity.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../widgets/brand_mark.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../downloads/leave_account.dart';

/// What someone typed, as an origin: `192.168.1.5:28793` → `http://192.168.1.5:28793`.
/// Null when it can't be one. A bare host is tried as http: home servers
/// rarely have a certificate, and one that does redirects.
String? normalizeOrigin(String input) {
  var value = input.trim();
  if (value.isEmpty) return null;
  value = value
      .replaceFirst(RegExp(r'/+$'), '')
      .replaceFirst(RegExp(r'/graphql$'), '');
  if (!value.contains('://')) value = 'http://$value';
  final uri = Uri.tryParse(value);
  if (uri == null ||
      uri.host.isEmpty ||
      !(uri.isScheme('http') || uri.isScheme('https'))) {
    return null;
  }
  return uri.toString().replaceFirst(RegExp(r'/+$'), '');
}

class _AuthFrame extends StatelessWidget {
  const _AuthFrame({
    required this.title,
    this.subtitle,
    required this.children,
  });

  final String title;
  final String? subtitle;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Scaffold(
    body: SafeArea(
      child: Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(24),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 400),
            child: AutofillGroup(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const Align(
                    alignment: Alignment.centerLeft,
                    child: BrandMark(size: 44),
                  ),
                  const SizedBox(height: 22),
                  Text(title, style: NfType.pageTitle),
                  if (subtitle != null) ...[
                    const SizedBox(height: 6),
                    Text(subtitle!, style: NfType.bodyMuted),
                  ],
                  const SizedBox(height: 24),
                  ...children,
                ],
              ),
            ),
          ),
        ),
      ),
    ),
  );
}

/// What went wrong on the way in, above whatever would be tried again.
class AuthErrorLine extends StatelessWidget {
  const AuthErrorLine(this.message, {super.key});
  final String message;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: 14),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Icon(
          PhosphorIconsFill.warningCircle,
          size: 18,
          color: NfColors.danger,
        ),
        const SizedBox(width: 8),
        Expanded(
          child: Text(message, style: nfText(14, color: NfColors.danger)),
        ),
      ],
    ),
  );
}

class ConnectScreen extends StatefulWidget {
  const ConnectScreen({super.key});

  @override
  State<ConnectScreen> createState() => _ConnectScreenState();
}

class _ConnectScreenState extends State<ConnectScreen> {
  final _controller = TextEditingController();
  final _error = signal('');
  final _busy = signal(false);

  Future<void> _submit() async {
    final origin = normalizeOrigin(_controller.text);
    if (origin == null) {
      _error.value = 'Enter the address of your NoFlex server.';
      return;
    }
    batch(() {
      _busy.value = true;
      _error.value = '';
    });
    try {
      await getIt<GraphqlService>().probe(origin);
      await getIt<SessionService>().connect(origin);
    } on Exception catch (cause) {
      _error.value = cause.toString();
    } finally {
      _busy.value = false;
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => _AuthFrame(
    title: 'Connect to your server',
    subtitle:
        'NoFlex is self-hosted, so this app needs to know where yours lives.',
    children: [
      SignalBuilder(
        builder: (_) => _error.value.isEmpty
            ? const SizedBox.shrink()
            : AuthErrorLine(_error.value),
      ),
      NfField(
        controller: _controller,
        label: 'Server address',
        hint: '192.168.1.20:28793 or media.example.com',
        keyboardType: TextInputType.url,
        textInputAction: TextInputAction.go,
        autocorrect: false,
        autofocus: true,
        onSubmitted: (_) => _submit(),
      ),
      const SizedBox(height: 16),
      SignalBuilder(
        builder: (_) => NfButton(
          label: 'Continue',
          style: NfButtonStyle.primary,
          size: NfButtonSize.large,
          expand: true,
          busy: _busy.value,
          onPressed: _submit,
        ),
      ),
    ],
  );
}

enum _AuthMode { signIn, invite, code }

class SignInScreen extends StatefulWidget {
  const SignInScreen({super.key});

  @override
  State<SignInScreen> createState() => _SignInScreenState();
}

class _SignInScreenState extends State<SignInScreen> {
  final _username = TextEditingController();
  final _password = TextEditingController();
  final _invite = TextEditingController();
  final _mode = signal(_AuthMode.signIn);
  final _busy = signal(false);
  final _error = signal('');
  final _code = signal<String?>(null);
  final _codeSigningIn = signal(false);
  int _codeAttempt = 0;
  Timer? _poll;

  // As the screen opened. Signing in adds the account a moment before the
  // shell takes over, and this mustn't turn into "Add someone" on the way.
  final _adding = getIt<TokenStore>().accounts.value.isNotEmpty;

  SessionService get _session => getIt<SessionService>();

  Future<void> _run(Future<void> Function() action) async {
    batch(() {
      _busy.value = true;
      _error.value = '';
    });
    try {
      await action();
    } on Exception catch (cause) {
      _error.value = cause.toString();
    } finally {
      _busy.value = false;
    }
  }

  void _submit() {
    final username = _username.text.trim();
    final password = _password.text;
    if (_mode.value == _AuthMode.invite) {
      unawaited(
        _run(
          () => _session.redeemInvite(
            _inviteToken(_invite.text),
            username,
            password,
          ),
        ),
      );
    } else {
      unawaited(_run(() => _session.login(username, password)));
    }
  }

  /// A pasted invite link works as well as its token.
  static String _inviteToken(String input) {
    final trimmed = input.trim();
    return Uri.tryParse(trimmed)?.queryParameters['token'] ?? trimmed;
  }

  bool _isCurrentCodeAttempt(int attempt) =>
      attempt == _codeAttempt && _session.phase.value == AppPhase.auth;

  void _cancelCode() {
    _codeAttempt++;
    _poll?.cancel();
    _poll = null;
  }

  void _backToSignIn() {
    final mode = _mode.value;
    if (mode == _AuthMode.signIn || _codeSigningIn.value) return;
    batch(() {
      if (mode == _AuthMode.code) {
        _cancelCode();
        _code.value = null;
        _error.value = '';
      }
      _mode.value = _AuthMode.signIn;
    });
  }

  Future<void> _startCode() async {
    if (_mode.value == _AuthMode.code) return;
    final attempt = ++_codeAttempt;
    batch(() {
      _mode.value = _AuthMode.code;
      _error.value = '';
    });
    try {
      final identity = getIt<DeviceIdentity>();
      final data = await getIt<GraphqlService>().run(
        GCreateDeviceCodeReq(
          (b) => b.vars
            ..client = identity.clientName
            ..device = identity.name,
        ),
      );
      if (!_isCurrentCodeAttempt(attempt)) return;
      final code = data.createDeviceCode.code;
      _code.value = code;
      _schedulePoll(attempt, code);
    } on Exception catch (cause) {
      if (_isCurrentCodeAttempt(attempt)) _error.value = cause.toString();
    }
  }

  void _schedulePoll(int attempt, String code) {
    // Polling can consume an approval, so don't overlap requests.
    _poll = Timer(const Duration(seconds: 3), () => _checkCode(attempt, code));
  }

  Future<void> _checkCode(int attempt, String code) async {
    if (!_isCurrentCodeAttempt(attempt)) return;
    try {
      final data = await getIt<GraphqlService>().run(
        GPollDeviceCodeReq((b) => b.vars.code = code),
      );
      if (!_isCurrentCodeAttempt(attempt)) return;
      final result = data.pollDeviceCode;
      if (result != null) {
        // The session is adopted before the shell is ready, so Back can't
        // cancel once signIn starts.
        _codeSigningIn.value = true;
        await _session.signIn(
          userId: result.user.id,
          name: result.user.name,
          hasPin: result.user.hasPin,
          access: result.token,
          refresh: result.refreshToken,
        );
        return;
      }
    } on Exception catch (cause) {
      if (!_isCurrentCodeAttempt(attempt)) return;
      if (_codeSigningIn.value || cause is! ServerUnreachable) {
        batch(() {
          _code.value = null;
          _error.value = cause.toString();
        });
        return;
      }
      // Keep polling; the code outlives a blip.
    } finally {
      if (_codeSigningIn.value && _isCurrentCodeAttempt(attempt)) {
        _codeSigningIn.value = false;
      }
    }
    _schedulePoll(attempt, code);
  }

  @override
  void dispose() {
    _cancelCode();
    _username.dispose();
    _password.dispose();
    _invite.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (_) {
      final mode = _mode.value;
      final server =
          _session.serverName.value ?? getIt<TokenStore>().origin.value ?? '';
      final message = _error.value.isNotEmpty
          ? _error.value
          : _session.authError.value;
      // Someone is already signed in here, so this is adding another: there's
      // a "Who's watching?" to go back to, and the server isn't theirs to change.
      final tokens = getIt<TokenStore>();
      final adding = _adding;
      // Or bringing back someone whose session ended.
      final returning = tokens.account(_session.signingInFor.value);
      final frame = _AuthFrame(
        title: switch (mode) {
          _AuthMode.signIn =>
            returning != null
                ? 'Sign in again'
                : adding
                ? 'Add someone'
                : 'Sign in',
          _AuthMode.invite => 'Accept your invite',
          _AuthMode.code => 'Approve this device',
        },
        subtitle: server,
        children: [
          if (message.isNotEmpty)
            AuthErrorLine(message)
          else if (returning != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 14),
              child: Text(
                '${returning.name} was signed out here. Sign in as them to '
                'bring their profile back.',
                style: NfType.bodyMuted,
              ),
            ),
          if (mode == _AuthMode.code) ...[
            Text(
              'On a device that’s already signed in, open Account → Devices and enter this code.',
              style: NfType.bodyMuted,
            ),
            const SizedBox(height: 18),
            Center(
              child: _code.value == null
                  ? const CircularProgressIndicator()
                  : SelectableText(
                      _code.value!,
                      style: nfText(
                        40,
                        weight: 700,
                        letterSpacing: 6,
                        features: NfType.tabular,
                      ),
                    ),
            ),
            const SizedBox(height: 18),
            NfButton(
              label: 'Back to sign in',
              style: NfButtonStyle.ghost,
              expand: true,
              onPressed: _codeSigningIn.value ? null : _backToSignIn,
            ),
          ] else ...[
            if (mode == _AuthMode.invite) ...[
              NfField(
                controller: _invite,
                label: 'Invite link or code',
                autocorrect: false,
                textInputAction: TextInputAction.next,
              ),
              const SizedBox(height: 12),
            ],
            NfField(
              controller: _username,
              label: mode == _AuthMode.invite
                  ? 'Choose a username'
                  : 'Username',
              autocorrect: false,
              textInputAction: TextInputAction.next,
              autofillHints: const [AutofillHints.username],
            ),
            const SizedBox(height: 12),
            NfField(
              controller: _password,
              label: mode == _AuthMode.invite
                  ? 'Choose a password'
                  : 'Password',
              obscure: true,
              textInputAction: TextInputAction.go,
              autofillHints: const [AutofillHints.password],
              onSubmitted: (_) => _submit(),
            ),
            const SizedBox(height: 16),
            NfButton(
              label: mode == _AuthMode.invite ? 'Create account' : 'Sign in',
              style: NfButtonStyle.primary,
              size: NfButtonSize.large,
              expand: true,
              busy: _busy.value,
              onPressed: _submit,
            ),
            const SizedBox(height: 18),
            Wrap(
              alignment: WrapAlignment.center,
              spacing: 6,
              children: [
                TextButton(
                  onPressed: mode == _AuthMode.invite
                      ? _backToSignIn
                      : () => _mode.value = _AuthMode.invite,
                  child: Text(
                    mode == _AuthMode.invite
                        ? 'I have an account'
                        : 'I have an invite',
                    style: nfText(13, weight: 600, color: NfColors.text2),
                  ),
                ),
                TextButton(
                  onPressed: _startCode,
                  child: Text(
                    'Sign in with a code',
                    style: nfText(13, weight: 600, color: NfColors.text2),
                  ),
                ),
                if (adding)
                  TextButton(
                    onPressed: _session.cancelAddProfile,
                    child: Text(
                      'Back to profiles',
                      style: nfText(13, weight: 600, color: NfColors.text2),
                    ),
                  )
                else
                  TextButton(
                    onPressed: () => unawaited(changeServer()),
                    child: Text(
                      'Change server',
                      style: nfText(13, weight: 600, color: NfColors.text2),
                    ),
                  ),
              ],
            ),
            if (returning != null) ...[
              const SizedBox(height: 10),
              Center(
                child: NfButton(
                  label: 'Remove ${returning.name}',
                  style: NfButtonStyle.danger,
                  size: NfButtonSize.small,
                  icon: const Icon(PhosphorIconsRegular.trash),
                  onPressed: () => unawaited(removeProfile(returning)),
                ),
              ),
            ],
          ],
        ],
      );
      return PopScope<void>(
        canPop:
            mode == _AuthMode.signIn || _session.phase.value != AppPhase.auth,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) _backToSignIn();
        },
        child: frame,
      );
    },
  );
}

class SetupScreen extends StatefulWidget {
  const SetupScreen({super.key});

  @override
  State<SetupScreen> createState() => _SetupScreenState();
}

class _SetupScreenState extends State<SetupScreen> {
  final _username = TextEditingController();
  final _password = TextEditingController();
  final _busy = signal(false);
  final _error = signal('');

  Future<void> _submit() async {
    batch(() {
      _busy.value = true;
      _error.value = '';
    });
    try {
      await getIt<SessionService>().completeSetup(
        _username.text.trim(),
        _password.text,
      );
    } on Exception catch (cause) {
      _error.value = cause.toString();
    } finally {
      _busy.value = false;
    }
  }

  @override
  void dispose() {
    _username.dispose();
    _password.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => _AuthFrame(
    title: 'Welcome to NoFlex',
    subtitle: 'This server has no accounts yet. Create the administrator.',
    children: [
      SignalBuilder(
        builder: (_) => _error.value.isEmpty
            ? const SizedBox.shrink()
            : AuthErrorLine(_error.value),
      ),
      NfField(
        controller: _username,
        label: 'Username',
        autocorrect: false,
        textInputAction: TextInputAction.next,
      ),
      const SizedBox(height: 12),
      NfField(
        controller: _password,
        label: 'Password',
        obscure: true,
        textInputAction: TextInputAction.go,
        onSubmitted: (_) => _submit(),
      ),
      const SizedBox(height: 16),
      SignalBuilder(
        builder: (_) => NfButton(
          label: 'Create account',
          style: NfButtonStyle.primary,
          size: NfButtonSize.large,
          expand: true,
          busy: _busy.value,
          onPressed: _submit,
        ),
      ),
    ],
  );
}
