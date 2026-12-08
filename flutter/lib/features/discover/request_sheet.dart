// SPDX-License-Identifier: AGPL-3.0-only
//
// Asking for a film or series: its quality where 4K may be asked for, which
// seasons, a note for whoever approves it, and, for a viewer allowed to,
// which service and how it fetches, as the service describes its options. An
// administrator can ask for someone else. The web's `RequestDialog`.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/discover_title.data.gql.dart';
import '../../graphql/queries/__generated__/discover_title.req.gql.dart';
import '../../graphql/queries/__generated__/request_choices.req.gql.dart';
import '../../graphql/queries/__generated__/request_for_users.data.gql.dart';
import '../../graphql/queries/__generated__/request_for_users.req.gql.dart';
import '../../graphql/queries/__generated__/request_media.req.gql.dart';
import '../../graphql/queries/__generated__/request_policy.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/acquisition_connection_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/request_policy_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/artwork.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../admin/acquisition_options.dart';
import '../admin/admin_widgets.dart';
import 'requests.dart';
import 'season_picker.dart';

typedef _Connection = GAcquisitionConnectionFields;
typedef _User = GRequestForUsersData_users;

/// Whom a request is for, as `requestMedia` takes it: null for the caller,
/// which is all anyone but an administrator can ask for.
String? forUserInput(String? chosen, {required bool admin}) =>
    admin && chosen != null && chosen.isNotEmpty ? chosen : null;

class RequestSheet extends StatefulWidget {
  const RequestSheet({super.key, required this.item, this.seasons});

  final Discovered item;

  /// Seasons the page picked to start with; null for all of them.
  final List<int>? seasons;

  @override
  State<RequestSheet> createState() => _RequestSheetState();
}

class _RequestSheetState extends State<RequestSheet> {
  final _comment = TextEditingController();
  final _policy = signal<GRequestPolicyFields?>(null);
  final _seasons = signal<List<SeasonChoice>>(const []);
  final _anime = signal(false);
  final _error = signal<String?>(null);

  /// Connections that could take it at each quality, each offering only
  /// what applies to that quality.
  final _standard = signal<List<_Connection>>(const []);
  final _uhdOptions = signal<List<_Connection>>(const []);
  final _quality = signal(GRequestQuality.STANDARD);
  late final _all = signal(widget.seasons?.isEmpty ?? true);
  late final _picked = signal<List<int>>(widget.seasons ?? const []);
  final _future = signal(true);
  final _advanced = signal(false);
  final _connection = signal<String?>(null);
  final _values = signal<OptionValues>(const {});
  final _saving = signal(false);
  final _users = signal<List<_User>>(const []);
  final _forUser = signal<String?>(null);
  final _admin = getIt<SessionService>().viewer.peek()?.isAdmin ?? false;

  Discovered get _item => widget.item;

