// SPDX-License-Identifier: AGPL-3.0-only
//
// People and pets, as the web's `/photos/people`: everyone recognized in the
// viewer's photos by face, grouped by who they are, to name, merge, hide,
// and take photos away from. A person's page has their photos.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:flutter/semantics.dart' show CustomSemanticsAction;
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/merge_photo_clusters.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_cluster_page.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_detections_of.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_people.req.gql.dart';
import '../../../graphql/queries/__generated__/reject_photo_detection.req.gql.dart';
import '../../../graphql/queries/__generated__/rename_photo_cluster.req.gql.dart';
import '../../../graphql/queries/__generated__/set_photo_cluster_hidden.req.gql.dart';
import '../../../graphql/queries/fragments/__generated__/photo_cluster_card.data.gql.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_field.dart';
import '../../../widgets/nf_overlays.dart';
import '../../../widgets/nf_press.dart';
import '../../../widgets/nf_state.dart';
import '../../browse/work_browser.dart';
import '../photo_cards.dart';
import '../photo_models.dart';
import '../photo_set.dart';
import '../scope_view.dart';
import '../selection_bar.dart';
import 'analysis_note.dart';
import 'photo_grid.dart';

typedef Cluster = GPhotoClusterCard;

/// [cluster]'s face, as big as [size].
Widget clusterFace(Cluster cluster, {double size = 96}) {
  final cover = cluster.cover;
  final box = cover?.box;
  return FaceCover(
    kind: cluster.kind,
    size: size,
    box: box == null
        ? null
        : (x: box.x, y: box.y, width: box.width, height: box.height),
    thumbUrl: cover?.asset?.thumbUrl,
    aspectRatio: cover?.asset?.aspectRatio,
  );
}

String clusterName(Cluster cluster) =>
    cluster.name ??
    (cluster.kind == GDetectionKind.PET ? 'Unnamed pet' : 'Add a name');

Future<({List<Cluster> people, List<Cluster> pets})> loadPeople({
  FetchPolicy policy = FetchPolicy.NetworkOnly,
}) async {
  final data = await getIt<GraphqlService>().run(
    GPhotoPeopleReq((b) => b..fetchPolicy = policy),
  );
  return (people: data.people.toList(), pets: data.pets.toList());
}

/// Merging takes the first named one, or the first picked.
Cluster mergeTarget(List<Cluster> picked) =>
    picked.where((cluster) => cluster.name != null).firstOrNull ?? picked.first;

/// Hide [cluster] from People, or show it again; what the server answered.
Future<Cluster?> setClusterHidden(Cluster cluster, bool hidden) async {
  final saved = await getIt<ToastService>().attempt(
    () => getIt<GraphqlService>().run(
      GSetPhotoClusterHiddenReq(
        (b) => b.vars
          ..id = cluster.id
          ..hidden = hidden,
      ),
    ),
    success: hidden ? 'Hidden from People' : 'Shown in People again',
  );
  return saved?.setPhotoClusterHidden;
}

enum _ClusterAct { open, rename, hide, merge }

