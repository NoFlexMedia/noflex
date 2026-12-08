// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/admin.data.gql.dart';
import '../../../graphql/queries/__generated__/set_plugin_override.req.gql.dart';
import '../../../graphql/queries/__generated__/setup_provider_ranking.data.gql.dart';
import '../../../graphql/queries/__generated__/setup_provider_ranking.req.gql.dart';
import '../../../graphql/queries/fragments/__generated__/provider_attribution_fields.data.gql.dart';
import '../../../services/graphql.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_state.dart';
import '../../../widgets/provider_logo.dart';
import '../../admin/plugin_settings.dart';
import '../setup_guide.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

typedef _Plugin = GAdminData_plugins;

/// What each group of plugins does for the server. A plugin shows once,
/// under the first of its hooks listed here.
const _roles = [
  (
    title: 'Details and artwork',
    body: 'Identify each title and bring its synopsis, cast, posters and backdrops.',
    hooks: {GHookKind.METADATA, GHookKind.IMAGE, GHookKind.RATINGS},
  ),
  (
    title: 'Subtitles',
    body: 'Find subtitles in the languages people ask for.',
    hooks: {GHookKind.SUBTITLE},
  ),
  (
    title: 'Skipping intros and credits',
    body: 'Say where intros, recaps and credits are.',
    hooks: {GHookKind.SEGMENTS},
  ),
  (
    title: 'Discover and requests',
    body: 'Show what’s outside your library, and hand requests to services that fetch it.',
    hooks: {GHookKind.DISCOVERY, GHookKind.ACQUISITION},
  ),
  (
    title: 'Search and Photos',
    body: 'Models and maps behind search, faces and places.',
    hooks: {
      GHookKind.EMBEDDER,
      GHookKind.ANALYSIS_PROVIDER,
      GHookKind.MAP_TILES,
    },
  ),
  (
    title: 'Sign-in and accounts',
    body:
        'Sign in with another service, or link accounts to sync watch history.',
    hooks: {GHookKind.AUTH, GHookKind.USER_LINK, GHookKind.EVENT_CONSUMER},
  ),
];

/// The kinds a source can be ranked for, with the ranking's alias.
const _kinds = [
  (kind: GWorkKindFilter.MOVIE, label: 'Films'),
  (kind: GWorkKindFilter.SERIES, label: 'Shows'),
  (kind: GWorkKindFilter.ALBUM, label: 'Music'),
  (kind: GWorkKindFilter.BOOK, label: 'Books'),
  (kind: GWorkKindFilter.AUDIO_BOOK, label: 'Audiobooks'),
];

/// A required setting with nothing set and no default is a key it still needs.
List<String> _missing(_Plugin plugin) => [
  for (final setting in plugin.settings)
    if (setting.required && !setting.isSet && setting.Gdefault == null)
      setting.label,
];

/// The plugins that came with the server, by what each does for it, the keys
/// any of them still need, and which source wins for each kind of title.
class SourcesStep extends StatefulWidget {
  const SourcesStep(this.guide, {super.key});
  final StepContext guide;

  @override
  State<SourcesStep> createState() => _SourcesStepState();
}

class _SourcesStepState extends State<SourcesStep> {
  final _ranking = signal<GSetupProviderRankingData?>(null);

