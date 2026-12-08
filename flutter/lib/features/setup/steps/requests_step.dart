// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/admin.data.gql.dart';
import '../../../graphql/queries/__generated__/request_settings.data.gql.dart';
import '../../../graphql/queries/__generated__/request_settings.req.gql.dart';
import '../../../graphql/queries/__generated__/set_request_settings.req.gql.dart';
import '../../../graphql/queries/fragments/__generated__/provider_attribution_fields.data.gql.dart';
import '../../../services/graphql.dart';
import '../../../services/toast_service.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_choices.dart';
import '../../../widgets/nf_state.dart';
import '../../admin/plugin_settings.dart';
import '../../discover/requests.dart';
import '../setup_guide.dart';
import '../setup_widgets.dart';
import '../step_context.dart';
import 'sources_step.dart';

typedef _Settings = GRequestSettingsData_requestSettings;

enum _Reach { library, browse, request }

enum _Approval { review, auto }

_Reach _reachOf(_Settings settings) => settings.requestsEnabled
    ? _Reach.request
    : settings.discoveryEnabled
    ? _Reach.browse
    : _Reach.library;

bool _autoOf(_Settings settings) =>
    settings.defaults.autoApproveMovies && settings.defaults.autoApproveSeries;

/// Whether people see titles outside the library and may ask for them, and the
/// services that fetch what's asked for.
class RequestsStep extends StatefulWidget {
  const RequestsStep(this.guide, {super.key});
  final StepContext guide;

  @override
  State<RequestsStep> createState() => _RequestsStepState();
}