/// [cluster]'s menu from its card: a long press, a right click, or its ⋮.
/// [others] are who it could be merged into; [onChanged] follows a change.
Future<void> openClusterMenu(
  Cluster cluster, {
  required List<Cluster> others,
  required VoidCallback onOpen,
  required VoidCallback onChanged,
}) async {
  final pet = cluster.kind == GDetectionKind.PET;
  final into = [
    for (final other in others)
      if (other.id != cluster.id && other.kind == cluster.kind) other,
  ];
  String named(Cluster each) =>
      each.name ?? (pet ? 'Unnamed pet' : 'Unnamed person');
  Icon icon(IconData data) => Icon(data, size: 18);
  final choice = await pickOption<_ClusterAct>(
    title: named(cluster),
    subtitle:
        '${cluster.assetCount} ${cluster.assetCount == 1 ? 'photo' : 'photos'}',
    options: [
      NfOption(
        _ClusterAct.open,
        'Open',
        leading: icon(PhosphorIconsRegular.arrowRight),
      ),
      NfOption(
        _ClusterAct.rename,
        cluster.name == null ? 'Add a name…' : 'Rename…',
        leading: icon(PhosphorIconsRegular.pencilSimple),
      ),
      NfOption(
        _ClusterAct.hide,
        cluster.hidden ? 'Show in People' : 'Hide from People',
        leading: icon(
          cluster.hidden
              ? PhosphorIconsRegular.eye
              : PhosphorIconsRegular.eyeSlash,
        ),
      ),
      if (into.isNotEmpty)
        NfOption(
          _ClusterAct.merge,
          'Merge into…',
          detail: pet
              ? 'The same pet, found twice'
              : 'The same person, found twice',
          leading: icon(PhosphorIconsRegular.arrowsMerge),
        ),
    ],
  );
  switch (choice) {
    case null:
      return;
    case _ClusterAct.open:
      onOpen();
    case _ClusterAct.rename:
      final saved = await getIt<NavService>().openSheet<bool>(
        (context) => _RenameCluster(cluster: cluster),
      );
      if (saved ?? false) onChanged();
    case _ClusterAct.hide:
      if (await setClusterHidden(cluster, !cluster.hidden) != null) {
        onChanged();
      }
    case _ClusterAct.merge:
      final target = await pickOption<Cluster>(
        title: 'Merge into',
        subtitle: 'Their photos join whoever you pick',
        options: [
          for (final other in into)
            NfOption(
              other,
              named(other),
              detail:
                  '${other.assetCount} '
                  '${other.assetCount == 1 ? 'photo' : 'photos'}',
              leading: clusterFace(other, size: 36),
            ),
        ],
      );
      if (target == null) return;
      final done = await getIt<ToastService>().attempt(
        () => getIt<GraphqlService>().run(
          GMergePhotoClustersReq(
            (b) => b.vars
              ..into = target.id
              ..ids.replace([cluster.id]),
          ),
        ),
        success: 'Merged into ${named(target)}',
      );
      if (done != null) onChanged();
  }
}

/// A person's or pet's name, from their card's menu.
class _RenameCluster extends StatefulWidget {
  const _RenameCluster({required this.cluster});
  final Cluster cluster;

  @override
  State<_RenameCluster> createState() => _RenameClusterState();
}

