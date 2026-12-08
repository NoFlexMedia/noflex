// SPDX-License-Identifier: AGPL-3.0-only
//
// A connection's own options (a profile, a folder, tags, a server), drawn
// from how its plugin describes them, so no service is known by name here:
// the route editor, the approve and edit form and a request's Advanced
// section all choose through this.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/fragments/__generated__/acquisition_connection_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/acquisition_option_field_fields.data.gql.dart';
import '../../theme.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import 'admin_widgets.dart';

typedef OptionField = GAcquisitionOptionFieldFields;
typedef OptionChoice = GAcquisitionOptionFieldFields_choices;

/// Chosen values by option key. A key left out, or with no values, is the
/// connection's default.
typedef OptionValues = Map<String, List<String>>;

/// What the options are chosen for: the kinds a route or request is for (a
/// route's empty list is any kind) and its quality (null for either).
typedef OptionScope = ({List<GWorkKind> kinds, bool? uhd});

bool _kindsMeet(Iterable<GWorkKind> offered, List<GWorkKind> wanted) =>
    offered.isEmpty || wanted.isEmpty || offered.any(wanted.contains);

/// Whether a connection fetches in 4K, itself or through a server it
/// fronts.
bool offers4K(GAcquisitionConnectionFields connection) =>
    connection.quality4K || connection.capabilities.contains('QUALITY_4K');

/// Whether [field] is asked about at all for [scope].
bool optionApplies(OptionField field, OptionScope scope) =>
    _kindsMeet(field.kinds, scope.kinds);

bool _choiceFits(OptionChoice choice, OptionScope scope) =>
    _kindsMeet(choice.kinds, scope.kinds) &&
    (choice.quality4K == null ||
        scope.uhd == null ||
        choice.quality4K == scope.uhd);

/// The choices of [field] to offer: those fitting [scope] and, under the
/// option it depends on, the current value's. An unset parent counts as its
/// default; with no default either, nothing narrows them.
List<OptionChoice> visibleChoices(
  OptionField field,
  List<OptionField> fields,
  OptionValues values,
  OptionScope scope, [
  Set<String> seen = const {},
]) {
  final fitting = [
    for (final choice in field.choices)
      if (_choiceFits(choice, scope)) choice,
  ];
  final parentKey = field.dependsOn;
  // A cycle in what a plugin describes must not hang the form.
  if (parentKey == null || seen.contains(field.key)) return fitting;
  final parent = fields.where((f) => f.key == parentKey).firstOrNull;
  if (parent == null) return fitting;
  final current =
      values[parentKey]?.firstOrNull ??
      visibleChoices(parent, fields, values, scope, {
        ...seen,
        field.key,
      }).where((choice) => choice.isDefault).firstOrNull?.value;
  if (current == null) return fitting;
  return [
    for (final choice in fitting)
      if (choice.parent == current) choice,
  ];
}

/// [values] without what no longer fits: after a parent changes, or the
/// kinds or quality do, a choice that isn't offered any more is cleared, so
/// it falls back to the default. Keys [fields] doesn't describe are kept, as
/// a connection that can't be reached describes nothing.
OptionValues settleOptions(
  List<OptionField> fields,
  OptionValues values,
  OptionScope scope,
) {
  var current = values;
  // Clearing a parent can clear its children in turn, a level per pass.
  for (var pass = 0; pass <= fields.length; pass++) {
    var changed = false;
    final next = <String, List<String>>{};
    for (final MapEntry(:key, value: chosen) in current.entries) {
      final field = fields.where((f) => f.key == key).firstOrNull;
      final choosing =
          field != null &&
          field.choices.isNotEmpty &&
          (field.kind == GAcquisitionOptionKind.CHOICE ||
              field.kind == GAcquisitionOptionKind.MULTI_CHOICE);
      if (!choosing) {
        next[key] = chosen;
        continue;
      }
      final offered = {
        for (final choice in visibleChoices(field, fields, current, scope))
          choice.value,
      };
      final kept = [
        for (final value in chosen)
          if (offered.contains(value)) value,
      ];
      if (kept.length != chosen.length) changed = true;
      if (kept.isNotEmpty) next[key] = kept;
    }
    current = next;
    if (!changed) break;
  }
  return current;
}

/// [values] as the API takes them, in key order so equal choices read the
/// same.
ListBuilder<GAcquisitionOptionValueInput> optionInputs(OptionValues values) =>
    ListBuilder([
      for (final key in values.keys.toList()..sort())
        if (values[key]!.isNotEmpty)
          GAcquisitionOptionValueInput(
            (b) => b
              ..key = key
              ..Gvalues = ListBuilder(values[key]!),
          ),
    ]);

/// Whether two sets of choices pick the same, a multi-choice's order aside.
bool sameOptions(OptionValues a, OptionValues b) {
  bool covers(OptionValues x, OptionValues y) => x.entries.every(
    (entry) =>
        entry.value.isEmpty ||
        setEquals(entry.value.toSet(), (y[entry.key] ?? const []).toSet()),
  );
  return covers(a, b) && covers(b, a);
}