  /// The order shown for each kind, once the server's has been read.
  final _orders = signal<Map<GWorkKindFilter, List<String>>>(const {});
  late final void Function() _stopNav;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    final setNav = widget.guide.setNav;
    _stopNav = effect(() {
      final dirty = _dirty.value;
      setNav(
        NavSpec(
          label: dirty ? 'Save order and continue' : 'Continue',
          action: dirty ? _save : null,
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
        GSetupProviderRankingReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      if (!mounted) return;
      batch(() {
        _ranking.value = data;
        _orders.value = {
          for (final table in _tablesOf(data)) table.kind: table.ids,
        };
      });
    } on Exception {
      // Without the ranking there's nothing to reorder; the plugins still show.
    }
  }

  /// Only kinds with a choice to make: two or more sources.
  static List<({GWorkKindFilter kind, String label, List<String> ids})>
  _tablesOf(GSetupProviderRankingData data) {
    final byKind = {
      GWorkKindFilter.MOVIE: [for (final row in data.movies) row.pluginId],
      GWorkKindFilter.SERIES: [for (final row in data.series) row.pluginId],
      GWorkKindFilter.ALBUM: [for (final row in data.albums) row.pluginId],
      GWorkKindFilter.BOOK: [for (final row in data.books) row.pluginId],
      GWorkKindFilter.AUDIO_BOOK: [
        for (final row in data.audiobooks) row.pluginId,
      ],
    };
    return [
      for (final kind in _kinds)
        if ((byKind[kind.kind]?.length ?? 0) > 1)
          (kind: kind.kind, label: kind.label, ids: byKind[kind.kind]!),
    ];
  }

  late final _dirty = computed(() {
    final data = _ranking.value;
    if (data == null) return false;
    final orders = _orders.value;
    return _tablesOf(data).any(
      (table) => table.ids.join() != (orders[table.kind] ?? const []).join(),
    );
  });

  void _move(GWorkKindFilter kind, int index, int by) {
    final list = [...?_orders.value[kind]];
    final id = list.removeAt(index);
    list.insert(index + by, id);
    _orders.value = {..._orders.value, kind: list};
  }

  /// Higher wins; spaced so a later hand edit can slot one in between.
  Future<bool> _save() async {
    final data = _ranking.value;
    if (data == null) return false;
    for (final table in _tablesOf(data)) {
      final order = _orders.value[table.kind] ?? table.ids;
      if (table.ids.join() == order.join()) continue;
      for (final (index, plugin) in order.indexed) {
        final done = await getIt<ToastService>().attempt(
          () => getIt<GraphqlService>().run(
            GSetPluginOverrideReq(
              (b) => b.vars
                ..plugin = plugin
                ..hook = GHookKind.METADATA
                ..kind = table.kind
                ..priority = (order.length - index) * 100,
            ),
          ),
        );
        if (done == null) return true;
      }
    }
    await _load();
    return false;
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final admin = widget.guide.admin.admin;
      final data = admin.data.value;
      final plugins = data?.plugins.toList() ?? const <_Plugin>[];
      final List<GProviderAttributionFields> attributions =
          data?.providerAttributions.toList() ?? const [];
      final credits = {
        for (final credit in attributions) credit.provider: credit,
      };
      final List<Widget> body;
      if (data == null) {
        body = [
          admin.error.value != null
              ? NfState.error(
                  title: 'Couldn’t read the plugins',
                  message: admin.error.value.toString(),
                  retry: admin.refetch,
                )
              : SGrid(
                  children: [
                    for (var i = 0; i < 4; i++)
                      const NfSkeleton(height: 110, radius: NfRadii.l),
                  ],
                ),
        ];
      } else if (plugins.isEmpty) {
        body = [
          const NfState(
            icon: PhosphorIconsRegular.plug,
            title: 'No plugins loaded',
            message:
                'Without one, titles keep the names of their files. Put .wasm '
                'plugins in the server’s plugin folder and they load on their '
                'own.',
          ),
        ];
      } else {
        final needing = plugins.where((plugin) => _missing(plugin).isNotEmpty);
        body = [
          if (needing.isNotEmpty)
            SNote(
              '${needing.length == 1 ? '${needing.first.displayName} needs' : '${needing.length} plugins need'} '
              'a key before ${needing.length == 1 ? 'it does' : 'they do'} '
              'anything. It’s free from the service, and stays on this server.',
              icon: PhosphorIconsRegular.key,
              warn: true,
            ),
          for (final group in _groups(plugins))
            SSection(
              title: group.title,
              body: group.body,
              child: SGrid(
                minWidth: 280,
                gap: 10,
                stagger: true,
                children: [
                  for (final plugin in group.plugins)
                    _PluginCard(
                      plugin: plugin,
                      credit: credits[plugin.id],
                      onSettings: () => unawaited(
                        openPluginSettings(widget.guide.admin, plugin),
                      ),
                    ),
                ],
              ),
            ),
          if (_ranking.value case final ranking?
              when _tablesOf(ranking).isNotEmpty)
            SSection(
              title: 'Which source wins',
              body:
                  'When more than one plugin knows a title, the one on top '
                  'supplies its details, and the next is asked only if it '
                  'doesn’t know it. Libraries can still name their own order.',
              child: SGrid(
                minWidth: 300,
                children: [
                  for (final table in _tablesOf(ranking))
                    _OrderCard(
                      label: table.label,
                      ids: _orders.value[table.kind] ?? table.ids,
                      nameOf: (id) =>
                          plugins
                              .where((plugin) => plugin.id == id)
                              .firstOrNull
                              ?.displayName ??
                          id,
                      credits: credits,
                      onMove: (index, by) => _move(table.kind, index, by),
                    ),
                ],
              ),
            ),
        ];
      }
      return StepPage(
        eyebrow: 'Before your media arrives',
        title: 'Where details come from',
        lead:
            'NoFlex identifies a title from its file and folder names, then '
            'asks plugins for everything else: posters, synopses, cast, '
            'subtitles. These came with the server. Most work as they are; a '
            'few need a free key from the service they ask.',
        wide: true,
        children: [
          ...body,
          const Learn(
            title: 'How a title gets its details',
            figure: FlowDiagram(
              nodes: [
                FlowNode(
                  icon: PhosphorIconsRegular.fileVideo,
                  title: 'The file',
                  detail: 'Dune (2021).mkv',
                ),
                FlowNode(
                  icon: PhosphorIconsRegular.magnifyingGlass,
                  title: 'Matched',
                  detail: 'by name and year',
                  lit: true,
                ),
                FlowNode(
                  icon: PhosphorIconsRegular.sparkle,
                  title: 'Filled in',
                  detail: 'poster, cast, story',
                ),
              ],
            ),
            children: [
              LearnText(
                'A scan reads each file’s name, its folder and what’s inside '
                'it (length, tracks, any IDs it carries). From that it asks '
                'the first source for a match, and fills the title in from it.',
              ),
              LearnText(
                '**Names help most.** “Film Name (Year)” for films and “Show '
                'Name/Season 01/S01E01” for episodes match almost every time. '
                'A title that matches wrongly can be fixed from its page with '
                'Identify.',
              ),
              LearnText(
                'Plugins run in a sandbox on this server and reach only the '
                'services they name. Nothing about your library is shared '
                'beyond what a match needs: a title and a year.',
              ),
            ],
          ),
        ],
      );
    },
  );

  static List<({String title, String body, List<_Plugin> plugins})> _groups(
    List<_Plugin> plugins,
  ) {
    final placed = <String>{};
    final out = <({String title, String body, List<_Plugin> plugins})>[];
    for (final role in _roles) {
      final members = [
        for (final plugin in plugins)
          if (!placed.contains(plugin.id) &&
              plugin.hooks.any(role.hooks.contains))
            plugin,
      ];
      placed.addAll(members.map((plugin) => plugin.id));
      if (members.isNotEmpty) {
        out.add((title: role.title, body: role.body, plugins: members));
      }
    }
    final rest = [
      for (final plugin in plugins)
        if (!placed.contains(plugin.id)) plugin,
    ];
    if (rest.isNotEmpty) {
      out.add((
        title: 'Everything else',
        body: 'Automation and other extras.',
        plugins: rest,
      ));
    }
    return out;
  }
}

/// A provider's logo on its tile, or a plain plug.
class LogoGlyph extends StatelessWidget {
  const LogoGlyph({
    super.key,
    this.credit,
    this.fallback = PhosphorIconsRegular.plug,
  });
  final GProviderAttributionFields? credit;
  final IconData fallback;

