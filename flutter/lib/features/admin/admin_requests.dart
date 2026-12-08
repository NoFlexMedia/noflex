// SPDX-License-Identifier: AGPL-3.0-only
//
// Administration → Requests: what waits for a decision, every request, the
// routes requests take to the services, and how discovery and requests are
// set up. What one user may request is under Users, from their menu.

import 'dart:async';
import 'dart:convert';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/acquisition_connections.req.gql.dart';
import '../../graphql/queries/__generated__/acquisition_routes.req.gql.dart';
import '../../graphql/queries/__generated__/admin_requests.req.gql.dart';
import '../../graphql/queries/__generated__/cancel_media_request.req.gql.dart';
import '../../graphql/queries/__generated__/reject_media_request.req.gql.dart';
import '../../graphql/queries/__generated__/request_settings.req.gql.dart';
import '../../graphql/queries/__generated__/retry_media_request.req.gql.dart';
import '../../graphql/queries/__generated__/set_acquisition_routes.req.gql.dart';
import '../../graphql/queries/__generated__/set_request_settings.req.gql.dart';
import '../../graphql/queries/__generated__/set_user_request_policy.req.gql.dart';
import '../../graphql/queries/__generated__/user_request_policy.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/acquisition_connection_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/acquisition_route_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/request_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/request_policy_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/rollout.dart';
import '../account/account_widgets.dart';
import '../discover/discover_filter.dart';
import '../discover/my_requests.dart';
import '../discover/requests.dart';
import 'acquisition_options.dart';
import 'admin_controller.dart';
import 'admin_widgets.dart';
import 'request_edit.dart';

typedef _Connection = GAcquisitionConnectionFields;

enum _View { queue, all, routes, settings }

class RequestsSection extends StatefulWidget {
  const RequestsSection({super.key, required this.controller});
  final AdminController controller;

  @override
  State<RequestsSection> createState() => _RequestsSectionState();
}

class _RequestsSectionState extends State<RequestsSection> {
  final _view = signal(_View.queue);
  final _waiting = signal<int?>(null);

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final data = widget.controller.admin.data.value;
      final names = {
        if (data != null)
          for (final user in data.users) user.id: user.name,
      };
      final waiting = _waiting.value;
      return AdminStack(
        children: [
          AdminSegments<_View>(
            items: [
              (
                _View.queue,
                waiting != null && waiting > 0
                    ? 'To approve · $waiting'
                    : 'To approve',
              ),
              (_View.all, 'All requests'),
              (_View.routes, 'Routes'),
              (_View.settings, 'Settings'),
            ],
            value: _view.value,
            onChanged: (view) => _view.value = view,
          ),
          switch (_view.value) {
            _View.queue => _RequestList(
              key: const ValueKey('queue'),
              queue: true,
              controller: widget.controller,
              names: names,
              onCount: (count) => _waiting.value = count,
            ),
            _View.all => _RequestList(
              key: const ValueKey('all'),
              queue: false,
              controller: widget.controller,
              names: names,
            ),
            _View.routes => _RoutesEditor(controller: widget.controller),
            _View.settings => const _RequestSettings(),
          },
        ],
      );
    },
  );
}

// ---- requests ---------------------------------------------------------------

class _RequestList extends StatefulWidget {
  const _RequestList({
    super.key,
    required this.queue,
    required this.controller,
    required this.names,
    this.onCount,
  });

  /// Only what waits for a decision, without filters.
  final bool queue;
  final AdminController controller;
  final Map<String, String> names;
  final ValueChanged<int>? onCount;

  @override
  State<_RequestList> createState() => _RequestListState();
}

class _RequestListState extends State<_RequestList> {
  final _status = signal<GRequestStatus?>(null);
  final _kind = signal<GWorkKind?>(null);
  final _user = signal<String?>(null);
  late final Pager<GRequestFields> _pager;
  late final void Function() _stop;

