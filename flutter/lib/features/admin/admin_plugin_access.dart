// SPDX-License-Identifier: AGPL-3.0-only
//
// What a plugin is granted beyond its manifest: whose events it hears, which
// libraries and Photos it may read, where its provider calls go, which of its
// routes and topics are public or durable, and whether its API for other apps
// is served. Only what the manifest declares is offered, so the sheet shows
// only the sections `access` carries.

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/admin.data.gql.dart';
import '../../graphql/queries/__generated__/set_plugin_analysis_libraries.req.gql.dart';
import '../../graphql/queries/__generated__/set_plugin_api_mount.req.gql.dart';
import '../../graphql/queries/__generated__/set_plugin_durable_events.req.gql.dart';
import '../../graphql/queries/__generated__/set_plugin_event_users.req.gql.dart';
import '../../graphql/queries/__generated__/set_plugin_media_libraries.req.gql.dart';
import '../../graphql/queries/__generated__/set_plugin_photo_preview_owners.req.gql.dart';
import '../../graphql/queries/__generated__/set_plugin_provider_route.req.gql.dart';
import '../../graphql/queries/__generated__/set_plugin_public_routes.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/plugin_access_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';
import '../account/account_widgets.dart';
import 'admin_controller.dart';
import 'admin_widgets.dart';

typedef _Plugin = GAdminData_plugins;

/// A topic id in words, as the web shows it: `work-played` → `Work played`.
String _topicLabel(String topic) {
  final words = topic.replaceAll(RegExp(r'[-_.]+'), ' ').trim();
  return words.isEmpty ? words : words[0].toUpperCase() + words.substring(1);
}

/// Whether [access] offers anything to grant.
bool offersAccess(GPluginAccessFields access) =>
    access.userEvents.isNotEmpty ||
    access.mediaRead != null ||
    access.analysis != null ||
    access.photoPreviews != null ||
    access.providerRoutes.isNotEmpty ||
    access.publicRoutes.isNotEmpty ||
    access.apiMount != null ||
    access.durableEvents.isNotEmpty;

/// Whose events on one topic: everyone's, or exactly [users]'.
typedef _Audience = ({bool everyone, Set<String> users});

/// One grant to send: the kind of access it replaces whole.
typedef _Change = Future<Object?> Function(GraphqlService graphql);

class PluginAccessSheet extends StatefulWidget {
  const PluginAccessSheet({
    super.key,
    required this.controller,
    required this.plugin,
  });

  final AdminController controller;

  /// The plugin as it was when opened; the sheet draws from the admin query.
  final GAdminData_plugins plugin;

  @override
  State<PluginAccessSheet> createState() => _PluginAccessSheetState();
}

class _PluginAccessSheetState extends State<PluginAccessSheet> {
  late final Signal<Map<String, _Audience>> _events;
  late final Signal<Set<String>> _media;
  late final Signal<Set<String>> _analysis;
  late final Signal<Set<String>> _owners;
  late final Signal<Map<String, List<String>>> _routes;
  late final Signal<Set<String>> _public;
  late final Signal<bool> _apiMount;
  late final Signal<Set<String>> _durable;
  final _saving = signal(false);

  @override
  void initState() {
    super.initState();
    final access = widget.plugin.access;
    _events = signal({
      for (final topic in access.userEvents)
        topic.topic: (everyone: topic.everyone, users: topic.users.toSet()),
    });
    _media = signal(access.mediaRead?.libraries.toSet() ?? {});
    _analysis = signal(access.analysis?.libraries.toSet() ?? {});
    _owners = signal(access.photoPreviews?.owners.toSet() ?? {});
    _routes = signal({
      for (final route in access.providerRoutes)
        route.contract: route.providers.toList(),
    });
    _public = signal({
      for (final route in access.publicRoutes)
        if (route.granted) route.key,
    });
    _apiMount = signal(access.apiMount?.granted ?? false);
    _durable = signal({
      for (final topic in access.durableEvents)
        if (topic.granted) topic.topic,
    });
  }

  /// The plugin as the server has it now, or null once it's unloaded.
  _Plugin? _current() => widget.controller.admin.data.value?.plugins
      .where((plugin) => plugin.id == widget.plugin.id)
      .firstOrNull;