  @override
  Widget build(BuildContext context) {
    final credit = this.credit;
    if (credit?.logoUrl == null) return SIcon(fallback);
    return Container(
      height: 40,
      constraints: const BoxConstraints(minWidth: 40, maxWidth: 96),
      padding: const EdgeInsets.symmetric(horizontal: 8),
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: NfColors.logoMid,
        borderRadius: BorderRadius.circular(12),
      ),
      child: ProviderLogo(credit: credit!, height: 20),
    );
  }
}

class _PluginCard extends StatelessWidget {
  const _PluginCard({
    required this.plugin,
    required this.credit,
    required this.onSettings,
  });

  final _Plugin plugin;
  final GProviderAttributionFields? credit;
  final VoidCallback onSettings;

  @override
  Widget build(BuildContext context) {
    final needs = _missing(plugin);
    final author = plugin.author;
    final Widget status;
    if (needs.isNotEmpty) {
      status = SStatus(
        'Needs ${needs.join(', ')}',
        tone: SStatusTone.warn,
        icon: PhosphorIconsRegular.key,
      );
    } else if (plugin.connectionSchema != null && plugin.connections.isEmpty) {
      status = const SStatus('Connected on Discover and requests');
    } else {
      status = const SStatus('Ready', tone: SStatusTone.ok);
    }
    return SCard(
      tone: needs.isNotEmpty ? STone.attention : STone.none,
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        spacing: 12,
        children: [
          SCardHead(
            glyph: LogoGlyph(credit: credit),
            title: plugin.displayName,
            subtitle: 'v${plugin.version}${author == null ? '' : ' · $author'}',
          ),
          Row(
            children: [
              Expanded(child: status),
              if (plugin.settings.isNotEmpty) ...[
                const SizedBox(width: 8),
                NfButton(
                  label: needs.isNotEmpty ? 'Add key' : 'Settings',
                  size: NfButtonSize.small,
                  style: needs.isNotEmpty
                      ? NfButtonStyle.primary
                      : NfButtonStyle.ghost,
                  icon: const Icon(PhosphorIconsRegular.gearSix),
                  onPressed: onSettings,
                ),
              ],
            ],
          ),
        ],
      ),
    );
  }
}

