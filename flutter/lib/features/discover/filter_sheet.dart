// SPDX-License-Identifier: AGPL-3.0-only
//
// Every filter Discover has, as the web's `FilterSheet` lays them out:
// applied as they change, so the grid behind follows. A sheet along the
// right edge once there's room, a bottom sheet on a phone.

import 'dart:async';

import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../utils/images.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_press.dart';
import '../../widgets/nf_state.dart';
import '../admin/admin_widgets.dart';
import 'discover_filter.dart';
import 'requests.dart';

/// Opens the sheet over [filter], which it changes in place.
Future<void> openFilterSheet({
  required Signal<DiscoverFilter> filter,
  required ReadonlySignal<int?> total,
  required ReadonlySignal<bool> loading,
}) => getIt<NavService>().openSideSheet<void>(
  (context) => FilterSheet(filter: filter, total: total, loading: loading),
);

String titleCount(int count) =>
    '${thousands(count)} ${count == 1 ? 'title' : 'titles'}';

/// [n] with thousands separated, as the web's `toLocaleString` writes it.
String thousands(int n) =>
    n.toString().replaceAllMapped(RegExp(r'\B(?=(\d{3})+(?!\d))'), (_) => ',');

class FilterSheet extends StatefulWidget {
  const FilterSheet({
    super.key,
    required this.filter,
    required this.total,
    required this.loading,
  });

  final Signal<DiscoverFilter> filter;
  final ReadonlySignal<int?> total;
  final ReadonlySignal<bool> loading;

  @override
  State<FilterSheet> createState() => _FilterSheetState();
}

class _FilterSheetState extends State<FilterSheet> {
  final _genres = signal<List<Choice>?>(null);
  final _services = signal<List<Choice>?>(null);
  final _languages = signal<List<Choice>>(const []);
  final _allServices = signal(false);
  final _rating = signal<double?>(null);
  final _votes = TextEditingController();
  final _minRuntime = TextEditingController();
  final _maxRuntime = TextEditingController();
  GWorkKind? _loadedFor;
  Timer? _typing;

  DiscoverFilter get _filter => widget.filter.value;
  set _filter(DiscoverFilter next) => widget.filter.value = next;

  @override
  void initState() {
    super.initState();
    _votes.text = _filter.minVotes?.toString() ?? '';
    _minRuntime.text = _filter.minRuntime?.toString() ?? '';
    _maxRuntime.text = _filter.maxRuntime?.toString() ?? '';
    unawaited(_load());
    unawaited(
      getIt<DiscoverChoices>()
          .fetch(_filter.kind, GDiscoverFacet.LANGUAGE)
          .then((list) {
            if (mounted) _languages.value = list;
          }, onError: (Object _) {}),
    );
  }

  @override
  void dispose() {
    _typing?.cancel();
    _votes.dispose();
    _minRuntime.dispose();
    _maxRuntime.dispose();
    super.dispose();
  }

  /// The lists that differ by kind: genres and services.
  Future<void> _load() async {
    final kind = _filter.kind;
    if (_loadedFor == kind) return;
    _loadedFor = kind;
    batch(() {
      _genres.value = null;
      _services.value = null;
    });
    final choices = getIt<DiscoverChoices>();
    for (final (facet, into) in [
      (GDiscoverFacet.GENRE, _genres),
      (GDiscoverFacet.STREAMING_SERVICE, _services),
    ]) {
      unawaited(
        choices.fetch(kind, facet).then((list) {
          if (mounted && _filter.kind == kind) into.value = list;
        }, onError: (Object _) {}),
      );
    }
  }

  int? _whole(String text, int max) {
    final n = int.tryParse(text.trim());
    return n == null || n <= 0 ? null : n.clamp(1, max);
  }

  // Typed numbers apply once typing pauses, not at every digit.
  void _typed(VoidCallback apply) {
    _typing?.cancel();
    _typing = Timer(const Duration(milliseconds: 600), apply);
  }

