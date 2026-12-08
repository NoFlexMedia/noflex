// SPDX-License-Identifier: AGPL-3.0-only
//
// A plugin's settings and its connections (several servers of one service),
// both drawn from the plugin's own schema: text, addresses, numbers,
// switches and choices, and secrets that are only ever set or replaced,
// never shown. The web's `PluginSettings`, `PluginConnections` and
// `SettingField`.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/acquisition_connections.req.gql.dart';
import '../../graphql/queries/__generated__/admin.data.gql.dart';
import '../../graphql/queries/__generated__/delete_plugin_connection.req.gql.dart';
import '../../graphql/queries/__generated__/save_plugin_connection.req.gql.dart';
import '../../graphql/queries/__generated__/set_plugin_settings.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/plugin_setting_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../discover/requests.dart';
import 'admin_controller.dart';
import 'admin_widgets.dart';

typedef _Plugin = GAdminData_plugins;

/// Changes by key: a string to set, null to clear. Untouched keys are absent.
typedef Edits = Map<String, String?>;

/// What to send for [edits]: a secret's empty field is one opened and left
/// blank, not a clear.
List<GPluginSettingInput> settingInputs(
  Edits edits,
  Iterable<GPluginSettingFields> fields,
) => [
  for (final MapEntry(:key, :value) in edits.entries)
    if (!(value == '' &&
        fields.where((f) => f.key == key).firstOrNull?.kind ==
            GPluginSettingKind.SECRET))
      GPluginSettingInput(
        (b) => b
          ..key = key
          ..value = value,
      ),
];

const _sources = {
  GPluginSettingSource.ADMIN: 'Set here',
  GPluginSettingSource.CONFIG: 'From config.toml',
  GPluginSettingSource.DEFAULT: 'Default',
  GPluginSettingSource.UNSET: 'Not set',
};

/// One field of a plugin's settings or a connection, drawn from its schema.
/// [keepRequired]: a required field has nothing to fall back on, so it can't
/// be reset.
class SettingField extends StatefulWidget {
  const SettingField({
    super.key,
    required this.setting,
    required this.edits,
    this.keepRequired = false,
  });

  final GPluginSettingFields setting;
  final Signal<Edits> edits;
  final bool keepRequired;

  @override
  State<SettingField> createState() => _SettingFieldState();
}

class _SettingFieldState extends State<SettingField> {
  late final _text = TextEditingController(text: widget.setting.value ?? '');

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _edit(String? value) =>
      widget.edits.value = {...widget.edits.value, widget.setting.key: value};

  void _undo() {
    widget.edits.value = {...widget.edits.value}..remove(widget.setting.key);
    _text.text = widget.setting.value ?? '';
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final setting = widget.setting;
      final edits = widget.edits.value;
      final edited = edits.containsKey(setting.key);
      final typing = edited && edits[setting.key] != null;
      final secret = setting.kind == GPluginSettingKind.SECRET;
      final status = !edited
          ? (secret && setting.source == GPluginSettingSource.CONFIG
                ? 'From a secret file'
                : _sources[setting.source] ?? '')
          : edits[setting.key] == null
          ? (secret ? 'Clears on save' : 'Falls back on save')
          : 'Changed';
      final current = edited
          ? (edits[setting.key] ?? '')
          : (setting.value ?? '');
      final Widget control = switch (setting.kind) {
        GPluginSettingKind.BOOLEAN => Align(
          alignment: Alignment.centerLeft,
          child: Switch(
            value: current == 'true',
            onChanged: (value) => _edit('$value'),
          ),
        ),
        GPluginSettingKind.CHOICE => AdminSelect<String>(
          placeholder: 'Not set',
          options: [
            if (!setting.required) const NfOption('', 'Not set'),
            for (final choice in setting.choices) NfOption(choice, choice),
          ],
          value: current,
          onChanged: _edit,
        ),
        GPluginSettingKind.SECRET when !typing => Align(
          alignment: Alignment.centerLeft,
          child: NfButton(
            label: setting.isSet ? 'Replace' : 'Set',
            size: NfButtonSize.small,
            icon: const Icon(PhosphorIconsRegular.key),
            onPressed: () {
              _text.clear();
              _edit('');
            },
          ),
        ),
        GPluginSettingKind.SECRET => NfField(
          controller: _text,
          hint: 'New ${setting.label.toLowerCase()}',
          obscure: true,
          autocorrect: false,
          autofocus: true,
          onChanged: _edit,
        ),
        _ => NfField(
          controller: _text,
          hint: setting.Gdefault ?? '',
          autocorrect: false,
          keyboardType: switch (setting.kind) {
            GPluginSettingKind.URL => TextInputType.url,
            GPluginSettingKind.INTEGER => TextInputType.number,
            _ => null,
          },
          inputFormatters: setting.kind == GPluginSettingKind.INTEGER
              ? [FilteringTextInputFormatter.allow(RegExp(r'-?\d*'))]
              : null,
          onChanged: _edit,
        ),
      };
      final resettable =
          setting.source == GPluginSettingSource.ADMIN &&
          !(widget.keepRequired && setting.required);
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 8),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text.rich(
                    TextSpan(
                      text: setting.label,
                      style: nfText(14, weight: 600),
                      children: [
                        if (setting.required)
                          TextSpan(
                            text: '  Required',
                            style: nfText(12, color: NfColors.text3),
                          ),
                      ],
                    ),
                  ),
                ),
                Text(
                  status,
                  style: nfText(
                    12,
                    weight: 550,
                    color: edited ? NfColors.accent : NfColors.text3,
                  ),
                ),
              ],
            ),
            if (setting.description case final hint?) ...[
              const SizedBox(height: 2),
              Text(hint, style: NfType.caption),
            ],
            const SizedBox(height: 8),
            Row(
              children: [
                Expanded(child: control),
                if (edited) ...[
                  const SizedBox(width: 8),
                  NfButton(
                    label: 'Undo',
                    style: NfButtonStyle.ghost,
                    size: NfButtonSize.small,
                    onPressed: _undo,
                  ),
                ] else if (resettable) ...[
                  const SizedBox(width: 8),
                  NfButton(
                    label: secret ? 'Clear' : 'Reset',
                    style: NfButtonStyle.ghost,
                    size: NfButtonSize.small,
                    icon: const Icon(
                      PhosphorIconsRegular.arrowCounterClockwise,
                    ),
                    onPressed: () => _edit(null),
                  ),
                ],
              ],
            ),
          ],
        ),
      );
    },
  );
}