/// The options a connection describes, as form fields. Each starts at "Its
/// default", which stays choosable. [extra] joins the single-line fields, for
/// what every connection shares (Search at once).
class AcquisitionOptionsForm extends StatelessWidget {
  const AcquisitionOptionsForm({
    super.key,
    required this.fields,
    required this.values,
    required this.scope,
    required this.onChanged,
    this.extra = const [],
  });

  final List<OptionField> fields;
  final OptionValues values;
  final OptionScope scope;

  /// Called with every value after a change, already settled.
  final ValueChanged<OptionValues> onChanged;
  final List<Widget> extra;

  void _set(String key, List<String> chosen) => onChanged(
    settleOptions(fields, {...values, key: chosen}..removeWhere(_unset), scope),
  );

  static bool _unset(String _, List<String> chosen) => chosen.isEmpty;

  @override
  Widget build(BuildContext context) {
    final shown = [
      for (final field in fields)
        if (optionApplies(field, scope))
          (field: field, choices: visibleChoices(field, fields, values, scope)),
    ];
    final single = <Widget>[];
    final multi = <Widget>[];
    for (final (:field, :choices) in shown) {
      final chosen = values[field.key] ?? const <String>[];
      switch (field.kind) {
        case GAcquisitionOptionKind.CHOICE when choices.isNotEmpty:
          single.add(
            _Described(
              field: field,
              child: AdminSelect<String>(
                label: field.label,
                options: [
                  const NfOption('', 'Its default'),
                  for (final choice in choices)
                    NfOption(
                      choice.value,
                      choice.label,
                      detail: [
                        ?choice.detail,
                        if (choice.isDefault) 'default',
                      ].join(' · '),
                    ),
                ],
                value: chosen.firstOrNull ?? '',
                onChanged: (value) =>
                    _set(field.key, value.isEmpty ? const [] : [value]),
              ),
            ),
          );
        case GAcquisitionOptionKind.SWITCH:
          single.add(
            _Described(
              field: field,
              child: AdminSelect<String>(
                label: field.label,
                options: const [
                  NfOption('', 'Its default'),
                  NfOption('true', 'Yes'),
                  NfOption('false', 'No'),
                ],
                value: chosen.firstOrNull ?? '',
                onChanged: (value) =>
                    _set(field.key, value.isEmpty ? const [] : [value]),
              ),
            ),
          );
        case GAcquisitionOptionKind.TEXT:
          single.add(
            _Described(
              field: field,
              child: _TextOption(
                key: ValueKey(field.key),
                label: field.label,
                value: chosen.firstOrNull ?? '',
                onChanged: (text) => _set(
                  field.key,
                  text.trim().isEmpty ? const [] : [text.trim()],
                ),
              ),
            ),
          );
        case GAcquisitionOptionKind.MULTI_CHOICE when choices.isNotEmpty:
          multi.add(
            _Described(
              field: field,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    field.label,
                    style: nfText(13, weight: 600, color: NfColors.text2),
                  ),
                  const SizedBox(height: 6),
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [
                      for (final choice in choices)
                        NfChip(
                          choice.label,
                          detail: choice.detail,
                          selected: chosen.contains(choice.value),
                          onTap: () => _set(
                            field.key,
                            chosen.contains(choice.value)
                                ? [
                                    for (final value in chosen)
                                      if (value != choice.value) value,
                                  ]
                                : [...chosen, choice.value],
                          ),
                          size: NfChipSize.regular,
                        ),
                    ],
                  ),
                ],
              ),
            ),
          );
        // Nothing to choose from, or a kind this build doesn't know.
        default:
          break;
      }
    }
    single.addAll(extra);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (single.isNotEmpty)
          AdminColumns(minWidth: 160, gap: 10, children: single),
        for (final block in multi) ...[const SizedBox(height: 12), block],
      ],
    );
  }
}

/// A field with its plugin's line about it beneath.
class _Described extends StatelessWidget {
  const _Described({required this.field, required this.child});
  final OptionField field;
  final Widget child;

  @override
  Widget build(BuildContext context) => switch (field.description) {
    final about? when about.isNotEmpty => Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [child, FieldNote(about)],
    ),
    _ => child,
  };
}

/// A free-text option, holding its own controller so typing keeps its place.
class _TextOption extends StatefulWidget {
  const _TextOption({
    super.key,
    required this.label,
    required this.value,
    required this.onChanged,
  });

  final String label;
  final String value;
  final ValueChanged<String> onChanged;

  @override
  State<_TextOption> createState() => _TextOptionState();
}

class _TextOptionState extends State<_TextOption> {
  late final _controller = TextEditingController(text: widget.value);

  @override
  void didUpdateWidget(_TextOption old) {
    super.didUpdateWidget(old);
    // Cleared from outside, as when the connection changes.
    if (widget.value.isEmpty && _controller.text.trim().isNotEmpty) {
      scheduleMicrotask(_controller.clear);
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => NfField(
    controller: _controller,
    label: widget.label,
    hint: 'Its default',
    autocorrect: false,
    onChanged: widget.onChanged,
  );
}