  @override
  void initState() {
    super.initState();
    _pager = Pager((after) async {
      final queue = widget.queue;
      final status = _status.peek();
      final data = await getIt<GraphqlService>().run(
        GAdminRequestsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.statuses = ListBuilder([
              if (queue) GRequestStatus.PENDING else ?status,
            ])
            ..vars.kind = queue ? null : _kind.peek()
            ..vars.user = queue ? null : _user.peek()
            ..vars.after = after,
        ),
      );
      final page = data.mediaRequests;
      return (
        List<GRequestFields>.of(page.nodes),
        page.pageInfo.hasNextPage ? page.pageInfo.endCursor : null,
      );
    });
    // Every request is pushed to administrators; the list reads itself again
    // on each, so a new one joins it and a decided one leaves the queue.
    _stop = effect(() {
      getIt<RequestsService>().pushed.value;
      _status.value;
      _kind.value;
      _user.value;
      untracked(() => unawaited(_refresh()));
    });
  }

  Future<void> _refresh() async {
    await _pager.refresh();
    if (mounted && widget.queue) {
      widget.onCount?.call(_pager.items.peek().length);
    }
  }

  @override
  void dispose() {
    _stop();
    super.dispose();
  }

  Future<void> _reject(GRequestFields request) async {
    await getIt<NavService>().openSheet<void>(
      (_) => _RejectSheet(request: request),
    );
  }

  Future<void> _retry(GRequestFields request) async {
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GRetryMediaRequestReq((b) => b.vars.id = request.id),
      ),
      success: 'Trying ${request.title} again',
    );
    if (data != null) getIt<RequestsService>().note(data.retryMediaRequest);
  }

  Future<void> _cancel(GRequestFields request) async {
    final confirmed = await confirmAction(
      title: 'Cancel the request for ${request.title}?',
      message: 'The service stops looking for it. Nothing already downloaded is deleted, and whoever asked is told.',
      confirmLabel: 'Cancel request',
      cancelLabel: 'Keep it',
      danger: true,
    );
    if (!confirmed) return;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GCancelMediaRequestReq((b) => b.vars.id = request.id),
      ),
      success: 'Request cancelled',
    );
    if (data != null) getIt<RequestsService>().note(data.cancelMediaRequest);
  }

  List<Widget> _actions(GRequestFields request) {
    final pending = request.status == GRequestStatus.PENDING;
    // Approving a closed request reopens it.
    final closed = const {
      GRequestStatus.REJECTED,
      GRequestStatus.CANCELLED,
    }.contains(request.status);
    return [
      if (pending)
        NfButton(
          label: 'Reject',
          style: NfButtonStyle.ghost,
          size: NfButtonSize.small,
          icon: const Icon(PhosphorIconsRegular.prohibit),
          onPressed: () => unawaited(_reject(request)),
        ),
      if (request.status == GRequestStatus.FAILED)
        NfButton(
          label: 'Try again',
          size: NfButtonSize.small,
          icon: const Icon(PhosphorIconsRegular.arrowClockwise),
          onPressed: () => unawaited(_retry(request)),
        ),
      NfButton(
        label: 'Edit',
        size: NfButtonSize.small,
        icon: const Icon(PhosphorIconsRegular.pencilSimple),
        onPressed: () => unawaited(openRequestEdit(request)),
      ),
      if (pending || closed)
        NfButton(
          label: pending ? 'Approve' : 'Reopen',
          style: pending ? NfButtonStyle.primary : NfButtonStyle.surface,
          size: NfButtonSize.small,
          icon: Icon(
            pending
                ? PhosphorIconsBold.check
                : PhosphorIconsRegular.arrowCounterClockwise,
          ),
          onPressed: () => unawaited(openRequestEdit(request, approve: true)),
        ),
      if (!pending && request.canCancel)
        NfButton(
          label: 'Cancel request',
          style: NfButtonStyle.ghost,
          size: NfButtonSize.small,
          onPressed: () => unawaited(_cancel(request)),
        ),
    ];
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final items = _pager.items.value;
      final users = widget.controller.admin.data.value?.users.toList() ?? [];
      final filters = widget.queue
          ? null
          : Wrap(
              spacing: 10,
              runSpacing: 10,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                SizedBox(
                  width: 200,
                  child: AdminSelect<String>(
                    options: [
                      const NfOption('', 'Any status'),
                      for (final status in requestStatuses)
                        NfOption(status.name, statusName(status)),
                    ],
                    value: _status.value?.name ?? '',
                    onChanged: (value) => _status.value = value.isEmpty
                        ? null
                        : GRequestStatus.valueOf(value),
                  ),
                ),
                AdminSegments<String>(
                  items: const [
                    ('', 'All'),
                    ('MOVIE', 'Films'),
                    ('SERIES', 'Series'),
                  ],
                  value: _kind.value?.name ?? '',
                  onChanged: (value) => _kind.value = value.isEmpty
                      ? null
                      : GWorkKind.valueOf(value),
                ),
                SizedBox(
                  width: 200,
                  child: AdminSelect<String>(
                    options: [
                      const NfOption('', 'Anyone'),
                      for (final user in users)
                        NfOption(user.id, user.name, detail: user.username),
                    ],
                    value: _user.value ?? '',
                    onChanged: (value) =>
                        _user.value = value.isEmpty ? null : value,
                  ),
                ),
              ],
            );
      final Widget body;
      if (items.isEmpty &&
          (_pager.loading.value || _pager.refreshes.value == 0)) {
        body = const RequestSkeletons();
      } else if (items.isEmpty && _pager.error.value != null) {
        body = NfState.error(
          title: 'Requests didn’t load',
          message: _pager.error.value.toString(),
          retry: () => unawaited(_refresh()),
        );
      } else if (items.isEmpty) {
        body = NfPanel(
          child: NfState(
            icon: PhosphorIconsRegular.tray,
            title: widget.queue ? 'Nothing waits for you' : 'No requests match',
            message: widget.queue
                ? 'Requests that need approval land here. Whoever may approve their own requests skips this queue.'
                : 'Try another status, kind or person.',
          ),
        );
      } else {
        body = Rollout(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (index, request) in items.indexed)
                Padding(
                  padding: const EdgeInsets.only(bottom: 12),
                  child: RolloutItem(
                    index: index,
                    child: RequestCard(
                      key: ValueKey(request.id),
                      request: request,
                      admin: true,
                      names: widget.names,
                      actions: _actions,
                    ),
                  ),
                ),
              if (_pager.hasMore.value)
                Center(
                  child: NfButton(
                    label: 'Show older',
                    size: NfButtonSize.small,
                    busy: _pager.loading.value,
                    onPressed: () => unawaited(_pager.loadMore()),
                  ),
                ),
            ],
          ),
        );
      }
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (filters != null) ...[filters, const SizedBox(height: 14)],
          body,
        ],
      );
    },
  );
}

/// Rejecting, with a note for whoever asked.
class _RejectSheet extends StatefulWidget {
  const _RejectSheet({required this.request});
  final GRequestFields request;

  @override
  State<_RejectSheet> createState() => _RejectSheetState();
}

class _RejectSheetState extends State<_RejectSheet> {
  final _note = TextEditingController();
  final _saving = signal(false);

