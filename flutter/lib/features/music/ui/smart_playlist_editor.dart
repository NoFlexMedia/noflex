// SPDX-License-Identifier: AGPL-3.0-only
//
// A smart playlist's rules: conditions on what music is sorted by (genre,
// mood, style, artist, year, release type, quality, plays, rating, when it
// was added or last played), all or any of them, an order and a limit. The
// tracks matching show beneath as the rules change.

import 'dart:async';
import 'dart:convert';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/create_smart_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/music_rule_preview.req.gql.dart';
import '../../../graphql/queries/__generated__/update_smart_playlist.req.gql.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_field.dart';
import '../../../widgets/nf_overlays.dart';
import '../music_models.dart';
import 'music_discovery.dart';
import '../music_service.dart';
import 'track_row.dart';

/// What a rule's values are typed as.
enum RuleInput { pick, choice, text, number, stars, none }

typedef FacetSpec = ({
  GWorkFacet facet,
  String label,
  RuleInput input,
  String hint,
  List<(String, String)> choices,
});

FacetSpec _spec(
  GWorkFacet facet,
  String label,
  RuleInput input, {
  String hint = '',
  List<(String, String)> choices = const [],
}) => (facet: facet, label: label, input: input, hint: hint, choices: choices);

/// The facets music is sorted by, as the editor offers them.
final musicFacets = [
  _spec(GWorkFacet.GENRE, 'Genre', RuleInput.pick),
  _spec(GWorkFacet.MOOD, 'Mood', RuleInput.pick),
  _spec(GWorkFacet.STYLE, 'Style', RuleInput.pick),
  _spec(GWorkFacet.ARTIST, 'Artist', RuleInput.text, hint: 'An artist’s name'),
  _spec(GWorkFacet.TITLE, 'Title', RuleInput.text, hint: 'Words in it'),
  _spec(GWorkFacet.YEARS, 'Year', RuleInput.text, hint: '1990-1999'),
  _spec(
    GWorkFacet.ALBUM_TYPE,
    'Release type',
    RuleInput.choice,
    choices: const [
      ('album', 'Album'),
      ('ep', 'EP'),
      ('single', 'Single'),
      ('compilation', 'Compilation'),
      ('live', 'Live'),
      ('soundtrack', 'Soundtrack'),
      ('remix', 'Remix'),
    ],
  ),
  _spec(
    GWorkFacet.AUDIO_QUALITY,
    'Quality',
    RuleInput.choice,
    choices: const [
      ('lossy', 'Lossy'),
      ('lossless', 'Lossless'),
      ('hires', 'Hi-res'),
    ],
  ),
  _spec(
    GWorkFacet.MIN_PLAYS,
    'Played at least',
    RuleInput.number,
    hint: 'times',
  ),
  _spec(
    GWorkFacet.PLAYED_WITHIN_DAYS,
    'Played within',
    RuleInput.number,
    hint: 'days',
  ),
  _spec(GWorkFacet.MIN_USER_RATING, 'Rated at least', RuleInput.stars),
  _spec(
    GWorkFacet.ADDED_WITHIN_DAYS,
    'Added within',
    RuleInput.number,
    hint: 'days',
  ),
  _spec(GWorkFacet.FAVORITE, 'Is a favorite', RuleInput.none),
];

FacetSpec? specOf(GWorkFacet facet) =>
    musicFacets.where((spec) => spec.facet == facet).firstOrNull;

/// One condition as the editor holds it.
class EditableRule {
  const EditableRule({
    required this.facet,
    this.match = GMatchMode.ANY,
    this.values = const [],
  });

  final GWorkFacet facet;

  /// ANY reads as "is", NONE as "is not".
  final GMatchMode match;
  final List<String> values;

  EditableRule copyWith({
    GWorkFacet? facet,
    GMatchMode? match,
    List<String>? values,
  }) => EditableRule(
    facet: facet ?? this.facet,
    match: match ?? this.match,
    values: values ?? this.values,
  );

  bool get complete =>
      specOf(facet)?.input == RuleInput.none || values.isNotEmpty;
}

/// `MinUserRating` → `MIN_USER_RATING`: the server keeps a smart
/// playlist's rules in its own names.
String screaming(String name) => name
    .replaceAllMapped(RegExp('([a-z0-9])([A-Z])'), (m) => '${m[1]}_${m[2]}')
    .toUpperCase();