  /// What differs from the server's grants. Compared with the query rather
  /// than with what the sheet opened on, so after a partial failure and the
  /// refetch, saving again sends only what didn't land.
  List<_Change> _changes(_Plugin plugin) {
    final id = plugin.id;
    final access = plugin.access;
    final changes = <_Change>[];
    for (final topic in access.userEvents) {
      final draft = _events.value[topic.topic];
      if (draft == null) continue;
      final same =
          draft.everyone == topic.everyone &&
          (draft.everyone || setEquals(draft.users, topic.users.toSet()));
      if (same) continue;
      changes.add(
        (graphql) => graphql.run(
          GSetPluginEventUsersReq(
            (b) => b.vars
              ..plugin = id
              ..topic = topic.topic
              ..everyone = draft.everyone
              ..users.replace(draft.everyone ? const <String>[] : draft.users),
          ),
        ),
      );
    }
    if (access.mediaRead case final media?
        when !setEquals(_media.value, media.libraries.toSet())) {
      final libraries = _media.value;
      changes.add(
        (graphql) => graphql.run(
          GSetPluginMediaLibrariesReq(
            (b) => b.vars
              ..plugin = id
              ..libraries.replace(libraries),
          ),
        ),
      );
    }
    if (access.analysis case final analysis?
        when !setEquals(_analysis.value, analysis.libraries.toSet())) {
      final libraries = _analysis.value;
      changes.add(
        (graphql) => graphql.run(
          GSetPluginAnalysisLibrariesReq(
            (b) => b.vars
              ..plugin = id
              ..libraries.replace(libraries),
          ),
        ),
      );
    }
    if (access.photoPreviews case final previews?
        when !setEquals(_owners.value, previews.owners.toSet())) {
      final owners = _owners.value;
      changes.add(
        (graphql) => graphql.run(
          GSetPluginPhotoPreviewOwnersReq(
            (b) => b.vars
              ..plugin = id
              ..owners.replace(owners),
          ),
        ),
      );
    }
    for (final route in access.providerRoutes) {
      final draft = _routes.value[route.contract];
      if (draft == null || listEquals(draft, route.providers.toList())) {
        continue;
      }
      changes.add(
        (graphql) => graphql.run(
          GSetPluginProviderRouteReq(
            (b) => b.vars
              ..plugin = id
              ..contract = route.contract
              ..providers.replace(draft),
          ),
        ),
      );
    }
    final public = {
      for (final route in access.publicRoutes)
        if (_public.value.contains(route.key)) route.key,
    };
    final publicNow = {
      for (final route in access.publicRoutes)
        if (route.granted) route.key,
    };
    if (!setEquals(public, publicNow)) {
      changes.add(
        (graphql) => graphql.run(
          GSetPluginPublicRoutesReq(
            (b) => b.vars
              ..plugin = id
              ..routes.replace(public),
          ),
        ),
      );
    }
    if (access.apiMount case final mount?
        when _apiMount.value != mount.granted) {
      final granted = _apiMount.value;
      changes.add(
        (graphql) => graphql.run(
          GSetPluginApiMountReq(
            (b) => b.vars
              ..plugin = id
              ..granted = granted,
          ),
        ),
      );
    }
    final durable = {
      for (final topic in access.durableEvents)
        if (_durable.value.contains(topic.topic)) topic.topic,
    };
    final durableNow = {
      for (final topic in access.durableEvents)
        if (topic.granted) topic.topic,
    };
    if (!setEquals(durable, durableNow)) {
      changes.add(
        (graphql) => graphql.run(
          GSetPluginDurableEventsReq(
            (b) => b.vars
              ..plugin = id
              ..topics.replace(durable),
          ),
        ),
      );
    }
    return changes;
  }

  Future<void> _save() async {
    final plugin = _current();
    if (plugin == null) return;
    final changes = _changes(plugin);
    if (changes.isEmpty) {
      Navigator.of(context).pop(false);
      return;
    }
    _saving.value = true;
    final graphql = getIt<GraphqlService>();
    final done = await getIt<ToastService>().attempt(() async {
      for (final change in changes) {
        await change(graphql);
      }
      return true;
    }, success: 'Access saved for ${plugin.displayName}');
    // Grants before a failure have landed, so refetch either way.
    widget.controller.admin.refetch();
    if (!mounted) return;
    _saving.value = false;
    if (done != null) Navigator.of(context).pop(true);
  }

  @override
  Widget build(BuildContext context) => AdminSheet(
    title: '${widget.plugin.displayName} access',
    description: 'What it may reach beyond its own data. Changes apply as soon as they’re saved, without a reload.',
    footer: [
      NfButton(
        label: 'Cancel',
        style: NfButtonStyle.ghost,
        onPressed: () => Navigator.of(context).pop(false),
      ),
      SignalBuilder(
        builder: (context) => NfButton(
          label: 'Save',
          style: NfButtonStyle.primary,
          busy: _saving.value,
          onPressed: _current() == null ? null : () => unawaited(_save()),
        ),
      ),
    ],
    child: SignalBuilder(builder: _body),
  );