  @override
  void dispose() {
    _note.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final request = widget.request;
    final note = _note.text.trim();
    _saving.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GRejectMediaRequestReq(
          (b) => b.vars
            ..id = request.id
            ..note = note.isEmpty ? null : note,
        ),
      ),
      success: 'Rejected ${request.title}',
    );
    if (data != null) getIt<RequestsService>().note(data.rejectMediaRequest);
    if (!mounted) return;
    _saving.value = false;
    if (data != null) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) => AdminSheet(
      title: 'Reject ${widget.request.title}',
      description:
          'They’re told it was rejected, with your note if you leave one.',
      footer: [
        NfButton(
          label: 'Cancel',
          style: NfButtonStyle.ghost,
          onPressed: () => Navigator.of(context).pop(),
        ),
        NfButton(
          label: 'Reject',
          style: NfButtonStyle.danger,
          busy: _saving.value,
          onPressed: () => unawaited(_submit()),
        ),
      ],
      child: NfField(
        controller: _note,
        label: 'Why',
        hint: 'Optional — the requester sees this',
        maxLines: 3,
        textCapitalization: TextCapitalization.sentences,
      ),
    ),
  );
}

// ---- routes -------------------------------------------------------------------

/// One route as the editor holds it, mutable until it's saved.
class _RouteForm {
  _RouteForm.of(GAcquisitionRouteFields route)
    : name = TextEditingController(text: route.name),
      enabled = route.enabled,
      kinds = route.kinds.toList(),
      quality = route.quality,
      anime = route.anime,
      languages = TextEditingController(text: route.languages.join(', ')),
      libraryId = route.libraryId,
      users = route.users.toList(),
      target = route.pluginId.isEmpty
          ? null
          : '${route.pluginId}/${route.connectionId}',
      options = {
        for (final option in route.options)
          if (option.Gvalues.isNotEmpty) option.key: option.Gvalues.toList(),
      },
      searchNow = route.searchNow;

  _RouteForm.fresh(String title, _Connection? first)
    : name = TextEditingController(text: title),
      enabled = true,
      kinds = [],
      languages = TextEditingController(),
      users = [],
      options = {},
      target = first == null ? null : connectionKey(first);

  final TextEditingController name;
  bool enabled;
  List<GWorkKind> kinds;
  GRequestQuality? quality;
  bool? anime;
  final TextEditingController languages;
  String? libraryId;
  List<String> users;
  String? target;

  /// The connection's own options, which name things on it.
  OptionValues options;
  bool? searchNow;

  OptionScope get scope => (
    kinds: kinds,
    uhd: quality == null ? null : quality == GRequestQuality.UHD,
  );

  /// Clears choices the connection no longer offers for what the route now
  /// takes.
  void settle(_Connection? connection) {
    if (connection == null) return;
    options = settleOptions(connection.options.toList(), options, scope);
  }

  GAcquisitionRouteInput input() {
    final target = this.target ?? '/';
    final slash = target.indexOf('/');
    return GAcquisitionRouteInput(
      (b) => b
        ..name = name.text.trim().isEmpty ? 'Route' : name.text.trim()
        ..enabled = enabled
        ..kinds = ListBuilder(kinds)
        ..quality = quality
        ..anime = anime
        ..languages = ListBuilder([
          for (final code in languages.text.split(RegExp(r'[,\s]+')))
            if (code.trim().isNotEmpty) code.trim().toLowerCase(),
        ])
        ..libraryId = libraryId
        ..users = ListBuilder(users)
        ..pluginId = target.substring(0, slash)
        ..connectionId = target.substring(slash + 1)
        ..options = optionInputs(options)
        ..searchNow = searchNow,
    );
  }

  /// What would be saved, to tell whether anything changed.
  String get fingerprint => jsonEncode(input().toJson());

  void dispose() {
    name.dispose();
    languages.dispose();
  }
}

class _RoutesEditor extends StatefulWidget {
  const _RoutesEditor({required this.controller});
  final AdminController controller;

  @override
  State<_RoutesEditor> createState() => _RoutesEditorState();
}

class _RoutesEditorState extends State<_RoutesEditor> {
  final _routes = signal<List<_RouteForm>?>(null);
  final _connections = signal<List<_Connection>>(const []);
  final _error = signal<String?>(null);
  final _refreshing = signal(false);
  final _saving = signal(false);

  /// Bumped by every edit, as the forms themselves aren't signals.
  final _edits = signal(0);
  var _saved = '';

  late final _dirty = computed(() {
    _edits.value;
    final routes = _routes.value;
    return routes != null && _fingerprint(routes) != _saved;
  });