class _RenameClusterState extends State<_RenameCluster> {
  late final _name = TextEditingController(text: widget.cluster.name ?? '');
  final _busy = signal(false);

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final next = _name.text.trim();
    _busy.value = true;
    final saved = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GRenamePhotoClusterReq(
          (b) => b.vars
            ..id = widget.cluster.id
            ..name = next.isEmpty ? null : next,
        ),
      ),
      success: next.isEmpty ? 'Name removed' : 'Named $next',
    );
    if (!mounted) return;
    _busy.value = false;
    if (saved != null) Navigator.of(context).pop(true);
  }

  @override
  Widget build(BuildContext context) {
    final pet = widget.cluster.kind == GDetectionKind.PET;
    return Padding(
      padding: EdgeInsets.fromLTRB(
        22,
        20,
        22,
        22 + MediaQuery.viewInsetsOf(context).bottom,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              clusterFace(widget.cluster, size: 44),
              const SizedBox(width: 14),
              Expanded(
                child: Text(
                  widget.cluster.name == null ? 'Add a name' : 'Rename',
                  style: NfType.sectionTitle,
                ),
              ),
            ],
          ),
          const SizedBox(height: 16),
          NfField(
            controller: _name,
            label: 'Name',
            hint: pet ? 'What’s their name?' : 'Who is this?',
            autofocus: true,
            textCapitalization: TextCapitalization.words,
            onSubmitted: (_) => unawaited(_save()),
          ),
          const SizedBox(height: 18),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              NfButton(
                label: 'Cancel',
                style: NfButtonStyle.ghost,
                onPressed: () => Navigator.of(context).pop(),
              ),
              const SizedBox(width: 10),
              SignalBuilder(
                builder: (context) => NfButton(
                  label: 'Save',
                  style: NfButtonStyle.primary,
                  busy: _busy.value,
                  onPressed: () => unawaited(_save()),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class PeoplePage extends StatefulWidget {
  const PeoplePage({super.key, this.pushed = false});
  final bool pushed;

  @override
  State<PeoplePage> createState() => _PeoplePageState();
}

class _PeoplePageState extends State<PeoplePage> {
  final _people = signal<List<Cluster>?>(null);
  final _pets = signal<List<Cluster>>(const []);
  final _error = signal<String?>(null);
  final _merging = signal(false);
  final _picked = signal<List<Cluster>>(const []);
  final _busy = signal(false);
  final _showHidden = signal(false);
  final _analysis = signal<List<AnalysisRow>?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    unawaited(
      loadAnalysis().then((rows) {
        if (mounted) _analysis.value = rows;
      }),
    );
    try {
      final found = await loadPeople();
      batch(() {
        _people.value = found.people;
        _pets.value = found.pets;
        _error.value = null;
      });
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  void _toggle(Cluster cluster) {
    final picked = _picked.value;
    if (picked.any((each) => each.id == cluster.id)) {
      _picked.value = [
        for (final each in picked)
          if (each.id != cluster.id) each,
      ];
    } else if (picked.isEmpty || picked.first.kind == cluster.kind) {
      _picked.value = [...picked, cluster];
    }
  }

  Future<void> _merge() async {
    final picked = _picked.value;
    if (picked.length < 2) return;
    final into = mergeTarget(picked);
    _busy.value = true;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GMergePhotoClustersReq(
          (b) => b.vars
            ..into = into.id
            ..ids.replace([
              for (final each in picked)
                if (each.id != into.id) each.id,
            ]),
        ),
      ),
      success:
          'Merged into ${into.name ?? (into.kind == GDetectionKind.PET ? 'one pet' : 'one person')}',
    );
    if (!mounted) return;
    _busy.value = false;
    if (done == null) return;
    batch(() {
      _picked.value = const [];
      _merging.value = false;
    });
    unawaited(_load());
  }

  void _open(Cluster cluster) => unawaited(
    getIt<NavService>()
        .push<void>(PersonPage(id: cluster.id))
        .then((_) => _load()),
  );

  @override
  Widget build(BuildContext context) {
    final body = SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        final people = _people.value;
        if (people == null) {
          if (_error.value case final error?) {
            return NfState.error(
              title: 'People couldn’t load',
              message: error,
              retry: () => unawaited(_load()),
            );
          }
          return const CardGridSkeleton(minWidth: 136, circle: true);
        }
        final pets = _pets.value;
        if (people.isEmpty && pets.isEmpty) {
          // Without the models, an empty page isn't "no one".
          final summary = summarizeAnalysis(
            _analysis.value,
            peopleKinds,
            quiet: true,
          );
          return NfState(
            icon: PhosphorIconsRegular.usersThree,
            title: summary.unavailable
                ? 'People & pets aren’t set up here'
                : 'No one yet',
            message: summary.unavailable
                ? 'This server doesn’t have the models that find faces and '
                      'pets in photos yet. An administrator can see what’s '
                      'missing under Administration → Photos.'
                : 'Faces and pets appear here once the server has read your '
                      'photos, grouped by who they are. Name someone to find '
                      'them by name in search.',
            child: summary.says
                ? Padding(
                    padding: const EdgeInsets.only(top: 18),
                    child: AnalysisNote(summary: summary),
                  )
                : null,
          );
        }
        final analysis = summarizeAnalysis(_analysis.value, peopleKinds);
        final merging = _merging.value;
        final picked = _picked.value;
        final hidden = [
          for (final cluster in [...people, ...pets])
            if (cluster.hidden) cluster,
        ];
        Widget grid(List<Cluster> clusters, {bool dim = false}) =>
            LayoutBuilder(
              builder: (context, constraints) {
                final min = constraints.maxWidth < 640 ? 112.0 : 136.0;
                final columns = (constraints.maxWidth / min).floor().clamp(
                  2,
                  10,
                );
                final width = constraints.maxWidth / columns;
                return Opacity(
                  opacity: dim ? 0.75 : 1,
                  child: Wrap(
                    children: [
                      for (final cluster in clusters)
                        SizedBox(
                          width: width,
                          child: ClusterCard(
                            cluster: cluster,
                            selecting: merging,
                            selected: picked.any((c) => c.id == cluster.id),
                            onTap: () =>
                                merging ? _toggle(cluster) : _open(cluster),
                            onMenu: () => unawaited(
                              openClusterMenu(
                                cluster,
                                others: [...people, ...pets],
                                onOpen: () => _open(cluster),
                                onChanged: () => unawaited(_load()),
                              ),
                            ),
                          ),
                        ),
                    ],
                  ),
                );
              },
            );
        return RefreshIndicator(
          onRefresh: _load,
          child: ListView(
            padding: EdgeInsets.fromLTRB(gutter, 16, gutter, 48),
            children: [
              if (analysis.says) ...[
                AnalysisNote(summary: analysis),
                const SizedBox(height: 12),
              ],
              // Merging for good is a mode over the page; out of it, its
              // button sits beside the first heading rather than a row of
              // its own.
              if (merging)
                Wrap(
                  alignment: WrapAlignment.end,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  spacing: 10,
                  runSpacing: 8,
                  children: [
                    Text(
                      picked.length < 2
                          ? 'Pick everyone who’s the same person or pet'
                          : '${picked.length} picked',
                      style: NfType.small,
                    ),
                    NfButton(
                      label: 'Cancel',
                      size: NfButtonSize.small,
                      onPressed: () => batch(() {
                        _merging.value = false;
                        _picked.value = const [];
                      }),
                    ),
                    NfButton(
                      label: 'Merge',
                      size: NfButtonSize.small,
                      style: NfButtonStyle.primary,
                      busy: _busy.value,
                      icon: const Icon(
                        PhosphorIconsRegular.arrowsMerge,
                        size: 16,
                      ),
                      onPressed: picked.length < 2
                          ? null
                          : () => unawaited(_merge()),
                    ),
                  ],
                ),
              for (final (index, (heading, clusters))
                  in [('People', people), ('Pets', pets)]
                      .where((section) => section.$2.any((c) => !c.hidden))
                      .indexed) ...[
                if (index > 0 || merging) const SizedBox(height: 16),
                NfSectionHead(
                  heading,
                  trailing: index == 0 && !merging
                      ? NfButton(
                          label: 'Merge',
                          size: NfButtonSize.small,
                          icon: const Icon(
                            PhosphorIconsRegular.arrowsMerge,
                            size: 16,
                          ),
                          onPressed: () => _merging.value = true,
                        )
                      : null,
                ),
                const SizedBox(height: 8),
                grid([
                  for (final cluster in clusters)
                    if (!cluster.hidden) cluster,
                ]),
                const SizedBox(height: 16),
              ],
              if (hidden.isNotEmpty) ...[
                Align(
                  alignment: Alignment.centerLeft,
                  child: NfButton(
                    label:
                        '${_showHidden.value ? 'Hide' : 'Show'} '
                        '${hidden.length} hidden',
                    size: NfButtonSize.small,
                    style: NfButtonStyle.ghost,
                    onPressed: () => _showHidden.value = !_showHidden.value,
                  ),
                ),
                if (_showHidden.value) ...[
                  const SizedBox(height: 12),
                  grid(hidden, dim: true),
                ],
              ],
            ],
          ),
        );
      },
    );
    if (!widget.pushed) return body;
    return Scaffold(
      appBar: const NfPageBar(title: 'People & pets'),
      body: body,
    );
  }
}