class _RequestsStepState extends State<RequestsStep> {
  final _loaded = signal<_Settings?>(null);
  final _error = signal<String?>(null);
  final _reach = signal(_Reach.library);
  final _approval = signal(_Approval.review);
  late final void Function() _stopNav;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    final setNav = widget.guide.setNav;
    _stopNav = effect(() {
      final changed = _changed.value;
      setNav(
        NavSpec(
          label: changed ? 'Save and continue' : 'Continue',
          action: changed ? _save : null,
        ),
      );
    });
  }

  @override
  void dispose() {
    _stopNav();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GRequestSettingsReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      if (!mounted) return;
      final settings = data.requestSettings;
      batch(() {
        _loaded.value = settings;
        _reach.value = _reachOf(settings);
        _approval.value = _autoOf(settings) ? _Approval.auto : _Approval.review;
      });
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  late final _changed = computed(() {
    final loaded = _loaded.value;
    if (loaded == null) return false;
    final reach = _reach.value;
    return reach != _reachOf(loaded) ||
        (reach == _Reach.request &&
            (_approval.value == _Approval.auto) != _autoOf(loaded));
  });

  /// The same mutation as Administration → Requests, with everything this
  /// step doesn't ask about kept as it was.
  Future<bool> _save() async {
    final loaded = _loaded.value;
    if (loaded == null) return false;
    final reach = _reach.value;
    final auto = _approval.value == _Approval.auto;
    final d = loaded.defaults;
    final saved = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetRequestSettingsReq(
          (b) => b.vars.input
            ..discoveryEnabled = reach != _Reach.library
            ..discoveryRegion = loaded.discoveryRegion
            ..requestsEnabled = reach == _Reach.request
            ..mirrorUpstream = loaded.mirrorUpstream
            ..defaults.discover = d.discover
            ..defaults.requestMovies = d.requestMovies
            ..defaults.requestSeries = d.requestSeries
            ..defaults.requestUhd = d.requestUhd
            ..defaults.autoApproveMovies = auto
            ..defaults.autoApproveSeries = auto
            ..defaults.autoApproveUhd = d.autoApproveUhd
            ..defaults.advanced = d.advanced
            ..defaults.autoRequestWatchlist = d.autoRequestWatchlist
            ..defaults.reportProblems = d.reportProblems
            ..defaults.unlimited = d.unlimited
            ..defaults.movieQuota = d.movieQuota
            ..defaults.seriesQuota = d.seriesQuota
            ..defaults.quotaDays = d.quotaDays,
        ),
      ),
      success: 'Discover and requests saved',
    );
    if (saved == null) return true;
    unawaited(getIt<RequestsService>().loadDiscovery());
    return false;
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final admin = widget.guide.admin;
      final data = admin.admin.data.value;
      // Services that take requests and are set up by connecting to them.
      final services = [
        for (final plugin
            in data?.plugins.toList() ?? const <GAdminData_plugins>[])
          if (plugin.hooks.contains(GHookKind.ACQUISITION) &&
              plugin.connectionSchema != null)
            plugin,
      ];
      final List<GProviderAttributionFields> attributions =
          data?.providerAttributions.toList() ?? const [];
      final credits = {
        for (final credit in attributions) credit.provider: credit,
      };
      final loaded = _loaded.value;
      final reach = _reach.value;
      final List<Widget> body;
      if (_error.value case final error?) {
        body = [SNote(error, warn: true)];
      } else if (loaded == null) {
        body = [const NfSkeleton(height: 160)];
      } else {
        body = [
          NfChoices<_Reach>(
            label: 'What people see outside the library',
            value: reach,
            onChanged: (value) => _reach.value = value,
            items: [
              const NfChoice(
                value: _Reach.library,
                title: 'Just the library',
                body:
                    'Nothing outside what you have. Nothing is asked of any '
                    'outside service.',
                icon: PhosphorIconsRegular.books,
              ),
              const NfChoice(
                value: _Reach.browse,
                title: 'Browse what’s out there',
                body:
                    'A Discover page of titles you don’t have, without asking '
                    'for them.',
                icon: PhosphorIconsRegular.compass,
              ),
              NfChoice(
                value: _Reach.request,
                title: 'Browse and request',
                body:
                    'People can ask for what they find, and you decide what’s '
                    'fetched.',
                icon: PhosphorIconsRegular.handPointing,
                note: services.isNotEmpty ? 'Recommended' : null,
              ),
            ],
          ),
          if (reach == _Reach.request)
            SSection(
              title: 'Approving requests',
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: 12,
                children: [
                  NfChoices<_Approval>(
                    label: 'Approving requests',
                    columns: 2,
                    value: _approval.value,
                    onChanged: (value) => _approval.value = value,
                    items: const [
                      NfChoice(
                        value: _Approval.review,
                        title: 'I approve each one',
                        body:
                            'Requests wait in Administration → Requests, and '
                            'people see where theirs stands.',
                        icon: PhosphorIconsRegular.stamp,
                      ),
                      NfChoice(
                        value: _Approval.auto,
                        title: 'Straight through',
                        body:
                            'Films and series go to the service as soon as '
                            'they’re asked for. 4K still waits for you.',
                        icon: PhosphorIconsRegular.lightning,
                      ),
                    ],
                  ),
                  const SSub(
                    'This is the default for everyone; you can give one '
                    'person more or less from their menu in Users, with '
                    'limits per week.',
                  ),
                ],
              ),
            ),
          if (reach != _Reach.library)
            SSection(
              title: 'Services that fetch',
              body: services.isEmpty
                  ? null
                  : 'Connect the services that find and download what’s '
                        'asked for, such as Radarr for films and Sonarr for '
                        'series. Each needs its address and API key, from its '
                        'Settings → General.',
              child: services.isEmpty
                  ? const SNote(
                      'No plugin here fetches media. Discover still works, '
                      'and requests wait in Administration → Requests for you '
                      'to act on by hand.',
                    )
                  : SGrid(
                      minWidth: 300,
                      gap: 10,
                      stagger: true,
                      children: [
                        for (final plugin in services)
                          SCard(
                            tone: plugin.connections.isNotEmpty
                                ? STone.good
                                : STone.none,
                            padding: const EdgeInsets.all(16),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              mainAxisAlignment: MainAxisAlignment.spaceBetween,
                              spacing: 12,
                              children: [
                                SCardHead(
                                  glyph: LogoGlyph(
                                    credit: credits[plugin.id],
                                    fallback:
                                        PhosphorIconsRegular.downloadSimple,
                                  ),
                                  title: plugin.displayName,
                                  subtitle:
                                      plugin.connectionSchema!.description ??
                                      'Connect a ${plugin.connectionSchema!.label.toLowerCase()}',
                                ),
                                Row(
                                  children: [
                                    Expanded(
                                      child: plugin.connections.isNotEmpty
                                          ? SStatus(
                                              plugin.connections
                                                  .map((c) => c.name)
                                                  .join(', '),
                                              tone: SStatusTone.ok,
                                            )
                                          : const SStatus(
                                              'Not connected',
                                              icon: PhosphorIconsRegular.plugs,
                                            ),
                                    ),
                                    const SizedBox(width: 8),
                                    NfButton(
                                      label: plugin.connections.isNotEmpty
                                          ? 'Manage'
                                          : 'Connect',
                                      size: NfButtonSize.small,
                                      style: plugin.connections.isNotEmpty
                                          ? NfButtonStyle.ghost
                                          : NfButtonStyle.primary,
                                      icon: const Icon(
                                        PhosphorIconsRegular.plugsConnected,
                                      ),
                                      onPressed: () => unawaited(
                                        openPluginConnections(admin, plugin.id),
                                      ),
                                    ),
                                  ],
                                ),
                              ],
                            ),
                          ),
                      ],
                    ),
            ),
        ];
      }
      return StepPage(
        eyebrow: 'Beyond your library',
        title: 'Discover and requests',
        lead:
            'NoFlex can show what’s out there (new releases, what’s in '
            'cinemas, what a cast member did next) and let people ask for it. '
            'With a download service connected, an approved request arrives '
            'in the library on its own.',
        wide: true,
        children: [
          ...body,
          const Learn(
            title: 'What happens to a request',
            figure: FlowDiagram(
              nodes: [
                FlowNode(
                  icon: PhosphorIconsRegular.handPointing,
                  title: 'Asked for',
                  detail: 'from Discover',
                ),
                FlowNode(
                  icon: PhosphorIconsRegular.stamp,
                  title: 'Approved',
                  detail: 'by you, or at once',
                ),
                FlowNode(
                  icon: PhosphorIconsRegular.downloadSimple,
                  title: 'Fetched',
                  detail: 'by the service',
                  lit: true,
                ),
                FlowNode(
                  icon: PhosphorIconsRegular.books,
                  title: 'In the library',
                  detail: 'found by the scan',
                ),
              ],
            ),
            children: [
              LearnText(
                'Each request is followed from start to end, and the person '
                'who asked sees where it stands: approved, searching, '
                'downloading, then **available**, with a notification when it '
                'lands.',
              ),
              LearnText(
                'With several services (a 4K Radarr beside the usual one, '
                'say), **routes** in Administration → Requests decide which '
                'takes what. With one per kind, there’s nothing to set.',
              ),
              LearnText(
                '**Discover asks an outside service** what’s out there, which '
                'means what people browse reaches it. That’s why it’s off '
                'until you turn it on.',
              ),
            ],
          ),
        ],
      );
    },
  );
}