  late final _listed = computed(() => listedSeasons(_seasons.value));
  late final _uhd = computed(
    () =>
        (getIt<RequestsService>().status.value?.canRequestUhd ?? false) &&
        (_policy.value?.requestUhd ?? false),
  );
  late final _offered = computed(
    () => _quality.value == GRequestQuality.UHD
        ? _uhdOptions.value
        : _standard.value,
  );
  late final _chosen = computed(
    () => _offered.value
        .where((c) => '${c.pluginId}/${c.connectionId}' == _connection.value)
        .firstOrNull,
  );
  OptionScope get _scope =>
      (kinds: [_item.kind], uhd: _quality.value == GRequestQuality.UHD);
  late final _for = computed(
    () => _users.value.where((u) => u.id == _forUser.value).firstOrNull,
  );
  late final _ready = computed(
    () =>
        _policy.value != null &&
        _error.value == null &&
        (!_item.isSeries || _all.value || _picked.value.isNotEmpty),
  );

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _comment.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    final graphql = getIt<GraphqlService>();
    try {
      final (policy, title) = await (
        graphql.run(
          GRequestPolicyReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
        ),
        _item.isSeries && _item.externalIds.isNotEmpty
            ? graphql.run(
                // Not the page's own request, which Ferry would take as
                // the same one: the page has it cached already.
                GDiscoverTitleReq(
                  (b) => b
                    ..fetchPolicy = FetchPolicy.CacheFirst
                    ..vars.kind = GWorkKind.SERIES
                    ..vars.ids = idInputs(_item.externalIds),
                ),
              )
            : Future<GDiscoverTitleData?>.value(),
      ).wait;
      if (!mounted) return;
      batch(() {
        _policy.value = policy.requestPolicy;
        _seasons.value = [
          ...?title?.discoverTitle.seasons.map(SeasonChoice.of),
        ];
        _anime.value = title?.discoverTitle.anime ?? false;
      });
      if (policy.requestPolicy.advanced) unawaited(_loadOptions());
      if (_admin) unawaited(_loadUsers());
    } on ParallelWaitError<dynamic, dynamic> catch (failure) {
      if (mounted) _error.value = '${failure.errors}';
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  /// What each connection that could take it offers, for those allowed to
  /// choose. Without them it goes where the routes decide.
  Future<void> _loadOptions() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GRequestChoicesReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.kind = _item.kind,
        ),
      );
      if (!mounted) return;
      batch(() {
        _standard.value = data.standard.toList();
        _uhdOptions.value = data.uhd.toList();
      });
    } on Exception {
      // Advanced options are a nicety; the request goes as the routes decide.
    }
  }

  /// Everyone an administrator can ask for besides themselves. Guests can't
  /// have requests.
  Future<void> _loadUsers() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GRequestForUsersReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      final self = getIt<SessionService>().viewer.peek()?.id;
      if (!mounted) return;
      _users.value = [
        for (final user in data.users)
          if (user.role != GUserRole.GUEST && user.id != self) user,
      ];
    } on Exception {
      // Without the list, an administrator can still ask for themselves.
    }
  }

  Future<void> _submit() async {
    if (!_ready.value) return;
    final requests = getIt<RequestsService>();
    final series = _item.isSeries;
    final chosen = _chosen.value;
    final advanced = (_policy.value?.advanced ?? false) && chosen != null;
    final comment = _comment.text.trim();
    final forUser = _for.value;
    _saving.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GRequestMediaReq((b) {
          final input = b.vars.input
            ..kind = _item.kind
            ..externalIds = idInputs(_item.externalIds)
            ..title = _item.title
            ..year = _item.year
            ..quality = _uhd.value ? _quality.value : GRequestQuality.STANDARD
            ..seasons = ListBuilder(
              series && !_all.value ? _picked.value : const <int>[],
            )
            ..monitorFuture = series && _future.value
            ..comment = comment.isEmpty ? null : comment
            ..posterUrl = _item.posterUrl
            ..anime = _anime.value
            ..language = _item.originalLanguage
            ..forUser = forUserInput(forUser?.id, admin: _admin);
          if (advanced) input.options.Gvalues = optionInputs(_values.value);
        }),
      ),
    );
    if (!mounted) return;
    _saving.value = false;
    if (data == null) return;
    final made = data.requestMedia;
    requests.note(made.request);
    Navigator.of(context).pop();
    final toasts = getIt<ToastService>();
    if (forUser != null) {
      toasts.show(
        made.joined
            ? '${forUser.name} joined the request for ${_item.title}'
            : 'Requested ${_item.title} for ${forUser.name}',
        kind: ToastKind.success,
      );
    } else if (made.joined) {
      toasts.show(
        'Already requested — we’ll let you know too',
        kind: ToastKind.success,
      );
    } else if (made.request.status == GRequestStatus.PENDING) {
      toasts.show(
        'Requested ${_item.title}. An administrator approves it first.',
        kind: ToastKind.success,
      );
    } else {
      toasts.show('Requested ${_item.title}', kind: ToastKind.success);
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final series = _item.isSeries;
      final picked = _picked.value.length;
      return AdminSheet(
        title: 'Request ${_item.title}',
        footer: [
          NfButton(
            label: 'Cancel',
            style: NfButtonStyle.ghost,
            onPressed: () => Navigator.of(context).pop(),
          ),
          NfButton(
            label: series && _policy.value != null && !_all.value && picked > 0
                ? 'Request $picked ${picked == 1 ? 'season' : 'seasons'}'
                : 'Request',
            style: NfButtonStyle.primary,
            busy: _saving.value,
            onPressed: _ready.value ? () => unawaited(_submit()) : null,
          ),
        ],
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _What(item: _item, policy: _policy.value, quality: _quality.value),
            const SizedBox(height: 18),
            ..._body(series),
          ],
        ),
      );
    },
  );

  List<Widget> _body(bool series) {
    if (_error.value case final error?) {
      return [Notice(error)];
    }
    if (_policy.value == null) {
      return [
        const NfSkeleton(width: 180, height: 34, radius: NfRadii.pill),
        if (series)
          for (var i = 0; i < 3; i++) ...[
            const SizedBox(height: 10),
            const NfSkeleton(height: 22, radius: NfRadii.xs),
          ],
      ];
    }
    return [
      if (_uhd.value) ...[
        Text('Quality', style: nfText(13, weight: 600, color: NfColors.text2)),
        const SizedBox(height: 8),
        AdminSegments<GRequestQuality>(
          items: const [
            (GRequestQuality.STANDARD, 'Standard'),
            (GRequestQuality.UHD, '4K'),
          ],
          value: _quality.value,
          onChanged: _setQuality,
        ),
        const SizedBox(height: 18),
      ],
      if (series) ...[_seasonPicker(), const SizedBox(height: 14)],
      NfField(
        controller: _comment,
        label: 'Note for the administrator',
        hint: 'Optional',
        maxLines: 2,
        textCapitalization: TextCapitalization.sentences,
      ),
      if (_choosesService || _users.value.isNotEmpty) ...[
        const SizedBox(height: 14),
        _advancedOptions(),
      ],
    ];
  }

  Widget _seasonPicker() => SeasonPicker(
    seasons: _listed.value,
    all: _all.value,
    picked: _picked.value,
    future: _future.value,
    onSeasons: (all, picked) => batch(() {
      _all.value = all;
      _picked.value = picked;
    }),
    onFuture: (value) => _future.value = value,
  );

  bool get _choosesService =>
      (_policy.value?.advanced ?? false) && _offered.value.isNotEmpty;

  /// What a connection offers differs by quality, so a choice that isn't
  /// offered at the new one goes back to its default.
  void _setQuality(GRequestQuality quality) => batch(() {
    _quality.value = quality;
    final connection = _chosen.value;
    if (connection == null) {
      _connection.value = null;
      _values.value = const {};
    } else {
      _values.value = settleOptions(
        connection.options.toList(),
        _values.value,
        _scope,
      );
    }
  });

  Widget _advancedOptions() {
    final open = _advanced.value;
    final users = _users.value;
    final forUser = _for.value;
    final connection = _chosen.value;
    const fallback = '';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        InkWell(
          borderRadius: BorderRadius.circular(NfRadii.xs),
          onTap: () => _advanced.value = !open,
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 6),
            child: Row(
              children: [
                AnimatedRotation(
                  turns: open ? 0.25 : 0,
                  duration: MediaQuery.disableAnimationsOf(context)
                      ? Duration.zero
                      : NfMotion.base,
                  curve: NfMotion.easeOut,
                  child: const Icon(
                    PhosphorIconsRegular.caretRight,
                    size: 14,
                    color: NfColors.text2,
                  ),
                ),
                const SizedBox(width: 6),
                Text(
                  'Advanced',
                  style: nfText(13.5, weight: 600, color: NfColors.text2),
                ),
              ],
            ),
          ),
        ),
        if (open && users.isNotEmpty) ...[
          const SizedBox(height: 8),
          AdminSelect<String>(
            label: 'Request for',
            options: [
              const NfOption(fallback, 'Me'),
              for (final user in users)
                NfOption(
                  user.id,
                  user.name,
                  detail: user.username != user.name ? user.username : null,
                ),
            ],
            value: forUser?.id ?? fallback,
            onChanged: (value) => _forUser.value = value.isEmpty ? null : value,
          ),
          if (forUser != null) ...[
            const SizedBox(height: 6),
            Text(
              'It’s ${forUser.name}’s request: they follow it and hear what '
              'happens to it. It doesn’t count toward their quota.',
              style: NfType.small,
            ),
          ],
        ],
        if (open && _choosesService) ...[
          SizedBox(height: users.isNotEmpty ? 12 : 8),
          AdminSelect<String>(
            label: 'Service',
            options: [
              const NfOption(fallback, 'As the routes decide'),
              for (final c in _offered.value)
                NfOption(
                  '${c.pluginId}/${c.connectionId}',
                  c.name,
                  detail: offers4K(c) ? '4K' : null,
                ),
            ],
            value: _connection.value ?? fallback,
            onChanged: (value) => batch(() {
              _connection.value = value.isEmpty ? null : value;
              _values.value = const {};
            }),
          ),
          if (connection != null && connection.options.isNotEmpty) ...[
            const SizedBox(height: 12),
            AcquisitionOptionsForm(
              fields: connection.options.toList(),
              values: _values.value,
              scope: _scope,
              onChanged: (values) => _values.value = values,
            ),
          ],
        ],
      ],
    );
  }
}