  Widget _body(BuildContext context) {
    final data = widget.controller.admin.data.value;
    final plugin = _current();
    if (data == null || plugin == null) {
      return const NfState(
        icon: PhosphorIconsRegular.plug,
        title: 'Plugin not loaded',
        message: 'It was unloaded while this was open. Its grants stay for when it loads again.',
      );
    }
    final access = plugin.access;
    final users = data.users.toList()
      ..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
    // The server refuses Photos libraries for media reads and analysis: a
    // Photos library's files are its owner's alone.
    final libraries = [
      for (final library in data.libraries)
        if (library.kind != GLibraryKind.PHOTOS)
          (id: library.id, name: library.name, kind: library.kind.name),
    ];
    final people = [
      for (final user in users)
        (id: user.id, name: user.name, detail: user.username),
    ];
    final names = {
      for (final other in data.plugins) other.id: other.displayName,
    };
    return AdminStack(
      gap: 22,
      children: [
        if (access.userEvents.isNotEmpty)
          _Section(
            heading: 'Activity',
            note: 'Whose activity it hears about, for each kind of event it listens for. Everyone includes people added later.',
            children: [
              for (final topic in access.userEvents)
                _eventTopic(topic.topic, people),
            ],
          ),
        if (access.mediaRead != null)
          _Section(
            heading: 'Media files',
            note: 'Libraries whose files it can read, for people who can see them.',
            children: [
              _Choices(
                items: [
                  for (final library in libraries)
                    (
                      id: library.id,
                      name: library.name,
                      detail: titleCase(library.kind),
                    ),
                ],
                empty: 'No libraries to choose from.',
                chosen: _media,
              ),
            ],
          ),
        if (access.analysis != null)
          _Section(
            heading: 'Analysis',
            note: 'Libraries it analyses. It analyses nothing until one is chosen.',
            children: [
              _Choices(
                items: [
                  for (final library in libraries)
                    (
                      id: library.id,
                      name: library.name,
                      detail: titleCase(library.kind),
                    ),
                ],
                empty: 'No libraries to choose from.',
                chosen: _analysis,
              ),
            ],
          ),
        if (access.photoPreviews != null)
          _Section(
            heading: 'Photo previews',
            note: 'People whose photo previews it can read, acting for them.',
            children: [
              _Choices(items: people, empty: 'No users yet.', chosen: _owners),
            ],
          ),
        if (access.providerRoutes.isNotEmpty)
          _Section(
            heading: 'Providers',
            note: 'Which plugins its calls may reach for each service, preferred first.',
            children: [
              for (final route in access.providerRoutes)
                _providerRoute(route, names),
            ],
          ),
        if (access.publicRoutes.isNotEmpty)
          _Section(
            heading: 'Public pages',
            note: 'Served to anyone who has the address, without signing in.',
            children: [
              for (final route in access.publicRoutes)
                AccountToggle(
                  title: route.key,
                  detail: route.perUser
                      ? 'Each signed-in user gets their own secret address, which acts for them'
                      : '${route.method} /api/plugins/${plugin.id}/${route.path.replaceFirst(RegExp('^/+'), '')}',
                  value: _public.value.contains(route.key),
                  onChanged: (on) =>
                      _public.value = _toggled(_public.value, route.key, on),
                ),
            ],
          ),
        if (access.apiMount case final mount?)
          _Section(
            heading: 'Apps outside NoFlex',
            note: 'An API other apps speak, at the server’s own address. People sign those apps in with an API key they make in their account.',
            children: [
              AccountToggle(
                title: 'Serve it',
                detail: '/${mount.prefix}/',
                value: _apiMount.value,
                onChanged: (on) => _apiMount.value = on,
              ),
            ],
          ),
        if (access.durableEvents.isNotEmpty)
          _Section(
            heading: 'Reliable delivery',
            note: 'Events queued for it on the server: retried when it fails, and caught up after it was down. Otherwise it only hears what happens while it’s running.',
            children: [
              for (final topic in access.durableEvents)
                AccountToggle(
                  title: _topicLabel(topic.topic),
                  value: _durable.value.contains(topic.topic),
                  onChanged: (on) => _durable.value = _toggled(
                    _durable.value,
                    topic.topic,
                    on,
                  ),
                ),
            ],
          ),
      ],
    );
  }