  Future<void> _pickDate({required bool from}) async {
    final current = from ? _filter.from : _filter.to;
    final picked = await showDatePicker(
      context: context,
      initialDate: DateTime.tryParse(current ?? '') ?? DateTime.now(),
      firstDate: DateTime(1874),
      lastDate: DateTime(DateTime.now().year + 10),
    );
    if (picked == null || !mounted) return;
    final day = picked.toIso8601String().substring(0, 10);
    _filter = from ? _filter.copyWith(from: day) : _filter.copyWith(to: day);
  }

  Future<void> _pickLanguage() async {
    final picked = await pickOption<String>(
      title: 'Original language',
      selected: _filter.language ?? '',
      options: [
        const NfOption('', 'Any language'),
        for (final language in _languages.value)
          NfOption(language.id, language.name),
      ],
    );
    if (picked == null || !mounted) return;
    _filter = picked.isEmpty
        ? _filter.copyWith(clearLanguage: true)
        : _filter.copyWith(language: picked);
  }

  Future<void> _pickSort() async {
    final picked = await pickOption<DiscoverSort>(
      title: 'Sort by',
      selected: _filter.sort,
      options: [
        for (final sort in DiscoverSort.values) NfOption(sort, sort.label),
      ],
    );
    if (picked != null && mounted) _filter = _filter.copyWith(sort: picked);
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final filter = widget.filter.value;
      if (_loadedFor != filter.kind) {
        WidgetsBinding.instance.addPostFrameCallback((_) => _load());
      }
      final total = widget.total.value;
      final region = getIt<RequestsService>().status.value?.region;
      final choices = getIt<DiscoverChoices>();
      final services = _services.value;
      final shownServices = services == null
          ? null
          : _allServices.value
          ? services
          : services.take(15).toList();
      final rating = _rating.value ?? filter.minRating ?? 0;
      final language = filter.language == null
          ? 'Any language'
          : choices
                    .of(filter.kind, GDiscoverFacet.LANGUAGE, filter.language!)
                    ?.name ??
                filter.language!;
      final sections = <Widget>[
        _Section(
          title: 'Show',
          child: AdminSegments<GWorkKind>(
            items: const [
              (GWorkKind.MOVIE, 'Films'),
              (GWorkKind.SERIES, 'Series'),
            ],
            value: filter.kind,
            onChanged: (kind) {
              if (kind == filter.kind) return;
              // Genre and service ids differ between kinds.
              _filter = filter.copyWith(
                kind: kind,
                lists: {
                  ...filter.lists,
                  FilterList.genres: const [],
                  FilterList.services: const [],
                },
              );
            },
          ),
        ),
        _Section(
          title: 'Sort by',
          child: Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              NfButton(
                label: filter.sort.label,
                size: NfButtonSize.small,
                icon: const Icon(PhosphorIconsRegular.caretDown),
                onPressed: () => unawaited(_pickSort()),
              ),
              NfButton(
                label: filter.sort.direction(ascending: filter.ascending),
                size: NfButtonSize.small,
                style: NfButtonStyle.ghost,
                icon: Icon(
                  filter.ascending
                      ? PhosphorIconsRegular.arrowUp
                      : PhosphorIconsRegular.arrowDown,
                ),
                onPressed: () =>
                    _filter = filter.copyWith(ascending: !filter.ascending),
              ),
            ],
          ),
        ),
        _Section(
          title: 'Genres',
          trailing: filter.ids(FilterList.genres).length > 1
              ? AdminSegments<bool>(
                  items: const [(false, 'Any'), (true, 'All')],
                  value: filter.allGenres,
                  onChanged: (all) => _filter = filter.copyWith(allGenres: all),
                )
              : null,
          child: Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              if (_genres.value case final genres?)
                for (final genre in genres)
                  NfChip(
                    genre.name,
                    selected: filter.ids(FilterList.genres).contains(genre.id),
                    onTap: () =>
                        _filter = filter.toggle(FilterList.genres, genre.id),
                    size: NfChipSize.regular,
                  )
              else
                for (var i = 0; i < 10; i++)
                  const NfSkeleton(width: 84, height: 36, radius: NfRadii.pill),
            ],
          ),
        ),
        _Section(
          title: filter.isSeries ? 'First aired' : 'Released',
          child: Row(
            children: [
              Expanded(
                child: _DateButton(
                  label: 'From',
                  value: filter.from,
                  onTap: () => unawaited(_pickDate(from: true)),
                  onClear: () => _filter = filter.copyWith(clearFrom: true),
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: _DateButton(
                  label: 'To',
                  value: filter.to,
                  onTap: () => unawaited(_pickDate(from: false)),
                  onClear: () => _filter = filter.copyWith(clearTo: true),
                ),
              ),
            ],
          ),
        ),
        _Section(
          title: 'Rating',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                rating > 0
                    ? 'At least ${_tenths(rating)} out of 10'
                    : 'Any rating',
                style: NfType.small,
              ),
              Slider(
                value: rating,
                max: 9.5,
                divisions: 19,
                label: _tenths(rating),
                onChanged: (value) => _rating.value = value,
                onChangeEnd: (value) {
                  _rating.value = null;
                  _filter = value > 0
                      ? filter.copyWith(minRating: value)
                      : filter.copyWith(clearRating: true);
                },
              ),
              NfField(
                controller: _votes,
                label: 'At least this many votes',
                hint: 'Any number',
                keyboardType: TextInputType.number,
                inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                onChanged: (text) => _typed(() {
                  final votes = _whole(text, 100000);
                  _filter = votes == null
                      ? _filter.copyWith(clearVotes: true)
                      : _filter.copyWith(minVotes: votes);
                }),
              ),
            ],
          ),
        ),
        _Section(
          title: filter.isSeries ? 'Episode runtime' : 'Runtime',
          child: Row(
            children: [
              for (final (index, (controller, label)) in [
                (_minRuntime, 'Shortest, in minutes'),
                (_maxRuntime, 'Longest, in minutes'),
              ].indexed) ...[
                if (index > 0) const SizedBox(width: 10),
                Expanded(
                  child: NfField(
                    controller: controller,
                    label: label,
                    hint: 'Any',
                    keyboardType: TextInputType.number,
                    inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                    onChanged: (text) => _typed(() {
                      final minutes = _whole(text, 1000);
                      _filter = index == 0
                          ? minutes == null
                                ? _filter.copyWith(clearMinRuntime: true)
                                : _filter.copyWith(minRuntime: minutes)
                          : minutes == null
                          ? _filter.copyWith(clearMaxRuntime: true)
                          : _filter.copyWith(maxRuntime: minutes);
                    }),
                  ),
                ),
              ],
            ],
          ),
        ),
        _Section(
          title: 'Original language',
          child: Align(
            alignment: Alignment.centerLeft,
            child: NfButton(
              label: language,
              size: NfButtonSize.small,
              icon: const Icon(PhosphorIconsRegular.caretDown),
              onPressed: () => unawaited(_pickLanguage()),
            ),
          ),
        ),
        _Section(
          title: 'Streaming on',
          trailing: region == null
              ? null
              : Text('In ${regionName(region)}', style: NfType.caption),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Wrap(
                spacing: 10,
                runSpacing: 10,
                children: [
                  if (shownServices case final list?)
                    for (final service in list)
                      _ServiceToggle(
                        service: service,
                        on: filter
                            .ids(FilterList.services)
                            .contains(service.id),
                        onTap: () => _filter = filter.toggle(
                          FilterList.services,
                          service.id,
                        ),
                      )
                  else
                    for (var i = 0; i < 10; i++)
                      const NfSkeleton(width: 52, height: 52, radius: 12),
                ],
              ),
              if ((services?.length ?? 0) > 15) ...[
                const SizedBox(height: 8),
                NfButton(
                  label: _allServices.value
                      ? 'Show fewer'
                      : 'Show all ${services!.length}',
                  size: NfButtonSize.small,
                  style: NfButtonStyle.ghost,
                  onPressed: () => _allServices.value = !_allServices.value,
                ),
              ],
            ],
          ),
        ),
        _Section(
          title: 'Studios',
          child: ChoiceSearch(
            filter: widget.filter,
            list: FilterList.studios,
            hint: 'Find a studio',
            featured: true,
          ),
        ),
        if (filter.isSeries)
          _Section(
            title: 'Networks',
            child: ChoiceSearch(
              filter: widget.filter,
              list: FilterList.networks,
              hint: 'Find a network',
              featured: true,
            ),
          ),
        _Section(
          title: 'Keywords',
          child: ChoiceSearch(
            filter: widget.filter,
            list: FilterList.keywords,
            hint: 'Time travel, heist, based on a novel…',
          ),
        ),
      ];
      // A phone's sheet leaves the grid peeking above it, as the web's does.
      final compact = context.windowClass.isCompact;
      return ConstrainedBox(
        constraints: BoxConstraints(
          maxHeight: compact
              ? MediaQuery.sizeOf(context).height * 0.86
              : double.infinity,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(22, 20, 12, 8),
              child: Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text('Filters', style: NfType.sectionTitle),
                        if (total != null)
                          Text(titleCount(total), style: NfType.small),
                      ],
                    ),
                  ),
                  NfIconButton(
                    icon: PhosphorIconsRegular.x,
                    label: 'Close',
                    onPressed: () => Navigator.of(context).pop(),
                  ),
                ],
              ),
            ),
            Flexible(
              child: ListView.separated(
                shrinkWrap: true,
                padding: const EdgeInsets.fromLTRB(22, 8, 22, 20),
                itemCount: sections.length,
                separatorBuilder: (_, _) => const SizedBox(height: 24),
                itemBuilder: (_, index) => sections[index],
              ),
            ),
            const Divider(height: 1, color: NfColors.line),
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 12, 16, 14),
              child: Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  NfButton(
                    label: 'Clear all',
                    style: NfButtonStyle.ghost,
                    onPressed: () {
                      _votes.clear();
                      _minRuntime.clear();
                      _maxRuntime.clear();
                      _filter = filter.cleared;
                    },
                  ),
                  const SizedBox(width: 8),
                  NfButton(
                    label: total == null
                        ? 'Show titles'
                        : total == 0
                        ? 'No titles match'
                        : 'Show ${titleCount(total)}',
                    style: NfButtonStyle.primary,
                    busy: widget.loading.value,
                    onPressed: () => Navigator.of(context).pop(),
                  ),
                ],
              ),
            ),
          ],
        ),
      );
    },
  );
}