  String _fingerprint(List<_RouteForm> routes) =>
      routes.map((route) => route.fingerprint).join('\n');

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    for (final route in _routes.value ?? const <_RouteForm>[]) {
      route.dispose();
    }
    super.dispose();
  }

  Future<void> _load({bool fresh = false}) async {
    final graphql = getIt<GraphqlService>();
    _error.value = null;
    _refreshing.value = fresh;
    try {
      final connections = await graphql.run(
        GAcquisitionConnectionsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.fresh = fresh,
        ),
      );
      if (!fresh) {
        final routes = await graphql.run(
          GAcquisitionRoutesReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
        );
        if (!mounted) return;
        final forms = routes.acquisitionRoutes.map(_RouteForm.of).toList();
        _saved = _fingerprint(forms);
        _routes.value = forms;
      }
      if (mounted) {
        _connections.value = connections.acquisitionConnections.toList();
      }
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    } finally {
      if (mounted) _refreshing.value = false;
    }
  }

  void _edit(void Function() change) {
    change();
    _edits.value++;
  }

  Future<void> _remove(_RouteForm route) async {
    final confirmed = await confirmAction(
      title: 'Delete “${route.name.text}”?',
      message: 'Requests it would have taken go to the next route that fits. It’s gone once you save.',
      confirmLabel: 'Delete',
      cancelLabel: 'Keep it',
      danger: true,
    );
    if (!confirmed) return;
    _routes.value = [
      for (final other in _routes.value!)
        if (other != route) other,
    ];
  }

  void _move(int index, int by) {
    final next = [..._routes.value!];
    final route = next.removeAt(index);
    next.insert(index + by, route);
    _routes.value = next;
  }

  Future<void> _save() async {
    final routes = _routes.value!;
    _saving.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetAcquisitionRoutesReq(
          (b) => b.vars.routes = ListBuilder([
            for (final route in routes) route.input(),
          ]),
        ),
      ),
      success: 'Routes saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (data == null) return;
    for (final route in routes) {
      route.dispose();
    }
    final forms = data.setAcquisitionRoutes.map(_RouteForm.of).toList();
    _saved = _fingerprint(forms);
    _routes.value = forms;
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final routes = _routes.value;
      final connections = _connections.value;
      _edits.value;
      if (routes == null) {
        if (_error.value case final error?) {
          return NfState.error(
            title: 'Routes didn’t load',
            message: error,
            retry: () => unawaited(_load()),
          );
        }
        return const NfSkeletonRows(count: 2, height: 180);
      }
      final admin = widget.controller.admin.data.value;
      final users = [if (admin != null) ...admin.users];
      final libraries = [
        if (admin != null)
          for (final library in admin.libraries)
            if (const {
              GLibraryKind.MOVIES,
              GLibraryKind.SHOWS,
              GLibraryKind.MIXED,
            }.contains(library.kind))
              library,
      ];
      final unreachable = connections.where((c) => c.error != null);
      final acquirers = [
        if (admin != null)
          for (final plugin in admin.plugins)
            if (plugin.hooks.contains(GHookKind.ACQUISITION))
              plugin.displayName,
      ];
      return AdminStack(
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  'Tried from the top; the first route whose conditions all hold takes the request.',
                  style: NfType.small,
                ),
              ),
              const SizedBox(width: 10),
              NfButton(
                label: 'Ask the services again',
                style: NfButtonStyle.ghost,
                size: NfButtonSize.small,
                busy: _refreshing.value,
                icon: const Icon(PhosphorIconsRegular.arrowsClockwise),
                onPressed: () => unawaited(_load(fresh: true)),
              ),
            ],
          ),
          if (connections.isEmpty)
            NfPanel(
              child: NfState(
                icon: PhosphorIconsRegular.plugsConnected,
                title: 'No services connected',
                message: acquirers.isEmpty
                    ? 'No plugin that hands requests to a service is loaded. Add one under Plugins, then a connection in its settings.'
                    : 'Requests go to a service through ${listPhrase(acquirers)}. Add a connection in its settings first.',
                actionLabel: 'Open Plugins',
                onAction: () => widget.controller.open(AdminSection.plugins),
              ),
            ),
          for (final c in unreachable)
            Notice(
              '${c.name} can’t be reached. ${serviceError(c.error)}. What it offers to choose can’t be listed until it answers.',
              warn: true,
            ),
          if (routes.isEmpty && connections.isNotEmpty)
            const NfPanel(
              child: NfState(
                icon: PhosphorIconsRegular.path,
                title: 'No routes yet',
                message: 'Without one, approved requests have nowhere to go. Add a route for each service, most specific first.',
              ),
            ),
          for (final (index, route) in routes.indexed)
            _RouteCard(
              key: ObjectKey(route),
              index: index,
              count: routes.length,
              route: route,
              connections: connections,
              users: [
                for (final u in users)
                  (id: u.id, name: u.name, username: u.username),
              ],
              libraries: [for (final l in libraries) (id: l.id, name: l.name)],
              onEdit: _edit,
              onMove: (by) => _move(index, by),
              onRemove: () => unawaited(_remove(route)),
            ),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              NfButton(
                label: 'Add a route',
                icon: const Icon(PhosphorIconsRegular.plus),
                onPressed: connections.isEmpty
                    ? null
                    : () => _routes.value = [
                        ...routes,
                        _RouteForm.fresh(
                          'Route ${routes.length + 1}',
                          connections
                                  .where((c) => c.error == null)
                                  .firstOrNull ??
                              connections.first,
                        ),
                      ],
              ),
              if (_dirty.value) Text('Unsaved changes', style: NfType.caption),
              NfButton(
                label: 'Save routes',
                style: NfButtonStyle.primary,
                busy: _saving.value,
                onPressed:
                    !_dirty.value || routes.any((route) => route.target == null)
                    ? null
                    : () => unawaited(_save()),
              ),
            ],
          ),
        ],
      );
    },
  );
}

typedef _UserRef = ({String id, String name, String username});

class _RouteCard extends StatelessWidget {
  const _RouteCard({
    super.key,
    required this.index,
    required this.count,
    required this.route,
    required this.connections,
    required this.users,
    required this.libraries,
    required this.onEdit,
    required this.onMove,
    required this.onRemove,
  });