/// A smart playlist's stored `smartRules`, read back into the editor:
/// its top group's conditions on facets the editor knows, whether all or
/// any must hold, the order and the limit.
({List<EditableRule> rules, GMatchMode match, GSortOrder? sort, int? limit})
readStoredRules(Object? stored) {
  var value = stored;
  if (value is String) {
    try {
      value = jsonDecode(value);
    } on FormatException {
      value = null;
    }
  }
  final json = value is Map ? value : const {};
  final group = json['rules'] is Map ? json['rules'] as Map : const {};
  GMatchMode mode(Object? name) {
    final text = screaming('${name ?? 'Any'}');
    return GMatchMode.values.where((m) => m.name == text).firstOrNull ??
        GMatchMode.ANY;
  }

  final rules = <EditableRule>[];
  for (final rule in group['rules'] as List? ?? const []) {
    if (rule is! Map) continue;
    final name = screaming('${rule['facet'] ?? ''}');
    final facet = GWorkFacet.values.where((f) => f.name == name).firstOrNull;
    if (facet == null || specOf(facet) == null) continue;
    rules.add(
      EditableRule(
        facet: facet,
        match: mode(rule['mode'] ?? rule['match']),
        values: [for (final v in rule['values'] as List? ?? const []) '$v'],
      ),
    );
  }
  final sortName = json['sort'] == null ? null : screaming('${json['sort']}');
  return (
    rules: rules,
    match: group.isEmpty
        ? GMatchMode.ALL
        : mode(group['mode'] ?? group['match']),
    sort: GSortOrder.values.where((s) => s.name == sortName).firstOrNull,
    limit: (json['limit'] as num?)?.toInt(),
  );
}

/// The editor's rules as the server takes them; incomplete ones are left
/// out.
GWorkRuleGroupInput rulesInput(List<EditableRule> rules, GMatchMode match) =>
    GWorkRuleGroupInput(
      (b) => b
        ..match = match
        ..rules = ListBuilder([
          for (final rule in rules)
            if (rule.complete)
              GWorkRuleInput(
                (r) => r
                  ..facet = rule.facet
                  ..match = rule.match
                  ..Gvalues = ListBuilder(
                    specOf(rule.facet)?.input == RuleInput.none
                        ? const ['1']
                        : rule.values,
                  ),
              ),
        ]),
    );

const _sorts = {
  GSortOrder.RANDOM: 'Random',
  GSortOrder.TITLE_ASC: 'Title',
  GSortOrder.DATE_ADDED_DESC: 'Recently added',
  GSortOrder.YEAR_DESC: 'Newest',
  GSortOrder.YEAR_ASC: 'Oldest',
};

const _limits = [null, 25, 50, 100, 250, 500];

class SmartPlaylistEditor extends StatefulWidget {
  const SmartPlaylistEditor({
    super.key,
    this.playlistId,
    this.title,
    this.stored,
  });

  /// The playlist whose rules change; null makes a new one.
  final String? playlistId;
  final String? title;
  final Object? stored;

  @override
  State<SmartPlaylistEditor> createState() => _SmartPlaylistEditorState();
}

class _SmartPlaylistEditorState extends State<SmartPlaylistEditor> {
  late final _read = readStoredRules(widget.stored);
  late final _title = TextEditingController(text: widget.title ?? '');
  late final _rules = signal<List<EditableRule>>(
    _read.rules.isEmpty
        ? const [EditableRule(facet: GWorkFacet.GENRE)]
        : _read.rules,
  );
  late final _match = signal(_read.match);
  late final _sort = signal(_read.sort ?? GSortOrder.RANDOM);
  late final _limit = signal<int?>(_read.limit);
  final _preview = signal<List<MusicTrack>>(const []);
  final _previewing = signal(false);
  final _saving = signal(false);
  final _hasTitle = signal(false);
  Timer? _debounce;
  var _asked = 0;
  late final void Function() _stop;

  @override
  void initState() {
    super.initState();
    _hasTitle.value = _title.text.trim().isNotEmpty;
    _stop = effect(() {
      _rules.value;
      _match.value;
      _sort.value;
      _limit.value;
      untracked(_schedulePreview);
    });
  }