/// A person or pet in a grid: their face, name and photo count.
class ClusterCard extends StatefulWidget {
  const ClusterCard({
    super.key,
    required this.cluster,
    required this.onTap,
    this.onMenu,
    this.selecting = false,
    this.selected = false,
  });

  final Cluster cluster;
  final VoidCallback onTap;

  /// Their actions without opening them.
  final VoidCallback? onMenu;
  final bool selecting;
  final bool selected;

  @override
  State<ClusterCard> createState() => _ClusterCardState();
}

class _ClusterCardState extends State<ClusterCard> {
  final _reveal = CardReveal();

  @override
  Widget build(BuildContext context) {
    final ClusterCard(:cluster, :onTap, :onMenu, :selecting, :selected) =
        widget;
    final menu = selecting ? null : onMenu;
    return Semantics(
      button: true,
      selected: selected,
      label: '${clusterName(cluster)}, ${cluster.assetCount} photos',
      customSemanticsActions: {
        const CustomSemanticsAction(label: 'More actions'): ?menu,
      },
      excludeSemantics: true,
      child: NfPressable(
        builder: (context, onPress) => InkWell(
          borderRadius: BorderRadius.circular(NfRadii.l),
          onTap: onTap,
          onLongPress: menu,
          onSecondaryTap: menu,
          onHighlightChanged: onPress,
          onHover: (hovering) => _reveal.hovered.value = hovering,
          onFocusChange: (focused) => _reveal.focused.value = focused,
          hoverColor: Colors.transparent,
          child: Stack(
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(
                  vertical: 12,
                  horizontal: 6,
                ),
                child: Column(
                  children: [
                    Stack(
                      clipBehavior: Clip.none,
                      children: [
                        AnimatedContainer(
                          duration: NfMotion.fast,
                          padding: const EdgeInsets.all(3),
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            border: Border.all(
                              color: selected
                                  ? NfColors.accent
                                  : Colors.transparent,
                              width: 3,
                            ),
                          ),
                          child: CardLift(
                            reveal: _reveal,
                            circle: true,
                            child: clusterFace(cluster, size: 100),
                          ),
                        ),
                        if (selecting)
                          Positioned(
                            right: 2,
                            bottom: 2,
                            child: Container(
                              width: 26,
                              height: 26,
                              decoration: BoxDecoration(
                                shape: BoxShape.circle,
                                color: selected
                                    ? NfColors.accent
                                    : NfColors.surface3,
                                border: Border.all(
                                  color: NfColors.bg,
                                  width: 2,
                                ),
                              ),
                              child: selected
                                  ? const Icon(
                                      PhosphorIconsBold.check,
                                      size: 14,
                                      color: NfColors.bg,
                                    )
                                  : null,
                            ),
                          ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    Text(
                      clusterName(cluster),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: nfText(
                        14,
                        weight: cluster.name == null ? 550 : 650,
                        color: cluster.name == null
                            ? NfColors.text3
                            : NfColors.text,
                      ),
                    ),
                    Text(
                      '${cluster.assetCount} '
                      '${cluster.assetCount == 1 ? 'photo' : 'photos'}',
                      style: NfType.caption,
                    ),
                  ],
                ),
              ),
              if (menu != null)
                Positioned(
                  top: 6,
                  right: 6,
                  child: CardMenuButton(reveal: _reveal, onTap: menu),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

/// One person or pet: their name to change, their photos as the timeline
/// lays them out, hiding them, and taking photos they aren't in away from
/// them.
class PersonPage extends StatefulWidget {
  const PersonPage({super.key, required this.id});
  final String id;

  @override
  State<PersonPage> createState() => _PersonPageState();
}

class _PersonPageState extends State<PersonPage> {
  final _cluster = signal<Cluster?>(null);
  final _loaded = signal(false);
  final _error = signal<String?>(null);
  final _name = TextEditingController();
  final _nameFocus = FocusNode();
  late final _set = PhotoSet(
    onChanged: () => unawaited(_load()),
    extraActions: (picked) => [
      PhotoAction(
        key: 'not',
        label:
            'Not ${_cluster.value?.name ?? (_pet ? 'this pet' : 'this person')}',
        icon: PhosphorIconsRegular.userMinus,
        run: () => _remove(picked),
      ),
    ],
  );

  @override
  void initState() {
    super.initState();
    _nameFocus.addListener(() {
      if (!_nameFocus.hasFocus) unawaited(_saveName());
    });
    unawaited(_load());
  }

  @override
  void dispose() {
    _name.dispose();
    _nameFocus.dispose();
    _set.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoClusterPageReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = widget.id,
        ),
      );
      if (!mounted) return;
      final cluster = data.photoCluster;
      if (cluster?.name != _cluster.peek()?.name || !_loaded.peek()) {
        _name.text = cluster?.name ?? '';
      }
      batch(() {
        _cluster.value = cluster;
        _set.show([
          for (final tile in data.photoClusterAssets)
            RemotePhoto.fromTile(tile),
        ]);
        _loaded.value = true;
        _error.value = null;
      });
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  bool get _pet => _cluster.value?.kind == GDetectionKind.PET;

  String get _who =>
      _cluster.value?.name ?? (_pet ? 'this pet' : 'this person');

  /// The name last sent, so Enter and the field losing focus save once.
  String? _sent;

  Future<void> _saveName() async {
    final cluster = _cluster.value;
    final next = _name.text.trim();
    if (cluster == null || next == (cluster.name ?? '') || next == _sent) {
      return;
    }
    _sent = next;
    final saved = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GRenamePhotoClusterReq(
          (b) => b.vars
            ..id = cluster.id
            ..name = next.isEmpty ? null : next,
        ),
      ),
      success: next.isEmpty ? 'Name removed' : 'Named $next',
    );
    if (saved != null) _cluster.value = saved.renamePhotoCluster;
  }

  Future<void> _toggleHidden() async {
    final cluster = _cluster.value;
    if (cluster == null) return;
    final saved = await setClusterHidden(cluster, !cluster.hidden);
    if (saved != null) _cluster.value = saved;
  }

  /// "Not this person": the picked photos' faces of them leave for good.
  Future<void> _remove(List<RemotePhoto> picked) async {
    final cluster = _cluster.value;
    if (cluster == null || picked.isEmpty) return;
    final controller = _set.controller;
    controller.busy.value = true;
    final graphql = getIt<GraphqlService>();
    final done = await getIt<ToastService>().attempt(() async {
      for (final photo in picked) {
        final found = await graphql.run(
          GPhotoDetectionsOfReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.workId = photo.workId,
          ),
        );
        for (final detection in found.photoDetections) {
          if (detection.clusterId != cluster.id) continue;
          await graphql.run(
            GRejectPhotoDetectionReq((b) => b.vars.id = detection.id),
          );
        }
      }
      return true;
    }, success: 'Removed from $_who');
    if (!mounted) return;
    controller.busy.value = false;
    if (done == null) return;
    controller.drop([for (final photo in picked) photo.workId]);
    unawaited(_load());
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final cluster = _cluster.value;
      return Scaffold(
        appBar: NfPageBar(title: _pet ? 'Pet' : 'Person'),
        body: () {
          if (cluster == null) {
            if (_error.value case final error?) {
              return NfState.error(
                title: 'This couldn’t load',
                message: error,
                retry: () => unawaited(_load()),
              );
            }
            if (_loaded.value) {
              return const NfState(
                icon: PhosphorIconsRegular.userCircle,
                title: 'Nobody here',
                message: 'They may have been merged into someone else.',
              );
            }
            return const PhotoGridSkeleton(top: _headerExtent);
          }
          final head = _PersonHeading(
            cluster: cluster,
            name: _name,
            focus: _nameFocus,
            onSubmitted: () => unawaited(_saveName()),
            onToggleHidden: () => unawaited(_toggleHidden()),
          );
          if (_set.timeline.months.value.isEmpty) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                SizedBox(height: _headerExtent, child: head),
                Expanded(
                  child: NfState(
                    icon: PhosphorIconsRegular.images,
                    title: 'No photos of $_who',
                    message:
                        'Their photos may have been trashed, or taken away '
                        'from them.',
                  ),
                ),
              ],
            );
          }
          return ScopeView(
            controller: _set.controller,
            header: head,
            headerExtent: _headerExtent,
          );
        }(),
      );
    },
  );