Future<void> openPluginSettings(
  AdminController controller,
  GAdminData_plugins plugin,
) => getIt<NavService>().openSheet<void>(
  (_) => _SettingsSheet(controller: controller, plugin: plugin),
);

class _SettingsSheet extends StatefulWidget {
  const _SettingsSheet({required this.controller, required this.plugin});
  final AdminController controller;
  final _Plugin plugin;

  @override
  State<_SettingsSheet> createState() => _SettingsSheetState();
}

class _SettingsSheetState extends State<_SettingsSheet> {
  final _edits = signal<Edits>(const {});
  final _saving = signal(false);

  Future<void> _save() async {
    final plugin = widget.plugin;
    final values = settingInputs(_edits.value, plugin.settings);
    _saving.value = true;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetPluginSettingsReq(
          (b) => b.vars
            ..plugin = plugin.id
            ..Gvalues = ListBuilder(values),
        ),
      ),
      success: '${plugin.displayName} settings saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (done == null) return;
    widget.controller.admin.refetch();
    Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final plugin = widget.plugin;
      final changes = settingInputs(_edits.value, plugin.settings);
      return AdminSheet(
        title: '${plugin.displayName} settings',
        description: 'Saving reloads the plugin. A value set here wins over config.toml and secret files until you reset it.',
        footer: [
          NfButton(
            label: 'Cancel',
            style: NfButtonStyle.ghost,
            onPressed: () => Navigator.of(context).pop(),
          ),
          NfButton(
            label: 'Save',
            style: NfButtonStyle.primary,
            busy: _saving.value,
            onPressed: changes.isEmpty ? null : () => unawaited(_save()),
          ),
        ],
        child: plugin.settings.isEmpty
            ? Text('This plugin has no settings.', style: NfType.small)
            : Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final setting in plugin.settings)
                    SettingField(
                      key: ValueKey(setting.key),
                      setting: setting,
                      edits: _edits,
                    ),
                ],
              ),
      );
    },
  );
}

Future<void> openPluginConnections(
  AdminController controller,
  String pluginId,
) => getIt<NavService>().openSheet<void>(
  (_) => _ConnectionsSheet(controller: controller, pluginId: pluginId),
  wide: true,
);

typedef _Test = ({bool busy, bool ok, String? detail, List<String> warnings});

/// A plugin's connections: each one's address, a test that asks the service
/// now, and the form to add or change one.
class _ConnectionsSheet extends StatefulWidget {
  const _ConnectionsSheet({required this.controller, required this.pluginId});
  final AdminController controller;
  final String pluginId;

  @override
  State<_ConnectionsSheet> createState() => _ConnectionsSheetState();
}

class _ConnectionsSheetState extends State<_ConnectionsSheet> {
  /// The connection being edited: its id, or '' for a new one.
  final _editing = signal<String?>(null);
  final _name = TextEditingController();
  final _edits = signal<Edits>(const {});
  final _saving = signal(false);
  final _tests = signal<Map<String, _Test>>(const {});

