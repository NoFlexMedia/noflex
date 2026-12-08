// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/create_invite.req.gql.dart';
import '../../../graphql/queries/__generated__/set_downloads_allowed.req.gql.dart';
import '../../../services/graphql.dart';
import '../../../services/toast_service.dart';
import '../../../services/tokens.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../admin/admin_libraries.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

/// Who else uses this server, and what they may take away with them.
class SharingStep extends StatefulWidget {
  const SharingStep(this.guide, {super.key});
  final StepContext guide;

  @override
  State<SharingStep> createState() => _SharingStepState();
}

class _SharingStepState extends State<SharingStep> {
  /// Everything to start with; an invite for one library is a deliberate
  /// narrowing.
  final _picked = signal<Set<String>?>(null);
  final _link = signal<String?>(null);
  final _making = signal(false);
  final _copied = signal(false);

  /// What was just set here, ahead of the next read of the server's state.
  final _downloads = signal<bool?>(null);
  Timer? _uncopy;

  @override
  void dispose() {
    _uncopy?.cancel();
    super.dispose();
  }

  List<AdminLibrary> get _libraries {
    final List<AdminLibrary> all =
        widget.guide.admin.admin.data.value?.libraries.toList() ?? const [];
    return [
      for (final library in all)
        if (library.kind != GLibraryKind.PHOTOS) library,
    ];
  }

  Set<String> _chosen(List<AdminLibrary> libraries) =>
      _picked.value ?? {for (final library in libraries) library.id};

  Future<void> _invite(Set<String> chosen) async {
    _making.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GCreateInviteReq(
          (b) => b.vars
            ..libraries.replace(chosen)
            ..days = 7
            ..uses = 1,
        ),
      ),
    );
    if (!mounted) return;
    _making.value = false;
    if (data != null) {
      final origin = getIt<TokenStore>().origin.value;
      _link.value = '$origin/invite#${data.createInvite.token}';
    }
  }

  Future<void> _copy() async {
    final link = _link.value;
    if (link == null) return;
    await Clipboard.setData(ClipboardData(text: link));
    if (!mounted) return;
    _copied.value = true;
    _uncopy?.cancel();
    _uncopy = Timer(const Duration(milliseconds: 1600), () {
      if (mounted) _copied.value = false;
    });
  }

  Future<void> _setDownloads(bool allowed) async {
    final was = _downloads.value;
    _downloads.value = allowed;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetDownloadsAllowedReq((b) => b.vars.allowed = allowed),
      ),
      success: allowed ? 'Downloads allowed' : 'Downloads turned off',
    );
    if (done == null && mounted) _downloads.value = was;
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final libraries = _libraries;
      final chosen = _chosen(libraries);
      final link = _link.value;
      final downloads =
          _downloads.value ??
          widget.guide.admin.admin.data.value?.serverInfo.downloadsAllowed ??
          true;
      return StepPage(
        eyebrow: 'Who it’s for',
        title: 'Sharing',
        lead:
            'Everyone who watches gets their own account: their own history, '
            'Watchlist and recommendations, and, if you allow it, their own '
            'photos. You decide which libraries each person sees.',
        wide: true,
        children: [
          Measure(
            width: 720,
            child: SCard(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: 14,
                children: [
                  const SCardHead(
                    icon: PhosphorIconsRegular.userPlus,
                    tone: SIconTone.on,
                    title: 'Invite someone',
                    subtitle: 'A link that makes one account, good for a week',
                  ),
                  if (libraries.isNotEmpty)
                    Semantics(
                      label: 'Libraries they’ll see',
                      container: true,
                      child: Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        children: [
                          for (final library in libraries)
                            NfChip(
                              library.name,
                              size: NfChipSize.regular,
                              selected: chosen.contains(library.id),
                              onTap: link != null
                                  ? null
                                  : () => _picked.value =
                                        chosen.contains(library.id)
                                        ? ({...chosen}..remove(library.id))
                                        : {...chosen, library.id},
                            ),
                        ],
                      ),
                    )
                  else
                    const SText(
                      'Add a library first, and the invite can share it.',
                    ),
                  AnimatedSwitcher(
                    duration: NfMotion.base,
                    child: link != null
                        ? FadeUp(
                            key: const ValueKey('link'),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              spacing: 10,
                              children: [
                                Container(
                                  padding: const EdgeInsets.fromLTRB(
                                    12,
                                    6,
                                    6,
                                    6,
                                  ),
                                  decoration: BoxDecoration(
                                    color: NfColors.bg,
                                    borderRadius: BorderRadius.circular(
                                      NfRadii.m,
                                    ),
                                    border: Border.all(
                                      color: NfColors.lineStrong,
                                    ),
                                  ),
                                  child: Row(
                                    children: [
                                      Expanded(
                                        child: SelectableText(
                                          link,
                                          maxLines: 1,
                                          style: NfType.mono.copyWith(
                                            color: NfColors.text,
                                          ),
                                        ),
                                      ),
                                      const SizedBox(width: 8),
                                      NfButton(
                                        label: _copied.value
                                            ? 'Copied'
                                            : 'Copy',
                                        style: NfButtonStyle.primary,
                                        size: NfButtonSize.small,
                                        icon: Icon(
                                          _copied.value
                                              ? PhosphorIconsBold.check
                                              : PhosphorIconsRegular.copy,
                                        ),
                                        onPressed: () => unawaited(_copy()),
                                      ),
                                    ],
                                  ),
                                ),
                                const SText(
                                  'Shown once. Send it however you like; '
                                  'whoever opens it first picks their own '
                                  'name and password.',
                                ),
                              ],
                            ),
                          )
                        : Align(
                            key: const ValueKey('make'),
                            alignment: Alignment.centerLeft,
                            child: NfButton(
                              label: 'Make an invite link',
                              icon: const Icon(PhosphorIconsRegular.linkSimple),
                              busy: _making.value,
                              onPressed: chosen.isEmpty
                                  ? null
                                  : () => unawaited(_invite(chosen)),
                            ),
                          ),
                  ),
                ],
              ),
            ),
          ),
          Measure(
            width: 720,
            child: SToggle(
              title: 'Allow downloads',
              icon: PhosphorIconsRegular.downloadSimple,
              detail:
                  'People can keep copies on their phones and tablets to '
                  'watch offline, as the apps make room for. Streaming isn’t '
                  'affected either way.',
              value: downloads,
              onChanged: (value) => unawaited(_setDownloads(value)),
            ),
          ),
          const SSub(
            'Accounts can also be made by hand, and limited by ratings, '
            'bitrate and more, in Administration → Users.',
          ),
          const Learn(
            title: 'Watching away from home',
            figure: FlowDiagram(
              nodes: [
                FlowNode(
                  icon: PhosphorIconsRegular.houseLine,
                  title: 'At home',
                  detail: 'straight to the server',
                ),
                FlowNode(title: 'NoFlex', lit: true),
                FlowNode(
                  icon: PhosphorIconsRegular.globe,
                  title: 'Away',
                  detail: 'through your public address',
                ),
              ],
            ),
            children: [
              LearnText(
                'At home, the apps find the server on your network and play '
                'from it directly, at full speed.',
              ),
              LearnText(
                'Away, they reach it at its public address: usually a domain '
                'name pointed at your home, behind a reverse proxy that adds '
                'HTTPS. Set the address as **public_url** in the server’s '
                'configuration, and invite links and the apps use it.',
              ),
              LearnText(
                'Where the connection is slow, the server converts video to '
                'fit it, so watching from a hotel works the same, just a '
                'little softer.',
              ),
            ],
          ),
        ],
      );
    },
  );
}