  Widget _eventTopic(String topic, List<_Item> people) {
    final draft = _events.value[topic] ?? (everyone: false, users: <String>{});
    void update(_Audience next) =>
        _events.value = {..._events.value, topic: next};
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(_topicLabel(topic), style: NfType.label),
        const SizedBox(height: 8),
        AdminSegments<bool>(
          items: const [(true, 'Everyone'), (false, 'Chosen people')],
          value: draft.everyone,
          onChanged: (everyone) =>
              update((everyone: everyone, users: draft.users)),
        ),
        if (draft.everyone)
          const FieldNote('Includes people added later.')
        else ...[
          const SizedBox(height: 4),
          for (final person in people)
            AdminCheck(
              label: person.name,
              detail: person.detail,
              value: draft.users.contains(person.id),
              onChanged: (on) => update((
                everyone: false,
                users: _toggled(draft.users, person.id, on),
              )),
            ),
          if (draft.users.isEmpty)
            const FieldNote('With no one chosen, it gets none of these.'),
        ],
      ],
    );
  }

  Widget _providerRoute(
    GPluginAccessFields_providerRoutes route,
    Map<String, String> names,
  ) {
    final granted = _routes.value[route.contract] ?? const <String>[];
    final offered = [
      for (final candidate in route.candidates)
        if (!granted.contains(candidate)) candidate,
    ];
    void update(List<String> next) =>
        _routes.value = {..._routes.value, route.contract: next};
    void move(int from, int to) {
      final next = [...granted];
      next.insert(to, next.removeAt(from));
      update(next);
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Wrap(
          spacing: 8,
          runSpacing: 4,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(route.contract, style: NfType.mono),
            if (route.required)
              const NfChip('Required', tone: ChipTone.warning),
            if (!route.declared)
              Text('Not in its manifest', style: NfType.caption),
          ],
        ),
        const SizedBox(height: 6),
        if (granted.isEmpty)
          Text(
            route.required
                ? 'It makes no provider calls until one is chosen.'
                : 'None chosen.',
            style: nfText(
              13,
              color: route.required ? NfColors.warning : NfColors.text3,
            ),
          ),
        for (final (index, provider) in granted.indexed)
          Row(
            children: [
              SizedBox(
                width: 22,
                child: Text('${index + 1}', style: NfType.caption),
              ),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(names[provider] ?? provider, style: nfText(14)),
                    if (names[provider] != provider)
                      Text(
                        names.containsKey(provider)
                            ? provider
                            : '$provider · not loaded',
                        style: NfType.caption,
                      ),
                  ],
                ),
              ),
              NfIconButton(
                icon: PhosphorIconsRegular.arrowUp,
                label: 'Prefer ${names[provider] ?? provider}',
                size: 32,
                iconSize: 15,
                onPressed: index == 0 ? null : () => move(index, index - 1),
              ),
              NfIconButton(
                icon: PhosphorIconsRegular.arrowDown,
                label: 'Prefer ${names[provider] ?? provider} less',
                size: 32,
                iconSize: 15,
                onPressed: index == granted.length - 1
                    ? null
                    : () => move(index, index + 1),
              ),
              NfIconButton(
                icon: PhosphorIconsRegular.x,
                label: 'Remove ${names[provider] ?? provider}',
                size: 32,
                iconSize: 15,
                onPressed: () => update([...granted]..removeAt(index)),
              ),
            ],
          ),
        if (offered.isNotEmpty) ...[
          const SizedBox(height: 8),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              for (final candidate in offered)
                NfChip(
                  names[candidate] ?? candidate,
                  icon: PhosphorIconsRegular.plus,
                  onTap: () => update([...granted, candidate]),
                  size: NfChipSize.regular,
                ),
            ],
          ),
        ] else if (route.candidates.isEmpty)
          const FieldNote('No loaded plugin serves this contract.'),
      ],
    );
  }
}

Set<String> _toggled(Set<String> set, String id, bool on) =>
    on ? {...set, id} : ({...set}..remove(id));

typedef _Item = ({String id, String name, String detail});

/// One kind of access: a heading, what it means, and its controls.
class _Section extends StatelessWidget {
  const _Section({
    required this.heading,
    required this.note,
    required this.children,
  });

  final String heading;
  final String note;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      FormHeading(heading),
      Text(note, style: NfType.small),
      const SizedBox(height: 10),
      AdminStack(gap: 16, children: children),
    ],
  );
}

/// A checkbox per item, writing the chosen ids to [chosen].
class _Choices extends SignalWidget {
  const _Choices({
    required this.items,
    required this.empty,
    required this.chosen,
  });

  final List<_Item> items;
  final String empty;
  final Signal<Set<String>> chosen;

  @override
  Widget build(BuildContext context) {
    if (items.isEmpty) return Text(empty, style: NfType.small);
    final value = chosen.value;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final item in items)
          AdminCheck(
            label: item.name,
            detail: item.detail,
            value: value.contains(item.id),
            onChanged: (on) => chosen.value = _toggled(value, item.id, on),
          ),
      ],
    );
  }
}