  final int index;
  final int count;
  final _RouteForm route;
  final List<_Connection> connections;
  final List<_UserRef> users;
  final List<({String id, String name})> libraries;
  final void Function(void Function() change) onEdit;
  final void Function(int by) onMove;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final route = this.route;
    final connection = connections
        .where((c) => connectionKey(c) == route.target)
        .firstOrNull;
    String userName(String id) =>
        users.where((u) => u.id == id).firstOrNull?.name ?? 'Someone removed';
    final when = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const FormHeading('When'),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            for (final (kind, label) in const [
              (GWorkKind.MOVIE, 'Films'),
              (GWorkKind.SERIES, 'Series'),
            ])
              NfChip(
                label,
                selected: route.kinds.contains(kind),
                onTap: () => onEdit(() {
                  route
                    ..kinds = route.kinds.contains(kind)
                        ? [
                            for (final k in route.kinds)
                              if (k != kind) k,
                          ]
                        : [...route.kinds, kind]
                    ..settle(connection);
                }),
                size: NfChipSize.regular,
              ),
            if (route.kinds.isEmpty) Text('any kind', style: NfType.caption),
          ],
        ),
        const SizedBox(height: 12),
        AdminColumns(
          minWidth: 160,
          gap: 10,
          children: [
            AdminSelect<String>(
              label: 'Quality',
              options: const [
                NfOption('', 'Either'),
                NfOption('STANDARD', 'Standard'),
                NfOption('UHD', '4K'),
              ],
              value: route.quality?.name ?? '',
              onChanged: (value) => onEdit(() {
                route
                  ..quality = value.isEmpty
                      ? null
                      : GRequestQuality.valueOf(value)
                  ..settle(connection);
              }),
            ),
            AdminSelect<String>(
              label: 'Anime',
              options: const [
                NfOption('', 'Either'),
                NfOption('true', 'Anime only'),
                NfOption('false', 'Not anime'),
              ],
              value: route.anime == null ? '' : '${route.anime}',
              onChanged: (value) => onEdit(
                () => route.anime = value.isEmpty ? null : value == 'true',
              ),
            ),
            NfField(
              controller: route.languages,
              label: 'Original language',
              hint: 'Any, or ja, ko',
              autocorrect: false,
              onChanged: (_) => onEdit(() {}),
            ),
            AdminSelect<String>(
              label: 'Library',
              options: [
                const NfOption('', 'Any library'),
                for (final library in libraries)
                  NfOption(library.id, library.name),
              ],
              value: route.libraryId ?? '',
              onChanged: (value) =>
                  onEdit(() => route.libraryId = value.isEmpty ? null : value),
            ),
          ],
        ),
        const SizedBox(height: 12),
        Text(
          'Requested by',
          style: nfText(13, weight: 600, color: NfColors.text2),
        ),
        const SizedBox(height: 6),
        Wrap(
          spacing: 6,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            for (final id in route.users)
              NfChip(
                userName(id),
                size: NfChipSize.regular,
                onRemove: () => onEdit(
                  () => route.users = [
                    for (final other in route.users)
                      if (other != id) other,
                  ],
                ),
              ),
            SizedBox(
              width: 180,
              child: AdminSelect<String>(
                placeholder: route.users.isEmpty ? 'Anyone' : 'Add someone…',
                options: [
                  for (final user in users)
                    if (!route.users.contains(user.id))
                      NfOption(user.id, user.name, detail: user.username),
                ],
                value: null,
                onChanged: (id) =>
                    onEdit(() => route.users = [...route.users, id]),
              ),
            ),
          ],
        ),
      ],
    );
    final sendTo = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const FormHeading('Send to'),
        AdminSelect<String>(
          label: 'Service',
          placeholder: 'Choose a connection',
          options: [
            for (final c in connections)
              NfOption(
                connectionKey(c),
                c.name,
                detail: c.error != null
                    ? 'Can’t be reached'
                    : '${c.pluginName}${offers4K(c) ? ' · 4K' : ''}',
              ),
          ],
          value: route.target,
          onChanged: (value) => onEdit(() {
            route
              ..target = value
              ..options = {};
          }),
        ),
        if (connection?.error != null)
          const FieldNote(
            'It can’t be reached right now, so there’s nothing to choose from. Requests sent here wait until it answers.',
          ),
        const SizedBox(height: 12),
        AcquisitionOptionsForm(
          fields: connection?.options.toList() ?? const [],
          values: route.options,
          scope: route.scope,
          onChanged: (values) => onEdit(() => route.options = values),
          extra: [
            AdminSelect<String>(
              label: 'Search at once',
              options: const [
                NfOption('', 'Its default'),
                NfOption('true', 'Yes'),
                NfOption('false', 'No'),
              ],
              value: route.searchNow == null ? '' : '${route.searchNow}',
              onChanged: (value) => onEdit(
                () => route.searchNow = value.isEmpty ? null : value == 'true',
              ),
            ),
          ],
        ),
      ],
    );
    return Opacity(
      opacity: route.enabled ? 1 : 0.6,
      child: NfPanel(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Container(
                  width: 26,
                  height: 26,
                  alignment: Alignment.center,
                  decoration: const BoxDecoration(
                    color: NfColors.surface3,
                    shape: BoxShape.circle,
                  ),
                  child: Text('${index + 1}', style: nfText(12.5, weight: 650)),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: NfField(
                    controller: route.name,
                    hint: 'Route name',
                    onChanged: (_) => onEdit(() {}),
                  ),
                ),
                const SizedBox(width: 6),
                Tooltip(
                  message: route.enabled ? 'On' : 'Off',
                  child: Switch(
                    value: route.enabled,
                    onChanged: (value) => onEdit(() => route.enabled = value),
                  ),
                ),
                NfIconButton(
                  icon: PhosphorIconsRegular.arrowUp,
                  label: 'Move ${route.name.text} up',
                  size: 34,
                  iconSize: 15,
                  onPressed: index == 0 ? null : () => onMove(-1),
                ),
                NfIconButton(
                  icon: PhosphorIconsRegular.arrowDown,
                  label: 'Move ${route.name.text} down',
                  size: 34,
                  iconSize: 15,
                  onPressed: index == count - 1 ? null : () => onMove(1),
                ),
                NfIconButton(
                  icon: PhosphorIconsRegular.trash,
                  label: 'Delete ${route.name.text}',
                  size: 34,
                  iconSize: 15,
                  onPressed: onRemove,
                ),
              ],
            ),
            const SizedBox(height: 16),
            AdminColumns(minWidth: 320, gap: 24, children: [when, sendTo]),
          ],
        ),
      ),
    );
  }
}