/// The title being asked for, and what asking for it means for this viewer.
class _What extends StatelessWidget {
  const _What({
    required this.item,
    required this.policy,
    required this.quality,
  });

  final Discovered item;
  final GRequestPolicyFields? policy;
  final GRequestQuality quality;

  @override
  Widget build(BuildContext context) {
    final policy = this.policy;
    final series = item.isSeries;
    String? note;
    if (policy != null) {
      final approves = quality == GRequestQuality.UHD
          ? policy.autoApproveUhd
          : series
          ? policy.autoApproveSeries
          : policy.autoApproveMovies;
      final quota = policy.unlimited
          ? null
          : series
          ? policy.seriesQuota
          : policy.movieQuota;
      final days = policy.quotaDays;
      note = [
        approves
            ? 'It’s fetched without waiting for approval.'
            : 'An administrator approves it before it’s fetched.',
        if (quota != null)
          'You can request $quota '
              '${series
                  ? 'series'
                  : quota == 1
                  ? 'film'
                  : 'films'} every '
              '$days ${days == 1 ? 'day' : 'days'}.',
      ].join(' ');
    }
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(
          width: 64,
          child: AspectRatio(
            aspectRatio: 2 / 3,
            child: Artwork(work: item.art, radius: NfRadii.s),
          ),
        ),
        const SizedBox(width: 14),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(item.title, style: nfText(16, weight: 650)),
              const SizedBox(height: 2),
              Text(
                [
                  if (item.year != null) '${item.year}',
                  series ? 'Series' : 'Film',
                ].join(' · '),
                style: NfType.caption,
              ),
              if (note != null) ...[
                const SizedBox(height: 6),
                Text(note, style: NfType.small),
              ],
            ],
          ),
        ),
      ],
    );
  }
}