  static const _headerExtent = 104.0;
}

/// A person's face, their name to change, how many photos, and hiding them.
class _PersonHeading extends StatelessWidget {
  const _PersonHeading({
    required this.cluster,
    required this.name,
    required this.focus,
    required this.onSubmitted,
    required this.onToggleHidden,
  });

  final Cluster cluster;
  final TextEditingController name;
  final FocusNode focus;
  final VoidCallback onSubmitted;
  final VoidCallback onToggleHidden;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final compact = context.windowClass.isCompact;
    final pet = cluster.kind == GDetectionKind.PET;
    return Padding(
      padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 20),
      child: Row(
        children: [
          clusterFace(cluster, size: compact ? 64 : 76),
          const SizedBox(width: 16),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                TextField(
                  controller: name,
                  focusNode: focus,
                  maxLength: 100,
                  style: nfText(compact ? 22 : 26, weight: 700),
                  decoration: InputDecoration(
                    hintText: pet ? 'Name this pet' : 'Add a name',
                    counterText: '',
                    border: InputBorder.none,
                    isDense: true,
                    contentPadding: EdgeInsets.zero,
                  ),
                  onSubmitted: (_) => onSubmitted(),
                ),
                const SizedBox(height: 4),
                Text(
                  '${cluster.assetCount} '
                  '${cluster.assetCount == 1 ? 'photo' : 'photos'}'
                  '${cluster.hidden ? ' · hidden from People' : ''}',
                  style: NfType.small,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ],
            ),
          ),
          const SizedBox(width: 12),
          if (compact)
            NfIconButton(
              icon: cluster.hidden
                  ? PhosphorIconsRegular.eye
                  : PhosphorIconsRegular.eyeSlash,
              label: cluster.hidden ? 'Show in People' : 'Hide from People',
              onPressed: onToggleHidden,
            )
          else
            NfButton(
              label: cluster.hidden ? 'Show in People' : 'Hide from People',
              size: NfButtonSize.small,
              style: NfButtonStyle.ghost,
              icon: Icon(
                cluster.hidden
                    ? PhosphorIconsRegular.eye
                    : PhosphorIconsRegular.eyeSlash,
                size: 16,
              ),
              onPressed: onToggleHidden,
            ),
        ],
      ),
    );
  }
}