// ---- settings -------------------------------------------------------------------

const _switches = [
  ('discover', 'Browse Discover', 'See titles outside the library.'),
  ('requestMovies', 'Request films', null),
  ('requestSeries', 'Request series', null),
  ('requestUhd', 'Request 4K', 'Where a 4K service is set up.'),
  ('autoApproveMovies', 'Films need no approval', null),
  ('autoApproveSeries', 'Series need no approval', null),
  ('autoApproveUhd', '4K needs no approval', null),
  (
    'advanced',
    'Choose service options',
    'Pick the quality profile, folder and server when requesting.',
  ),
  (
    'autoRequestWatchlist',
    'Request what they add to their Watchlist',
    'Once they turn it on in their account.',
  ),
  (
    'reportProblems',
    'Can report problems',
    'Tell you what’s wrong with a title or an episode. Guests never can.',
  ),
];

/// A policy's booleans by name, for the form; `unlimited` among them.
Map<String, bool?> _flagsOf(GRequestPolicyFields policy) => {
  'discover': policy.discover,
  'requestMovies': policy.requestMovies,
  'requestSeries': policy.requestSeries,
  'requestUhd': policy.requestUhd,
  'autoApproveMovies': policy.autoApproveMovies,
  'autoApproveSeries': policy.autoApproveSeries,
  'autoApproveUhd': policy.autoApproveUhd,
  'advanced': policy.advanced,
  'autoRequestWatchlist': policy.autoRequestWatchlist,
  'reportProblems': policy.reportProblems,
  'unlimited': policy.unlimited,
};

int? _quota(String text) {
  final value = int.tryParse(text.trim());
  return value == null ? null : (value < 0 ? 0 : value);
}

/// What a user may request: switches and quotas, or with [defaults] each one
/// following them unless set (tri-state, blank quotas).
class _PolicyFields extends StatelessWidget {
  const _PolicyFields({
    required this.flags,
    required this.movieQuota,
    required this.seriesQuota,
    required this.quotaDays,
    required this.onFlag,
    this.defaults,
  });

  final Map<String, bool?> flags;
  final TextEditingController movieQuota;
  final TextEditingController seriesQuota;
  final TextEditingController quotaDays;
  final void Function(String key, bool? value) onFlag;
  final GRequestPolicyFields? defaults;

  @override
  Widget build(BuildContext context) {
    final defaults = this.defaults;
    final defaultFlags = defaults == null ? null : _flagsOf(defaults);
    String onOff(bool? value) => value ?? false ? 'On' : 'Off';
    String limit(int? value) => value == null ? 'no limit' : '$value';
    Widget flag(String key, String label, String? hint) {
      if (defaultFlags == null) {
        return AccountToggle(
          title: label,
          detail: hint,
          value: flags[key] ?? false,
          onChanged: (value) => onFlag(key, value),
        );
      }
      final value = flags[key];
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(label, style: nfText(14.5, weight: 550)),
                  if (hint != null) Text(hint, style: NfType.caption),
                ],
              ),
            ),
            const SizedBox(width: 12),
            SizedBox(
              width: 150,
              child: AdminSelect<String>(
                options: [
                  NfOption('default', 'Default · ${onOff(defaultFlags[key])}'),
                  const NfOption('on', 'On'),
                  const NfOption('off', 'Off'),
                ],
                value: value == null ? 'default' : (value ? 'on' : 'off'),
                onChanged: (picked) =>
                    onFlag(key, picked == 'default' ? null : picked == 'on'),
              ),
            ),
          ],
        ),
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final (key, label, hint) in _switches) flag(key, label, hint),
        const SizedBox(height: 10),
        AdminColumns(
          minWidth: 150,
          gap: 10,
          children: [
            NfField(
              controller: movieQuota,
              label: 'Films per period',
              hint: defaults == null
                  ? 'No limit'
                  : 'Default · ${limit(defaults.movieQuota)}',
              keyboardType: TextInputType.number,
            ),
            NfField(
              controller: seriesQuota,
              label: 'Series per period',
              hint: defaults == null
                  ? 'No limit'
                  : 'Default · ${limit(defaults.seriesQuota)}',
              keyboardType: TextInputType.number,
            ),
            NfField(
              controller: quotaDays,
              label: 'Period, in days',
              hint: defaults == null ? '7' : 'Default · ${defaults.quotaDays}',
              keyboardType: TextInputType.number,
            ),
          ],
        ),
        const SizedBox(height: 6),
        flag('unlimited', 'No limits at all', 'Ignore the numbers above.'),
      ],
    );
  }
}

class _RequestSettings extends StatefulWidget {
  const _RequestSettings();

  @override
  State<_RequestSettings> createState() => _RequestSettingsState();
}

class _RequestSettingsState extends State<_RequestSettings> {
  final _loaded = signal(false);
  final _error = signal<String?>(null);
  final _saving = signal(false);
  final _discovery = signal(false);
  final _region = signal('US');