  /// Bumped as the name is typed, as the controller isn't a signal.
  final _typed = signal(0);

  /// The plugin as the admin query has it now, so a save repaints the list.
  late final _plugin = computed(
    () => widget.controller.admin.data.value?.plugins
        .where((p) => p.id == widget.pluginId)
        .firstOrNull,
  );

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _start(GAdminData_plugins_connections? connection) {
    _name.text = connection?.name ?? '';
    batch(() {
      _edits.value = const {};
      _editing.value = connection?.id ?? '';
    });
  }

  Future<void> _save(_Plugin plugin) async {
    final id = _editing.value;
    final name = _name.text.trim();
    final fields = id == null || id.isEmpty
        ? plugin.connectionSchema!.fields.toList()
        : plugin.connections
                  .where((c) => c.id == id)
                  .firstOrNull
                  ?.Gvalues
                  .toList() ??
              const [];
    final values = settingInputs(_edits.value, fields);
    _saving.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSavePluginConnectionReq(
          (b) => b.vars
            ..plugin = plugin.id
            ..connection.id = id == null || id.isEmpty ? null : id
            ..connection.name = name
            ..connection.Gvalues = ListBuilder(values),
        ),
      ),
      success: id == null || id.isEmpty ? '$name added' : '$name saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (data == null) return;
    widget.controller.admin.refetch();
    _editing.value = null;
    final saved = data.savePluginConnection.connections
        .where((c) => c.name == name)
        .firstOrNull;
    if (saved != null && plugin.hooks.contains(GHookKind.ACQUISITION)) {
      unawaited(_test(saved.id));
    }
  }

  Future<void> _remove(_Plugin plugin, String id, String name) async {
    final confirmed = await confirmAction(
      title: 'Delete $name?',
      message: 'Its secrets go with it, and routes that send requests to it stop matching until you change them.',
      confirmLabel: 'Delete',
      cancelLabel: 'Keep it',
      danger: true,
    );
    if (!confirmed) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GDeletePluginConnectionReq(
          (b) => b.vars
            ..plugin = plugin.id
            ..id = id,
        ),
      ),
      success: '$name deleted',
    );
    if (done != null) widget.controller.admin.refetch();
  }

  /// Ask the service now, through what requests are routed by.
  Future<void> _test(String id) async {
    _tests.value = {
      ..._tests.value,
      id: (busy: true, ok: false, detail: null, warnings: const []),
    };
    _Test result;
    try {
      final data = await getIt<GraphqlService>().run(
        GAcquisitionConnectionsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.fresh = true,
        ),
      );
      final found = data.acquisitionConnections
          .where((c) => c.pluginId == widget.pluginId && c.connectionId == id)
          .firstOrNull;
      result = found == null
          ? (
              busy: false,
              ok: false,
              detail: 'The plugin didn’t report this connection. It may still be reloading; try again in a moment.',
              warnings: const [],
            )
          : (
              busy: false,
              ok: found.error == null,
              detail: found.error != null
                  ? serviceError(found.error)
                  : [
                      found.service,
                      found.version,
                    ].whereType<String>().join(' '),
              warnings: found.warnings.toList(),
            );
    } on Exception catch (cause) {
      result = (
        busy: false,
        ok: false,
        detail: cause.toString(),
        warnings: const [],
      );
    }
    if (mounted) _tests.value = {..._tests.value, id: result};
  }

  /// The address a connection points at, to tell several apart.
  static String _summary(GAdminData_plugins_connections connection) =>
      connection.Gvalues.where(
            (v) =>
                v.kind == GPluginSettingKind.URL ||
                v.key == 'url' ||
                v.key == 'host',
          )
          .map((v) => v.value)
          .whereType<String>()
          .where((v) => v.isNotEmpty)
          .firstOrNull ??
      '';

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final plugin = _plugin.value;
      final schema = plugin?.connectionSchema;
      if (plugin == null || schema == null) {
        return const AdminSheet(
          title: 'Connections',
          child: NfSkeletonRows(count: 2),
        );
      }
      final label = schema.label;
      final editing = _editing.value;
      if (editing != null) return _form(plugin, editing);
      final connections = plugin.connections.toList();
      final testable = plugin.hooks.contains(GHookKind.ACQUISITION);
      final tests = _tests.value;
      return AdminSheet(
        title: '${label}s',
        description: schema.description ?? 'Each connection is one server of this service. Saving reloads the plugin.',
        footer: [
          NfButton(
            label: 'Done',
            style: NfButtonStyle.ghost,
            onPressed: () => Navigator.of(context).pop(),
          ),
          if (connections.isNotEmpty && connections.length < schema.max)
            NfButton(
              label: 'Add $label',
              style: NfButtonStyle.primary,
              icon: const Icon(PhosphorIconsRegular.plus),
              onPressed: () => _start(null),
            ),
        ],
        child: connections.isEmpty
            ? NfState(
                icon: PhosphorIconsRegular.plugsConnected,
                title: 'No ${label}s yet',
                message: 'Add one with its address and key, and requests can be routed to it.',
                actionLabel: 'Add $label',
                onAction: () => _start(null),
              )
            : Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final (index, connection) in connections.indexed) ...[
                    if (index > 0) const Divider(height: 1),
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: 10),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Row(
                            children: [
                              Expanded(
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      connection.name,
                                      style: nfText(14.5, weight: 600),
                                    ),
                                    if (_summary(connection).isNotEmpty)
                                      Text(
                                        _summary(connection),
                                        style: NfType.mono.copyWith(
                                          fontSize: 12,
                                          color: NfColors.text3,
                                        ),
                                      ),
                                  ],
                                ),
                              ),
                              if (testable)
                                NfButton(
                                  label: 'Test',
                                  style: NfButtonStyle.ghost,
                                  size: NfButtonSize.small,
                                  busy: tests[connection.id]?.busy ?? false,
                                  icon: const Icon(PhosphorIconsRegular.pulse),
                                  onPressed: () =>
                                      unawaited(_test(connection.id)),
                                ),
                              NfIconButton(
                                icon: PhosphorIconsRegular.pencilSimple,
                                label: 'Edit ${connection.name}',
                                size: 36,
                                iconSize: 16,
                                onPressed: () => _start(connection),
                              ),
                              NfIconButton(
                                icon: PhosphorIconsRegular.trash,
                                label: 'Delete ${connection.name}',
                                size: 36,
                                iconSize: 16,
                                onPressed: () => unawaited(
                                  _remove(
                                    plugin,
                                    connection.id,
                                    connection.name,
                                  ),
                                ),
                              ),
                            ],
                          ),
                          if (tests[connection.id] case final test?
                              when !test.busy) ...[
                            const SizedBox(height: 6),
                            Row(
                              children: [
                                Icon(
                                  test.ok
                                      ? PhosphorIconsFill.checkCircle
                                      : PhosphorIconsFill.warningCircle,
                                  size: 15,
                                  color: test.ok
                                      ? NfColors.success
                                      : NfColors.danger,
                                ),
                                const SizedBox(width: 6),
                                Expanded(
                                  child: Text(
                                    test.ok
                                        ? 'Connected${test.detail?.isNotEmpty ?? false ? ' · ${test.detail}' : ''}'
                                        : test.detail ?? '',
                                    style: nfText(
                                      13,
                                      color: test.ok
                                          ? NfColors.success
                                          : NfColors.danger,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                            for (final warning in test.warnings)
                              Padding(
                                padding: const EdgeInsets.only(top: 4),
                                child: Notice(warning, warn: true),
                              ),
                          ],
                        ],
                      ),
                    ),
                  ],
                ],
              ),
      );
    },
  );

  Widget _form(_Plugin plugin, String id) {
    final schema = plugin.connectionSchema!;
    final adding = id.isEmpty;
    final fields = adding
        ? schema.fields.toList()
        : plugin.connections
                  .where((c) => c.id == id)
                  .firstOrNull
                  ?.Gvalues
                  .toList() ??
              const <GPluginSettingFields>[];
    final edits = _edits.value;
    _typed.value;
    // A required field with a default needs nothing typed.
    final missing = fields.where(
      (field) =>
          field.required &&
          field.Gdefault == null &&
          !field.isSet &&
          (edits[field.key] ?? '').isEmpty,
    );
    final name = _name.text.trim();
    return AdminSheet(
      title: adding ? 'Add ${schema.label}' : 'Edit ${_name.text}',
      description: schema.description ?? 'Each connection is one server of this service. Saving reloads the plugin.',
      footer: [
        NfButton(
          label: 'Back',
          style: NfButtonStyle.ghost,
          onPressed: () => _editing.value = null,
        ),
        NfButton(
          label: adding ? 'Add' : 'Save',
          style: NfButtonStyle.primary,
          busy: _saving.value,
          onPressed: name.isEmpty || (adding && missing.isNotEmpty)
              ? null
              : () => unawaited(_save(plugin)),
        ),
      ],
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          NfField(
            controller: _name,
            label: 'Name',
            hint: '${schema.label.split(' ').first} 4K',
            onChanged: (_) => _typed.value++,
          ),
          const FieldNote('What routes and requests call it.'),
          const SizedBox(height: 8),
          for (final setting in fields)
            SettingField(
              key: ValueKey('$id/${setting.key}'),
              setting: setting,
              edits: _edits,
              keepRequired: true,
            ),
        ],
      ),
    );
  }
}