  @override
  void dispose() {
    _stop();
    _debounce?.cancel();
    _title.dispose();
    super.dispose();
  }

  void _schedulePreview() {
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 350), _runPreview);
  }

  Future<void> _runPreview() async {
    final asked = ++_asked;
    final rules = _rules.peek().where((r) => r.complete).toList();
    if (rules.isEmpty) {
      _preview.value = const [];
      return;
    }
    _previewing.value = true;
    try {
      final data = await getIt<GraphqlService>().run(
        GMusicRulePreviewReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.rules = rulesInput(rules, _match.peek()).toBuilder()
            ..vars.sort = _sort.peek()
            ..vars.first = _limit.peek() == null
                ? 50
                : _limit.peek()!.clamp(1, 50),
        ),
      );
      if (asked != _asked || !mounted) return;
      _preview.value = [
        for (final node in data.works.nodes) MusicTrack.of(node),
      ];
    } on Exception {
      if (asked == _asked) _preview.value = const [];
    } finally {
      if (asked == _asked && mounted) _previewing.value = false;
    }
  }

  void _setRule(int index, EditableRule rule) {
    final next = [..._rules.peek()];
    next[index] = rule;
    _rules.value = next;
  }

  Future<void> _chooseFacet(int index) async {
    final facet = await pickOption<GWorkFacet>(
      title: 'Where',
      selected: _rules.peek()[index].facet,
      options: [
        for (final spec in musicFacets) NfOption(spec.facet, spec.label),
      ],
    );
    if (facet != null) _setRule(index, EditableRule(facet: facet));
  }

  Future<void> _chooseValues(int index) async {
    final rule = _rules.peek()[index];
    final spec = specOf(rule.facet);
    if (spec == null) return;
    switch (spec.input) {
      case RuleInput.none:
        return;
      case RuleInput.pick || RuleInput.choice:
        final choices = spec.input == RuleInput.choice
            ? spec.choices
            : [
                for (final value
                    in await getIt<ToastService>().attempt(
                          () => musicFacetValues(rule.facet),
                        ) ??
                        const <({String value, String label})>[])
                  (value.value, value.label),
              ];
        if (choices.isEmpty) {
          getIt<ToastService>().show('Nothing in your music has one yet.');
          return;
        }
        final picked = await pickOption<String>(
          title: spec.label,
          options: [
            for (final (value, label) in choices.take(80))
              NfOption(
                value,
                label,
                leading: Icon(
                  rule.values.contains(value)
                      ? PhosphorIconsFill.checkSquare
                      : PhosphorIconsRegular.square,
                  size: 18,
                ),
              ),
          ],
        );
        if (picked == null) return;
        final values = rule.values.contains(picked)
            ? (rule.values.where((v) => v != picked).toList())
            : [...rule.values, picked];
        _setRule(index, rule.copyWith(values: values));
      case RuleInput.stars:
        final stars = await pickOption<int>(
          title: spec.label,
          options: [
            for (var n = 1; n <= 5; n++) NfOption(n, '★' * n + '☆' * (5 - n)),
          ],
        );
        if (stars != null) {
          _setRule(index, rule.copyWith(values: ['${stars * 2}']));
        }
      case RuleInput.text || RuleInput.number:
        break;
    }
  }

  String _valuesLabel(EditableRule rule, FacetSpec spec) {
    if (rule.values.isEmpty) return 'Choose…';
    if (spec.input == RuleInput.stars) {
      final n = ((double.tryParse(rule.values.first) ?? 0) / 2).round();
      return '★' * n;
    }
    final labels = {for (final (v, l) in spec.choices) v: l};
    return rule.values.map((v) => labels[v] ?? v).join(', ');
  }

  Future<void> _save() async {
    final rules = _rules.peek().where((r) => r.complete).toList();
    if (rules.isEmpty) {
      getIt<ToastService>().show('Add a rule first.');
      return;
    }
    final title = _title.text.trim();
    if (widget.playlistId == null && title.isEmpty) {
      getIt<ToastService>().show('Give it a title.');
      return;
    }
    _saving.value = true;
    final graphql = getIt<GraphqlService>();
    final input = rulesInput(rules, _match.peek());
    final limit = _limit.peek();
    final done = await getIt<ToastService>().attempt(
      () async {
        final id = widget.playlistId;
        if (id == null) {
          await graphql.run(
            GCreateSmartPlaylistReq(
              (b) => b.vars
                ..title = title
                ..rules = input.toBuilder()
                ..sort = _sort.peek()
                ..limit = limit,
            ),
          );
        } else {
          await graphql.run(
            GUpdateSmartPlaylistReq(
              (b) => b.vars
                ..id = id
                ..rules = input.toBuilder()
                ..sort = _sort.peek()
                ..limit = limit
                ..clearLimit = limit == null,
            ),
          );
        }
        return true;
      },
      success: widget.playlistId == null
          ? 'Smart playlist created'
          : 'Rules saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (done == true) Navigator.of(context).pop(true);
  }

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return Scaffold(
      appBar: AppBar(
        backgroundColor: Colors.transparent,
        surfaceTintColor: Colors.transparent,
        foregroundColor: NfColors.text,
        title: Text(
          widget.playlistId == null ? 'New smart playlist' : 'Edit rules',
          style: NfType.sectionTitle,
        ),
        actions: [
          Padding(
            padding: EdgeInsets.only(right: gutter),
            child: SignalBuilder(
              builder: (context) => NfButton(
                label: 'Save',
                style: NfButtonStyle.primary,
                busy: _saving.value,
                onPressed: widget.playlistId == null && !_hasTitle.value
                    ? null
                    : () => unawaited(_save()),
              ),
            ),
          ),
        ],
      ),
      body: SignalBuilder(
        builder: (context) {
          final rules = _rules.value;
          final preview = _preview.value;
          final complete = rules.where((r) => r.complete).length;
          return ListView(
            padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 120),
            children: [
              if (widget.playlistId == null) ...[
                NfField(
                  controller: _title,
                  voice: true,
                  label: 'Title',
                  hint: 'Late-night favorites',
                  autofocus: true,
                  onChanged: (value) =>
                      _hasTitle.value = value.trim().isNotEmpty,
                ),
                const SizedBox(height: 18),
              ],
              Row(
                children: [
                  Text('Tracks where ', style: NfType.small),
                  NfChip(
                    _match.value == GMatchMode.ANY ? 'any' : 'all',
                    size: NfChipSize.regular,
                    onTap: () => _match.value = _match.value == GMatchMode.ANY
                        ? GMatchMode.ALL
                        : GMatchMode.ANY,
                  ),
                  Text(' of these hold', style: NfType.small),
                ],
              ),
              const SizedBox(height: 10),
              for (final (index, rule) in rules.indexed)
                _RuleRow(
                  rule: rule,
                  spec: specOf(rule.facet)!,
                  valuesLabel: _valuesLabel(rule, specOf(rule.facet)!),
                  onFacet: () => unawaited(_chooseFacet(index)),
                  onMatch: () => _setRule(
                    index,
                    rule.copyWith(
                      match: rule.match == GMatchMode.NONE
                          ? GMatchMode.ANY
                          : GMatchMode.NONE,
                    ),
                  ),
                  onValues: () => unawaited(_chooseValues(index)),
                  onText: (text) => _setRule(
                    index,
                    rule.copyWith(
                      values: text.trim().isEmpty ? const [] : [text.trim()],
                    ),
                  ),
                  onRemove: rules.length == 1
                      ? null
                      : () => _rules.value = [
                          for (final (i, each) in rules.indexed)
                            if (i != index) each,
                        ],
                ),
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton.icon(
                  onPressed: () => _rules.value = [
                    ...rules,
                    const EditableRule(facet: GWorkFacet.GENRE),
                  ],
                  icon: const Icon(PhosphorIconsRegular.plus, size: 16),
                  label: const Text('Add a rule'),
                ),
              ),
              const SizedBox(height: 10),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  Text('Order', style: NfType.small),
                  NfChip(
                    _sorts[_sort.value] ?? _sort.value.name,
                    icon: PhosphorIconsRegular.sortAscending,
                    size: NfChipSize.regular,
                    onTap: () => unawaited(() async {
                      final sort = await pickOption<GSortOrder>(
                        title: 'Order',
                        selected: _sort.peek(),
                        options: [
                          for (final MapEntry(:key, :value) in _sorts.entries)
                            NfOption(key, value),
                        ],
                      );
                      if (sort != null) _sort.value = sort;
                    }()),
                  ),
                  Text('Limit', style: NfType.small),
                  NfChip(
                    _limit.value == null
                        ? 'No limit'
                        : '${_limit.value} tracks',
                    size: NfChipSize.regular,
                    onTap: () => unawaited(() async {
                      final limit = await pickOption<int>(
                        title: 'Limit',
                        selected: _limit.peek() ?? 0,
                        options: [
                          for (final n in _limits)
                            NfOption(
                              n ?? 0,
                              n == null ? 'No limit' : '$n tracks',
                            ),
                        ],
                      );
                      if (limit != null) {
                        _limit.value = limit == 0 ? null : limit;
                      }
                    }()),
                  ),
                ],
              ),
              const SizedBox(height: 22),
              Row(
                children: [
                  Expanded(
                    child: Text(
                      complete == 0
                          ? 'Matching tracks show here'
                          : preview.isEmpty && !_previewing.value
                          ? 'Nothing matches yet'
                          : 'Matching now',
                      style: nfText(16, weight: 650),
                    ),
                  ),
                  if (_previewing.value)
                    const SizedBox.square(
                      dimension: 16,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    ),
                ],
              ),
              const SizedBox(height: 6),
              // A tap hears what matches, from that track on, without
              // saving first.
              for (final track in preview)
                TrackRow(
                  track: track,
                  showArt: true,
                  onTap: () => unawaited(
                    getIt<MusicService>().playSource(
                      worksSource([for (final each in preview) each.id]),
                      startWorkId: track.id,
                    ),
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

class _RuleRow extends StatefulWidget {
  const _RuleRow({
    required this.rule,
    required this.spec,
    required this.valuesLabel,
    required this.onFacet,
    required this.onMatch,
    required this.onValues,
    required this.onText,
    this.onRemove,
  });

  final EditableRule rule;
  final FacetSpec spec;
  final String valuesLabel;
  final VoidCallback onFacet;
  final VoidCallback onMatch;
  final VoidCallback onValues;
  final ValueChanged<String> onText;
  final VoidCallback? onRemove;

  @override
  State<_RuleRow> createState() => _RuleRowState();
}

class _RuleRowState extends State<_RuleRow> {
  late final _text = TextEditingController(
    text: widget.rule.values.firstOrNull ?? '',
  );

  @override
  void didUpdateWidget(_RuleRow old) {
    super.didUpdateWidget(old);
    if (old.rule.facet != widget.rule.facet) _text.text = '';
  }

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final spec = widget.spec;
    final typed =
        spec.input == RuleInput.text || spec.input == RuleInput.number;
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: NfColors.surface2,
          borderRadius: BorderRadius.circular(NfRadii.m),
        ),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(12, 10, 4, 10),
          child: Row(
            children: [
              Expanded(
                child: Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    NfChip(
                      spec.label,
                      size: NfChipSize.regular,
                      onTap: widget.onFacet,
                    ),
                    if (spec.input == RuleInput.pick ||
                        spec.input == RuleInput.choice ||
                        spec.input == RuleInput.text)
                      NfChip(
                        widget.rule.match == GMatchMode.NONE ? 'is not' : 'is',
                        size: NfChipSize.regular,
                        onTap: widget.onMatch,
                      ),
                    if (typed)
                      SizedBox(
                        width: 180,
                        child: NfField(
                          controller: _text,
                          voice: spec.input != RuleInput.number,
                          hint: spec.hint,
                          keyboardType: spec.input == RuleInput.number
                              ? TextInputType.number
                              : null,
                          onChanged: widget.onText,
                        ),
                      )
                    else if (spec.input != RuleInput.none)
                      NfChip(
                        widget.valuesLabel,
                        size: NfChipSize.regular,
                        selected: widget.rule.values.isNotEmpty,
                        onTap: widget.onValues,
                      ),
                    if (spec.input == RuleInput.number && spec.hint.isNotEmpty)
                      Text(spec.hint, style: NfType.small),
                  ],
                ),
              ),
              if (widget.onRemove != null)
                NfIconButton(
                  icon: PhosphorIconsRegular.x,
                  label: 'Remove this rule',
                  size: 36,
                  iconSize: 16,
                  color: NfColors.text2,
                  onPressed: widget.onRemove,
                ),
            ],
          ),
        ),
      ),
    );
  }
}