  /// The provider's regions, once discovery is on: until then nothing
  /// reaches it, this list included.
  final _regions = signal<List<Choice>?>(null);
  final _requests = signal(false);
  final _mirror = signal(false);
  final _flags = signal<Map<String, bool?>>(const {});
  final _movieQuota = TextEditingController();
  final _seriesQuota = TextEditingController();
  final _quotaDays = TextEditingController();

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    unawaited(_loadRegions());
  }

  Future<void> _loadRegions() async {
    try {
      final list = await getIt<DiscoverChoices>().fetch(
        GWorkKind.MOVIE,
        GDiscoverFacet.REGION,
      );
      if (mounted) _regions.value = list;
    } on Exception {
      if (mounted) _regions.value = null;
    }
  }

  Future<void> _pickRegion() async {
    final regions = _regions.value;
    if (regions == null) return;
    final picked = await pickOption<String>(
      title: 'Region',
      selected: _region.value,
      options: [for (final region in regions) NfOption(region.id, region.name)],
    );
    if (picked != null && mounted) _region.value = picked;
  }

  @override
  void dispose() {
    _movieQuota.dispose();
    _seriesQuota.dispose();
    _quotaDays.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    _error.value = null;
    try {
      final data = await getIt<GraphqlService>().run(
        GRequestSettingsReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      if (!mounted) return;
      final settings = data.requestSettings;
      final defaults = settings.defaults;
      _movieQuota.text = defaults.movieQuota?.toString() ?? '';
      _seriesQuota.text = defaults.seriesQuota?.toString() ?? '';
      _quotaDays.text = '${defaults.quotaDays}';
      batch(() {
        _discovery.value = settings.discoveryEnabled;
        _region.value = settings.discoveryRegion;
        _requests.value = settings.requestsEnabled;
        _mirror.value = settings.mirrorUpstream;
        _flags.value = _flagsOf(defaults);
        _loaded.value = true;
      });
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  Future<void> _save() async {
    final flags = _flags.value;
    bool on(String key) => flags[key] ?? false;
    _saving.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetRequestSettingsReq(
          (b) => b.vars.input
            ..discoveryEnabled = _discovery.value
            ..discoveryRegion = _region.value
            ..requestsEnabled = _requests.value
            ..mirrorUpstream = _mirror.value
            ..defaults.discover = on('discover')
            ..defaults.requestMovies = on('requestMovies')
            ..defaults.requestSeries = on('requestSeries')
            ..defaults.requestUhd = on('requestUhd')
            ..defaults.autoApproveMovies = on('autoApproveMovies')
            ..defaults.autoApproveSeries = on('autoApproveSeries')
            ..defaults.autoApproveUhd = on('autoApproveUhd')
            ..defaults.advanced = on('advanced')
            ..defaults.autoRequestWatchlist = on('autoRequestWatchlist')
            ..defaults.reportProblems = on('reportProblems')
            ..defaults.unlimited = on('unlimited')
            ..defaults.movieQuota = _quota(_movieQuota.text)
            ..defaults.seriesQuota = _quota(_seriesQuota.text)
            ..defaults.quotaDays = (_quota(_quotaDays.text) ?? 7).clamp(
              1,
              3650,
            ),
        ),
      ),
      success: 'Request settings saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (data != null) {
      unawaited(getIt<RequestsService>().loadDiscovery());
      if (_regions.value == null) unawaited(_loadRegions());
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      if (!_loaded.value) {
        if (_error.value case final error?) {
          return NfState.error(
            title: 'Request settings didn’t load',
            message: error,
            retry: () => unawaited(_load()),
          );
        }
        return const NfSkeletonRows(count: 4);
      }
      return AdminStack(
        children: [
          AccountPanel(
            icon: PhosphorIconsRegular.compass,
            title: 'Discovery and requests',
            detail: 'Whether viewers see titles outside the library, and may ask for them.',
            child: Column(
              children: [
                AccountToggle(
                  title: 'Discover',
                  detail: 'Browsing it sends what viewers look at and search for to the discovery provider, so it’s off until you turn it on.',
                  value: _discovery.value,
                  onChanged: (value) => _discovery.value = value,
                ),
                _RegionRow(
                  name:
                      _regions.value
                          ?.where((region) => region.id == _region.value)
                          .firstOrNull
                          ?.name ??
                      _region.value,
                  onPick: _regions.value == null
                      ? null
                      : () => unawaited(_pickRegion()),
                ),
                AccountToggle(
                  title: 'Requests',
                  detail: 'Let viewers ask for titles, which the routes hand to your services.',
                  value: _requests.value,
                  onChanged: (value) => _requests.value = value,
                ),
                AccountToggle(
                  title: 'Bring in requests made in the services',
                  detail: 'Requests made in a connected service itself, where it takes them, join the approval queue here.',
                  value: _mirror.value,
                  onChanged: (value) => _mirror.value = value,
                ),
              ],
            ),
          ),
          AccountPanel(
            icon: PhosphorIconsRegular.users,
            title: 'What everyone may do',
            detail: 'The default for every user. Change it for one person from their menu in Users.',
            child: _PolicyFields(
              flags: _flags.value,
              movieQuota: _movieQuota,
              seriesQuota: _seriesQuota,
              quotaDays: _quotaDays,
              onFlag: (key, value) =>
                  _flags.value = {..._flags.value, key: value},
            ),
          ),
          Align(
            alignment: Alignment.centerRight,
            child: NfButton(
              label: 'Save settings',
              style: NfButtonStyle.primary,
              busy: _saving.value,
              onPressed: () => unawaited(_save()),
            ),
          ),
        ],
      );
    },
  );
}