String _tenths(double value) =>
    value == value.roundToDouble() ? '${value.round()}' : '$value';

/// A region's English name; the code where it isn't one this knows.
String regionName(String code) =>
    getIt<DiscoverChoices>()
        .of(GWorkKind.MOVIE, GDiscoverFacet.REGION, code)
        ?.name ??
    code;

class _Section extends StatelessWidget {
  const _Section({required this.title, required this.child, this.trailing});

  final String title;
  final Widget child;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Row(
        children: [
          Expanded(child: Text(title.toUpperCase(), style: NfType.eyebrow)),
          ?trailing,
        ],
      ),
      const SizedBox(height: 10),
      child,
    ],
  );
}

class _DateButton extends StatelessWidget {
  const _DateButton({
    required this.label,
    required this.value,
    required this.onTap,
    required this.onClear,
  });

  final String label;
  final String? value;
  final VoidCallback onTap;
  final VoidCallback onClear;

  @override
  Widget build(BuildContext context) {
    final day = DateTime.tryParse(value ?? '');
    return Material(
      color: NfColors.surface,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(NfRadii.m),
        side: const BorderSide(color: NfColors.line),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(12, 8, 4, 8),
          child: Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(label, style: NfType.caption),
                    Text(
                      day == null
                          ? 'Any'
                          : MaterialLocalizations.of(context)
                                .formatMediumDate(day),
                      style: nfText(14, weight: 550),
                    ),
                  ],
                ),
              ),
              if (day != null)
                NfIconButton(
                  icon: PhosphorIconsRegular.x,
                  label: 'Clear $label',
                  size: 32,
                  onPressed: onClear,
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _ServiceToggle extends StatelessWidget {
  const _ServiceToggle({
    required this.service,
    required this.on,
    required this.onTap,
  });

  final Choice service;
  final bool on;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final url = service.imageUrl;
    final absolute = url == null ? null : getIt<TokenStore>().absolute(url);
    return Tooltip(
      message: service.name,
      child: Semantics(
        button: true,
        selected: on,
        label: service.name,
        child: NfPressable(
          builder: (context, onPress) => GestureDetector(
            onTap: onTap,
            onTapDown: (_) => onPress(true),
            onTapUp: (_) => onPress(false),
            onTapCancel: () => onPress(false),
            child: AnimatedContainer(
              duration: NfMotion.fast,
              width: 52,
              height: 52,
              padding: const EdgeInsets.all(2),
              decoration: BoxDecoration(
                borderRadius: BorderRadius.circular(14),
                border: Border.all(
                  color: on ? NfColors.accent : Colors.transparent,
                  width: 2,
                ),
              ),
              child: Stack(
                fit: StackFit.expand,
                children: [
                  AnimatedOpacity(
                    duration: NfMotion.fast,
                    opacity: on ? 1 : 0.72,
                    child: ClipRRect(
                      borderRadius: BorderRadius.circular(11),
                      child: absolute == null
                          ? ColoredBox(
                              color: NfColors.surface2,
                              child: Center(
                                child: Text(
                                  service.name.characters.first,
                                  style: nfText(18, weight: 700),
                                ),
                              ),
                            )
                          : CachedNetworkImage(
                              imageUrl: absolute,
                              cacheKey: imageCacheKey(absolute),
                              errorListener: forgetOnError(
                                imageCacheKey(absolute),
                              ),
                              fit: BoxFit.cover,
                              placeholder: (_, _) =>
                                  const ColoredBox(color: NfColors.surface2),
                              errorWidget: (_, _, _) =>
                                  const ColoredBox(color: NfColors.surface2),
                            ),
                    ),
                  ),
                  if (on)
                    const Positioned(
                      right: 2,
                      bottom: 2,
                      child: CircleAvatar(
                        radius: 9,
                        backgroundColor: NfColors.accent,
                        child: Icon(
                          PhosphorIconsBold.check,
                          size: 11,
                          color: NfColors.accentInk,
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Picks studios, networks or keywords by name: what's picked as chips,
/// then what the provider suggests ([featured]) or what matches the text.
class ChoiceSearch extends StatefulWidget {
  const ChoiceSearch({
    super.key,
    required this.filter,
    required this.list,
    required this.hint,
    this.featured = false,
  });

  final Signal<DiscoverFilter> filter;
  final FilterList list;
  final String hint;
  final bool featured;

  @override
  State<ChoiceSearch> createState() => _ChoiceSearchState();
}

class _ChoiceSearchState extends State<ChoiceSearch> {
  final _text = TextEditingController();
  final _found = signal<List<Choice>>(const []);
  final _suggested = signal<List<Choice>>(const []);
  final _searching = signal(false);
  final _failed = signal<String?>(null);
  final _query = signal('');
  Timer? _timer;

  GDiscoverFacet get _facet => widget.list.facet;

  @override
  void initState() {
    super.initState();
    if (widget.featured) {
      unawaited(
        getIt<DiscoverChoices>().fetch(widget.filter.value.kind, _facet).then((
          list,
        ) {
          if (mounted) _suggested.value = list;
        }, onError: (Object _) {}),
      );
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    _text.dispose();
    super.dispose();
  }

  void _search(String value) {
    _timer?.cancel();
    _query.value = value.trim();
    if (value.trim().isEmpty) {
      batch(() {
        _found.value = const [];
        _searching.value = false;
        _failed.value = null;
      });
      return;
    }
    _searching.value = true;
    // Waits for a pause in typing: every search is a request to the provider.
    _timer = Timer(const Duration(milliseconds: 280), () async {
      final asked = value.trim();
      try {
        final list = await getIt<DiscoverChoices>().fetch(
          widget.filter.value.kind,
          _facet,
          query: asked,
        );
        if (mounted && asked == _query.value) {
          batch(() {
            _found.value = list;
            _failed.value = null;
          });
        }
      } on Exception catch (cause) {
        if (mounted && asked == _query.value) _failed.value = '$cause';
      } finally {
        if (mounted && asked == _query.value) _searching.value = false;
      }
    });
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final filter = widget.filter.value;
      final selected = filter.ids(widget.list);
      final choices = getIt<DiscoverChoices>();
      final query = _query.value;
      final offered = (query.isEmpty ? _suggested.value : _found.value)
          .where((choice) => !selected.contains(choice.id))
          .take(8)
          .toList();
      void toggle(String id) =>
          widget.filter.value = widget.filter.value.toggle(widget.list, id);
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (selected.isNotEmpty) ...[
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final id in selected)
                  NfChip(
                    choices.of(filter.kind, _facet, id)?.name ?? '…',
                    selected: true,
                    onRemove: () => toggle(id),
                    size: NfChipSize.regular,
                  ),
              ],
            ),
            const SizedBox(height: 8),
          ],
          NfField(
            controller: _text,
            hint: widget.hint,
            prefixIcon: const Icon(
              PhosphorIconsRegular.magnifyingGlass,
              size: 18,
            ),
            suffix: _searching.value
                ? const Padding(
                    padding: EdgeInsets.all(12),
                    child: SizedBox.square(
                      dimension: 16,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    ),
                  )
                : null,
            onChanged: _search,
          ),
          if (_failed.value case final error?)
            Padding(
              padding: const EdgeInsets.only(top: 6),
              child: Text('Couldn’t search: $error', style: NfType.caption),
            )
          else if (query.isNotEmpty &&
              !_searching.value &&
              _found.value.isEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 6),
              child: Text('Nothing called “$query”.', style: NfType.caption),
            ),
          if (offered.isNotEmpty) ...[
            const SizedBox(height: 4),
            for (final choice in offered)
              InkWell(
                onTap: () => toggle(choice.id),
                borderRadius: BorderRadius.circular(NfRadii.s),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 6,
                    vertical: 7,
                  ),
                  child: Row(
                    children: [
                      if (widget.list != FilterList.keywords) ...[
                        _Logo(choice: choice),
                        const SizedBox(width: 10),
                      ],
                      Expanded(
                        child: Text(
                          choice.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: nfText(14, color: NfColors.text2),
                        ),
                      ),
                      const Icon(
                        PhosphorIconsRegular.plus,
                        size: 15,
                        color: NfColors.text3,
                      ),
                    ],
                  ),
                ),
              ),
          ],
        ],
      );
    },
  );
}

class _Logo extends StatelessWidget {
  const _Logo({required this.choice});
  final Choice choice;

  @override
  Widget build(BuildContext context) {
    final path = choice.imageUrl;
    final absolute = path == null ? null : getIt<TokenStore>().absolute(path);
    final tone = choice.tone;
    return Container(
      width: 52,
      height: 28,
      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 3),
      decoration: BoxDecoration(
        color: absolute == null || tone == GImageTone.LIGHT
            ? NfColors.surface2
            : logoTile(tone).fill,
        borderRadius: BorderRadius.circular(6),
      ),
      child: absolute == null
          ? null
          : CachedNetworkImage(
              imageUrl: absolute,
              cacheKey: imageCacheKey(absolute),
              errorListener: forgetOnError(imageCacheKey(absolute)),
              fit: BoxFit.contain,
              errorWidget: (_, _, _) => const SizedBox.shrink(),
            ),
    );
  }
}