/// One kind's sources, best first, each moved with its arrows and sliding to
/// its new place.
class _OrderCard extends StatelessWidget {
  const _OrderCard({
    required this.label,
    required this.ids,
    required this.nameOf,
    required this.credits,
    required this.onMove,
  });

  final String label;
  final List<String> ids;
  final String Function(String id) nameOf;
  final Map<String, GProviderAttributionFields> credits;
  final void Function(int index, int by) onMove;

  static const _row = 44.0;
  static const _gap = 6.0;

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    // Stable order, so each row keeps its element while it slides.
    final sorted = [...ids]..sort();
    return SCard(
      padding: const EdgeInsets.all(14),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 10,
        children: [
          Text(label.toUpperCase(), style: NfType.eyebrow),
          SizedBox(
            height: ids.length * (_row + _gap) - _gap,
            child: Stack(
              children: [
                for (final id in sorted)
                  AnimatedPositioned(
                    key: ValueKey(id),
                    duration: still
                        ? Duration.zero
                        : const Duration(milliseconds: 320),
                    curve: NfMotion.easeOut,
                    left: 0,
                    right: 0,
                    top: ids.indexOf(id) * (_row + _gap),
                    height: _row,
                    child: _entry(id, ids.indexOf(id)),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _entry(String id, int index) {
    final credit = credits[id];
    final name = nameOf(id);
    return Container(
      padding: const EdgeInsets.only(left: 10, right: 4),
      decoration: BoxDecoration(
        color: NfColors.surface2,
        borderRadius: BorderRadius.circular(NfRadii.s),
      ),
      child: Row(
        children: [
          SizedBox(
            width: 18,
            child: Text(
              '${index + 1}',
              style: nfText(
                12.5,
                weight: 650,
                color: NfColors.text3,
                features: NfType.tabular,
              ),
            ),
          ),
          if (credit?.logoUrl != null) ...[
            ProviderLogo(credit: credit!, height: 16),
            const SizedBox(width: 8),
          ],
          // A long name gives way before the badge does.
          Expanded(
            child: Row(
              children: [
                Flexible(
                  child: Text(
                    name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: nfText(14, weight: 600),
                  ),
                ),
                if (index == 0) ...[
                  const SizedBox(width: 8),
                  const NfChip('First', tone: ChipTone.progress),
                ],
              ],
            ),
          ),
          NfIconButton(
            icon: PhosphorIconsRegular.arrowUp,
            label: 'Move $name up',
            size: 34,
            iconSize: 14,
            onPressed: index == 0 ? null : () => onMove(index, -1),
          ),
          NfIconButton(
            icon: PhosphorIconsRegular.arrowDown,
            label: 'Move $name down',
            size: 34,
            iconSize: 14,
            onPressed: index == ids.length - 1 ? null : () => onMove(index, 1),
          ),
        ],
      ),
    );
  }
}