/// What one user may discover and request, over the defaults.
Future<void> openUserRequestPolicy({
  required String userId,
  required String name,
}) => getIt<NavService>().openSheet<void>(
  (_) => _UserPolicySheet(userId: userId, name: name),
);

class _UserPolicySheet extends StatefulWidget {
  const _UserPolicySheet({required this.userId, required this.name});
  final String userId;
  final String name;

  @override
  State<_UserPolicySheet> createState() => _UserPolicySheetState();
}

class _UserPolicySheetState extends State<_UserPolicySheet> {
  final _defaults = signal<GRequestPolicyFields?>(null);
  final _flags = signal<Map<String, bool?>>(const {});
  final _error = signal<String?>(null);
  final _saving = signal(false);
  final _movieQuota = TextEditingController();
  final _seriesQuota = TextEditingController();
  final _quotaDays = TextEditingController();

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _movieQuota.dispose();
    _seriesQuota.dispose();
    _quotaDays.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GUserRequestPolicyReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.user = widget.userId,
        ),
      );
      if (!mounted) return;
      final policy = data.userRequestPolicy;
      _movieQuota.text = policy.movieQuota?.toString() ?? '';
      _seriesQuota.text = policy.seriesQuota?.toString() ?? '';
      _quotaDays.text = policy.quotaDays?.toString() ?? '';
      batch(() {
        _flags.value = {
          'discover': policy.discover,
          'requestMovies': policy.requestMovies,
          'requestSeries': policy.requestSeries,
          'requestUhd': policy.requestUhd,
          'autoApproveMovies': policy.autoApproveMovies,
          'autoApproveSeries': policy.autoApproveSeries,
          'autoApproveUhd': policy.autoApproveUhd,
          'advanced': policy.advanced,
          'autoRequestWatchlist': policy.autoRequestWatchlist,
          'reportProblems': policy.reportProblems,
          'unlimited': policy.unlimited,
        };
        _defaults.value = data.requestSettings.defaults;
      });
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  Future<void> _save({bool clear = false}) async {
    final flags = _flags.value;
    _saving.value = true;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetUserRequestPolicyReq((b) {
          b.vars.user = widget.userId;
          if (clear) {
            b.vars.policy = null;
            return;
          }
          b.vars.policy
            ..discover = flags['discover']
            ..requestMovies = flags['requestMovies']
            ..requestSeries = flags['requestSeries']
            ..requestUhd = flags['requestUhd']
            ..autoApproveMovies = flags['autoApproveMovies']
            ..autoApproveSeries = flags['autoApproveSeries']
            ..autoApproveUhd = flags['autoApproveUhd']
            ..advanced = flags['advanced']
            ..autoRequestWatchlist = flags['autoRequestWatchlist']
            ..reportProblems = flags['reportProblems']
            ..unlimited = flags['unlimited']
            ..movieQuota = _quota(_movieQuota.text)
            ..seriesQuota = _quota(_seriesQuota.text)
            ..quotaDays = _quota(_quotaDays.text);
        }),
      ),
      success: clear
          ? '${widget.name} follows the defaults'
          : 'Saved what ${widget.name} may request',
    );
    if (!mounted) return;
    _saving.value = false;
    if (done != null) Navigator.of(context).pop();
  }

  Future<void> _useDefaults() async {
    final confirmed = await confirmAction(
      title: 'Use the defaults for ${widget.name}?',
      message: 'Everything set here for them goes, and they follow what everyone may do.',
      confirmLabel: 'Use the defaults',
    );
    if (confirmed) await _save(clear: true);
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final defaults = _defaults.value;
      return AdminSheet(
        title: 'Requests for ${widget.name}',
        description: 'Anything left on Default follows what everyone may do, set in Requests → Settings.',
        footer: [
          NfButton(
            label: 'Use the defaults',
            style: NfButtonStyle.ghost,
            onPressed: defaults == null
                ? null
                : () => unawaited(_useDefaults()),
          ),
          NfButton(
            label: 'Cancel',
            style: NfButtonStyle.ghost,
            onPressed: () => Navigator.of(context).pop(),
          ),
          NfButton(
            label: 'Save',
            style: NfButtonStyle.primary,
            busy: _saving.value,
            onPressed: defaults == null ? null : () => unawaited(_save()),
          ),
        ],
        child: _error.value != null
            ? Notice(_error.value!)
            : defaults == null
            ? const NfSkeletonRows(count: 6, height: 26)
            : _PolicyFields(
                flags: _flags.value,
                defaults: defaults,
                movieQuota: _movieQuota,
                seriesQuota: _seriesQuota,
                quotaDays: _quotaDays,
                onFlag: (key, value) =>
                    _flags.value = {..._flags.value, key: value},
              ),
      );
    },
  );
}

/// Discovery's region, beside its switch.
class _RegionRow extends StatelessWidget {
  const _RegionRow({required this.name, required this.onPick});

  final String name;

  /// Null until the provider's regions are known.
  final VoidCallback? onPick;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('Region', style: nfText(14.5, weight: 550)),
              const SizedBox(height: 2),
              Text(
                onPick == null
                    ? 'Where Discover looks for what’s coming soon and in cinemas, and which streaming services it offers. The provider’s list of regions loads once Discover is on and saved.'
                    : 'Where Discover looks for what’s coming soon and in cinemas, and which streaming services it offers.',
                style: NfType.caption,
              ),
            ],
          ),
        ),
        const SizedBox(width: 12),
        NfButton(
          label: name,
          size: NfButtonSize.small,
          icon: const Icon(PhosphorIconsRegular.caretDown),
          onPressed: onPick,
        ),
      ],
    ),
  );
}
