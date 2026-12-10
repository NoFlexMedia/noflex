// SPDX-License-Identifier: AGPL-3.0-only
//
// An administrator's tools for one title: matching it to a provider, editing and
// locking its details, and removing it. Changes apply for everyone on the server,
// so this only opens on the home server.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/enums.dart';
import '../../graphql/queries/__generated__/delete_edition.req.gql.dart';
import '../../graphql/queries/__generated__/delete_media_file.req.gql.dart';
import '../../graphql/queries/__generated__/delete_work.req.gql.dart';
import '../../graphql/queries/__generated__/fetch_edition_segments.req.gql.dart';
import '../../graphql/queries/__generated__/identify_work.req.gql.dart';
import '../../graphql/queries/__generated__/lock_work_field.req.gql.dart';
import '../../graphql/queries/__generated__/metadata_search.data.gql.dart';
import '../../graphql/queries/__generated__/metadata_search.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/edition_full.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/provider_attribution_fields.data.gql.dart';
import '../../graphql/queries/__generated__/refresh_metadata.req.gql.dart';
import '../../graphql/queries/__generated__/update_work_fields.req.gql.dart';
import '../../graphql/queries/__generated__/work_folder.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_press.dart';
import '../../widgets/provider_logo.dart';
import '../admin/admin_format.dart';
import '../books/books.dart';
import '../books/chapter_editor.dart';
import 'music_editor.dart';
import 'work_detail_controller.dart';

typedef _Match = GMetadataSearchData_searchMetadata;

/// The locks that sit beside their fields, so the chips at the end leave them out.
const _inlineLocks = {
  GWorkField.TITLE,
  GWorkField.SORT_TITLE,
  GWorkField.ORIGINAL_TITLE,
  GWorkField.YEAR,
  GWorkField.RELEASE_DATE,
  GWorkField.COMMUNITY_RATING,
  GWorkField.TAGLINE,
  GWorkField.OVERVIEW,
};

Future<void> openManageSheet(WorkDetailController controller) =>
    getIt<NavService>().openSheet<void>(
      (context) => _ManageSheet(controller: controller),
      wide: true,
    );

/// The same sheet from outside the title's page, as a problem report's fix
/// opens it: the title is read first, as the sheet fills its form from it.
Future<void> openManageSheetFor(String workId) async {
  final controller = WorkDetailController(workId: workId);
  try {
    if (controller.query.data.peek() == null) {
      final loaded = Completer<void>();
      final stop = effect(() {
        final settled =
            controller.query.data.value != null ||
            controller.query.error.value != null;
        if (settled && !loaded.isCompleted) loaded.complete();
      });
      await loaded.future;
      stop();
    }
    if (controller.query.data.peek() == null) {
      getIt<ToastService>().show(
        'That title couldn’t be read',
        kind: ToastKind.error,
      );
      return;
    }
    await openManageSheet(controller);
  } finally {
    controller.dispose();
  }
}

class _ManageSheet extends StatefulWidget {
  const _ManageSheet({required this.controller});
  final WorkDetailController controller;

  @override
  State<_ManageSheet> createState() => _ManageSheetState();
}

class _ManageSheetState extends State<_ManageSheet> {
  WorkDetailController get _controller => widget.controller;
  GraphqlService get _graphql => getIt<GraphqlService>();
  ToastService get _toasts => getIt<ToastService>();

  final _query = TextEditingController();
  final _searchYear = TextEditingController();
  final _matches = signal<List<_Match>>(const []);
  final _credits = signal<Map<String, GProviderAttributionFields>>(const {});
  final _busy = signal<String?>(null);
  final _folder = signal<String?>(null);

  late final _title = TextEditingController();
  late final _sortTitle = TextEditingController();
  late final _originalTitle = TextEditingController();
  late final _year = TextEditingController();
  late final _releaseDate = TextEditingController();
  late final _rating = TextEditingController();
  late final _tagline = TextEditingController();
  late final _overview = TextEditingController();

  @override
  void initState() {
    super.initState();
    _fill();
    if (_controller.mediaFile.peek() == null) unawaited(_findFolder());
  }

  /// A series or season has no file of its own; its files share a folder.
  Future<void> _findFolder() async {
    try {
      final data = await _graphql.run(
        GWorkFolderReq((b) => b.vars.id = _controller.workId),
      );
      if (mounted) _folder.value = data.workFolder;
    } catch (_) {
      // Only a hint: the sheet works without it.
    }
  }

  /// What's saved now, to fill the form and to compare it against.
  void _fill() {
    final work = _controller.query.data.peek()?.work;
    if (work == null) return;
    _title.text = work.title;
    _sortTitle.text = work.sortTitle;
    _originalTitle.text = work.originalTitle ?? '';
    _year.text = work.year?.toString() ?? '';
    _releaseDate.text = work.releaseDate ?? '';
    _rating.text = work.communityRating?.toString() ?? '';
    _tagline.text = work.tagline ?? '';
    _overview.text = work.overview ?? '';
  }

  @override
  void dispose() {
    for (final field in [
      _query,
      _searchYear,
      _title,
      _sortTitle,
      _originalTitle,
      _year,
      _releaseDate,
      _rating,
      _tagline,
      _overview,
    ]) {
      field.dispose();
    }
    super.dispose();
  }

  Future<void> _search() async {
    final work = _controller.work.peek();
    if (work == null) return;
    _busy.value = 'search';
    final data = await _toasts.attempt(
      () => _graphql.run(
        GMetadataSearchReq(
          (b) => b.vars
            ..query = _query.text.trim().isEmpty
                ? work.title
                : _query.text.trim()
            ..kind = GWorkKind.valueOf(work.kind)
            ..year = int.tryParse(_searchYear.text.trim()) ?? work.year,
        ),
      ),
    );
    if (!mounted) return;
    _busy.value = null;
    if (data != null) {
      batch(() {
        _credits.value = {
          for (final credit in data.providerAttributions)
            credit.provider: credit,
        };
        _matches.value = data.searchMetadata.toList();
      });
    }
  }

  Future<void> _identify(_Match match) async {
    _busy.value = 'identify';
    final data = await _toasts.attempt(
      () => _graphql.run(
        GIdentifyWorkReq(
          (b) => b.vars
            ..id = _controller.workId
            ..provider = match.provider
            ..namespace = match.externalId.namespace
            ..value = match.externalId.value,
        ),
      ),
      success: 'Matched to “${match.title}”',
    );
    if (!mounted) return;
    _busy.value = null;
    if (data == null) return;
    _matches.value = const [];
    _controller.query.refetch();
  }

  Future<void> _refresh({required bool force}) async {
    _busy.value = force ? 'force' : 'refresh';
    final data = await _toasts.attempt(
      () => _graphql.run(
        GRefreshMetadataReq(
          (b) => b.vars
            ..id = _controller.workId
            ..force = force,
        ),
      ),
      success: 'Metadata refreshed',
    );
    if (!mounted) return;
    _busy.value = null;
    if (data != null) _controller.query.refetch();
  }

  Future<void> _save() async {
    final work = _controller.query.data.peek()?.work;
    if (work == null) return;
    String? changed(TextEditingController field, String? original) {
      final value = field.text.trim();
      return value.isEmpty || value == (original ?? '') ? null : value;
    }

    final title = changed(_title, work.title);
    final sortTitle = changed(_sortTitle, work.sortTitle);
    final originalTitle = changed(_originalTitle, work.originalTitle);
    final year = changed(_year, work.year?.toString());
    final releaseDate = changed(_releaseDate, work.releaseDate);
    final rating = changed(_rating, work.communityRating?.toString());
    final tagline = changed(_tagline, work.tagline);
    final overview = changed(_overview, work.overview);
    final fields = GWorkFieldsInput(
      (b) => b
        ..title = title
        ..sortTitle = sortTitle
        ..originalTitle = originalTitle
        ..year = year == null ? null : int.tryParse(year)
        ..releaseDate = releaseDate
        ..communityRating = rating == null ? null : double.tryParse(rating)
        ..tagline = tagline
        ..overview = overview,
    );
    if ([
      title,
      sortTitle,
      originalTitle,
      year,
      releaseDate,
      rating,
      tagline,
      overview,
    ].every((value) => value == null)) {
      return;
    }
    _busy.value = 'save';
    final data = await _toasts.attempt(
      () => _graphql.run(
        GUpdateWorkFieldsReq(
          (b) => b.vars
            ..id = _controller.workId
            ..fields.replace(fields),
        ),
      ),
      success: 'Saved. Edited fields are now locked.',
    );
    if (!mounted) return;
    _busy.value = null;
    if (data != null) _controller.query.refetch();
  }

  Future<void> _toggleLock(GWorkField field, bool locked) async {
    final data = await _toasts.attempt(
      () => _graphql.run(
        GLockWorkFieldReq(
          (b) => b.vars
            ..id = _controller.workId
            ..field = field
            ..locked = !locked,
        ),
      ),
    );
    if (data != null) _controller.query.refetch();
  }

  /// False to keep the files, true to delete them too, null to think again.
  Future<bool?> _askHowToDelete(String label) => pickOption<bool>(
    title: 'Delete $label?',
    options: const [
      NfOption(
        false,
        'Remove from the library',
        detail: 'It reappears on the next scan while the files stay on disk.',
      ),
      NfOption(
        true,
        'Also delete the files from disk',
        detail: 'This can’t be undone.',
      ),
    ],
  );

  Future<void> _deleteWork(String title) async {
    final files = await _askHowToDelete('“$title”');
    if (files == null) return;
    final data = await _toasts.attempt(
      () => _graphql.run(
        GDeleteWorkReq(
          (b) => b.vars
            ..id = _controller.workId
            ..files = files,
        ),
      ),
      success: 'Deleted',
    );
    if (data == null || !mounted) return;
    Navigator.of(context).pop();
    contentNavigatorKey.currentState?.pop();
  }

  /// Ask marker providers about the edition again, in the background; what
  /// it shows stays until their answer replaces it.
  Future<void> _askMarkers(String editionId) async {
    _busy.value = 'markers';
    await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GFetchEditionSegmentsReq((b) => b.vars.id = editionId),
      ),
      success: 'Asking marker providers again in the background',
    );
    if (mounted) _busy.value = null;
  }

  Future<void> _deleteEdition(String id, String name) async {
    final files = await _askHowToDelete('the “$name” edition');
    if (files == null) return;
    final data = await _toasts.attempt(
      () => _graphql.run(
        GDeleteEditionReq(
          (b) => b.vars
            ..id = id
            ..files = files,
        ),
      ),
      success: 'Deleted',
    );
    if (data == null || !mounted) return;
    _controller.query.refetch();
    Navigator.of(context).pop();
  }

  Future<void> _deleteMedia(String id, int part) async {
    final files = await _askHowToDelete('part ${part + 1} of this edition');
    if (files == null) return;
    final data = await _toasts.attempt(
      () => _graphql.run(
        GDeleteMediaFileReq(
          (b) => b.vars
            ..id = id
            ..files = files,
        ),
      ),
      success: 'Deleted',
    );
    if (data == null || !mounted) return;
    _controller.query.refetch();
    Navigator.of(context).pop();
  }

  Widget _heading(IconData icon, String title) => Padding(
    padding: const EdgeInsets.only(top: 20, bottom: 12),
    child: Row(
      children: [
        Icon(icon, size: 16, color: NfColors.text3),
        const SizedBox(width: 9),
        Text(title, style: nfText(15, weight: 650)),
      ],
    ),
  );

  Widget _lock(GWorkField field, String label, Set<GWorkField> locked) =>
      _LockToggle(
        label: label,
        locked: locked.contains(field),
        onTap: () => unawaited(_toggleLock(field, locked.contains(field))),
      );

  Widget _pair(Widget first, Widget second) => LayoutBuilder(
    builder: (context, constraints) => constraints.maxWidth < 440
        ? Column(children: [first, const SizedBox(height: 12), second])
        : Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(child: first),
              const SizedBox(width: 12),
              Expanded(child: second),
            ],
          ),
  );

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final work = _controller.work.value;
      final detail = _controller.query.data.value?.work;
      final edition = _controller.edition.value;
      final version = _controller.version.value;
      final path = _controller.mediaFile.value?.path ?? _folder.value;
      final locked = detail?.lockedFields.toSet() ?? const <GWorkField>{};
      final busy = _busy.value;
      return SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(22, 22, 22, 26),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              'Manage “${work?.title ?? 'this title'}”',
              style: NfType.sectionTitle,
            ),
            const SizedBox(height: 4),
            Text(
              'Metadata, matching and files. Changes apply for everyone on this server.',
              style: NfType.small,
            ),
            _heading(PhosphorIconsRegular.magnifyingGlass, 'Identify'),
            if (path != null) ...[
              _OnDisk(path: path, file: _controller.mediaFile.value != null),
              const SizedBox(height: 12),
            ],
            _pair(
              NfField(
                controller: _query,
                label: 'Title',
                hint: work?.title,
                textInputAction: TextInputAction.search,
                onSubmitted: (_) => unawaited(_search()),
              ),
              NfField(
                controller: _searchYear,
                label: 'Year',
                hint: work?.year?.toString() ?? 'Any',
                keyboardType: TextInputType.number,
                onSubmitted: (_) => unawaited(_search()),
              ),
            ),
            const SizedBox(height: 10),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                NfButton(
                  label: 'Search',
                  size: NfButtonSize.small,
                  busy: busy == 'search',
                  onPressed: () => unawaited(_search()),
                ),
                NfButton(
                  label: 'Refresh metadata',
                  size: NfButtonSize.small,
                  icon: const Icon(PhosphorIconsRegular.arrowsClockwise),
                  busy: busy == 'refresh',
                  onPressed: busy != null
                      ? null
                      : () => unawaited(_refresh(force: false)),
                ),
                NfButton(
                  label: 'Force full refresh',
                  style: NfButtonStyle.ghost,
                  size: NfButtonSize.small,
                  busy: busy == 'force',
                  onPressed: busy != null
                      ? null
                      : () => unawaited(_refresh(force: true)),
                ),
              ],
            ),
            for (final match in _matches.value)
              ListTile(
                contentPadding: EdgeInsets.zero,
                enabled: busy != 'identify',
                onTap: () => unawaited(_identify(match)),
                title: Text(match.title, style: nfText(14.5, weight: 600)),
                subtitle: _MatchSource(
                  match: match,
                  credit: _credits.value[match.provider],
                ),
                trailing: Text(
                  '${match.year ?? '—'} · ${(match.confidence * 100).round()}%',
                  style: NfType.small,
                ),
              ),
            _heading(PhosphorIconsRegular.pencilSimple, 'Edit details'),
            Text(
              'Saving locks what you changed, so refreshes leave it alone.',
              style: NfType.small,
            ),
            const SizedBox(height: 10),
            _pair(
              NfField(
                controller: _title,
                label: 'Title',
                labelTrailing: _lock(GWorkField.TITLE, 'title', locked),
              ),
              NfField(
                controller: _sortTitle,
                label: 'Sort title',
                labelTrailing: _lock(
                  GWorkField.SORT_TITLE,
                  'sort title',
                  locked,
                ),
              ),
            ),
            const SizedBox(height: 12),
            _pair(
              NfField(
                controller: _originalTitle,
                label: 'Original title',
                labelTrailing: _lock(
                  GWorkField.ORIGINAL_TITLE,
                  'original title',
                  locked,
                ),
              ),
              NfField(
                controller: _year,
                label: 'Year',
                labelTrailing: _lock(GWorkField.YEAR, 'year', locked),
                keyboardType: TextInputType.number,
              ),
            ),
            const SizedBox(height: 12),
            _pair(
              NfField(
                controller: _releaseDate,
                label: 'Release date',
                labelTrailing: _lock(
                  GWorkField.RELEASE_DATE,
                  'release date',
                  locked,
                ),
                hint: 'YYYY-MM-DD',
              ),
              NfField(
                controller: _rating,
                label: 'Community rating',
                labelTrailing: _lock(
                  GWorkField.COMMUNITY_RATING,
                  'community rating',
                  locked,
                ),
                keyboardType: const TextInputType.numberWithOptions(
                  decimal: true,
                ),
              ),
            ),
            const SizedBox(height: 12),
            NfField(
              controller: _tagline,
              label: 'Tagline',
              labelTrailing: _lock(GWorkField.TAGLINE, 'tagline', locked),
            ),
            const SizedBox(height: 12),
            NfField(
              controller: _overview,
              label: 'Overview',
              labelTrailing: _lock(GWorkField.OVERVIEW, 'overview', locked),
              maxLines: 5,
            ),
            const SizedBox(height: 12),
            Align(
              alignment: Alignment.centerRight,
              child: NfButton(
                label: 'Save changes',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                busy: busy == 'save',
                onPressed: () => unawaited(_save()),
              ),
            ),
            if (work != null && const {'ALBUM', 'TRACK'}.contains(work.kind))
              MusicEditor(
                workId: work.id,
                lock: (field, label) => _lock(field, label, locked),
                onSaved: _controller.query.refetch,
              ),
            _heading(PhosphorIconsRegular.lock, 'More locks'),
            Text(
              'For what has no field above. Locked fields are never '
              'overwritten by provider refreshes.',
              style: NfType.small,
            ),
            const SizedBox(height: 10),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final field in GWorkField.values.known)
                  if (!_inlineLocks.contains(field) &&
                      !musicLocks.contains(field))
                    NfChip(
                      titleCase(field.name),
                      selected: locked.contains(field),
                      onTap: () =>
                          unawaited(_toggleLock(field, locked.contains(field))),
                      size: NfChipSize.regular,
                    ),
              ],
            ),
            if (edition != null &&
                work != null &&
                isAudiobookKind(work.kind)) ...[
              _heading(PhosphorIconsRegular.listNumbers, 'Chapters'),
              ChapterEditor(edition: edition, workId: work.id),
            ],
            if (edition != null &&
                work != null &&
                !work.isContainer &&
                !isBookKind(work.kind)) ...[
              _heading(PhosphorIconsRegular.fastForward, 'Skip markers'),
              _MarkerFetch(
                fetch: edition.segmentFetch,
                busy: busy == 'markers',
                onAsk: () => unawaited(_askMarkers(edition.id)),
              ),
            ],
            _heading(PhosphorIconsRegular.trash, 'Remove'),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                NfButton(
                  label: 'Delete title',
                  style: NfButtonStyle.danger,
                  size: NfButtonSize.small,
                  onPressed: () =>
                      unawaited(_deleteWork(work?.title ?? 'this title')),
                ),
                if (edition != null)
                  NfButton(
                    label: 'Delete edition',
                    style: NfButtonStyle.danger,
                    size: NfButtonSize.small,
                    onPressed: () =>
                        unawaited(_deleteEdition(edition.id, edition.name)),
                  ),
                if (version != null)
                  NfButton(
                    label: 'Delete media file',
                    style: NfButtonStyle.danger,
                    size: NfButtonSize.small,
                    onPressed: () =>
                        unawaited(_deleteMedia(version.id, version.partIndex)),
                  ),
              ],
            ),
          ],
        ),
      );
    },
  );
}

/// When marker providers were last asked about the edition, and what they
/// said.
class _MarkerFetch extends SignalWidget {
  const _MarkerFetch({
    required this.fetch,
    required this.busy,
    required this.onAsk,
  });

  final GEditionFull_segmentFetch? fetch;
  final bool busy;
  final VoidCallback onAsk;

  @override
  Widget build(BuildContext context) {
    final fetch = this.fetch;
    final from = fetch?.providerName ?? fetch?.provider ?? 'Marker providers';
    final outcome = switch (fetch?.outcome) {
      GSegmentFetchOutcome.FOUND => 'had markers',
      GSegmentFetchOutcome.UNKNOWN => 'had none',
      _ => 'couldn’t be asked',
    };
    final line = fetch == null
        ? 'Marker providers haven’t been asked about it yet.'
        : '$from $outcome ${relative(fetch.fetchedAt)}'
              '${fetch.failures > 1 ? ' (${fetch.failures} times in a row)' : ''}'
              '; asked again ${relative(fetch.nextFetchAt)}.';
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: NfColors.surface,
        borderRadius: BorderRadius.circular(NfRadii.s),
      ),
      child: Wrap(
        spacing: 10,
        runSpacing: 10,
        crossAxisAlignment: WrapCrossAlignment.center,
        alignment: WrapAlignment.spaceBetween,
        children: [
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 420),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(line, style: NfType.small),
                if (fetch?.message case final message?)
                  Text(message, style: nfText(12, color: NfColors.danger)),
              ],
            ),
          ),
          NfButton(
            label: 'Ask providers again',
            style: NfButtonStyle.ghost,
            size: NfButtonSize.small,
            busy: busy,
            icon: const Icon(PhosphorIconsRegular.arrowsClockwise),
            onPressed: busy ? null : onAsk,
          ),
        ],
      ),
    );
  }
}

/// Whose match this is: the provider's logo when it has one, then its id there.
class _MatchSource extends StatelessWidget {
  const _MatchSource({required this.match, this.credit});

  final _Match match;
  final GProviderAttributionFields? credit;

  @override
  Widget build(BuildContext context) {
    final id = match.externalId.value;
    final credit = this.credit;
    if (credit?.logoUrl == null) {
      return Text(
        '${credit?.name ?? match.provider} · $id',
        style: NfType.caption,
      );
    }
    return Padding(
      padding: const EdgeInsets.only(top: 3),
      child: Row(
        children: [
          ProviderLogo(credit: credit!, height: 16),
          const SizedBox(width: 8),
          Flexible(child: Text(id, style: NfType.caption)),
        ],
      ),
    );
  }
}

/// Where the title was found: the chosen file, or the folder a series' files
/// share. The name leads; the folder above it stays quiet.
class _OnDisk extends StatelessWidget {
  const _OnDisk({required this.path, required this.file});

  final String path;
  final bool file;

  @override
  Widget build(BuildContext context) {
    final cut = path.lastIndexOf(RegExp(r'[/\\]'));
    final name = cut + 1 < path.length ? path.substring(cut + 1) : path;
    final parent = cut > 0
        ? path.substring(0, cut)
        : path.substring(0, cut + 1);
    return Container(
      padding: const EdgeInsets.fromLTRB(13, 8, 4, 8),
      decoration: BoxDecoration(
        color: NfColors.surface,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Row(
        children: [
          Icon(
            file
                ? PhosphorIconsRegular.fileVideo
                : PhosphorIconsRegular.folderSimple,
            size: 18,
            color: NfColors.text3,
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SelectableText(name, style: nfText(14, weight: 600)),
                if (parent.isNotEmpty)
                  _StartClipped(
                    parent,
                    style: nfText(12.5, color: NfColors.text3),
                  ),
              ],
            ),
          ),
          NfIconButton(
            icon: PhosphorIconsRegular.copy,
            label: 'Copy path',
            size: 40,
            iconSize: 17,
            color: NfColors.text2,
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: path));
              getIt<ToastService>().show(
                'Path copied',
                kind: ToastKind.success,
              );
            },
          ),
        ],
      ),
    );
  }
}

/// A field's lock beside its label: a faint open lock until it's set, then a
/// labelled pill in the accent.
class _LockToggle extends StatelessWidget {
  const _LockToggle({
    required this.label,
    required this.locked,
    required this.onTap,
  });

  final String label;
  final bool locked;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: locked
        ? 'Refreshes leave this alone. Unlock to let them update it.'
        : 'Lock to keep refreshes from changing this',
    child: Semantics(
      button: true,
      toggled: locked,
      label: 'Lock $label',
      excludeSemantics: true,
      child: NfPressable(
        scale: 0.94,
        builder: (context, onPress) => Material(
          color: locked ? NfColors.accentSoft : Colors.transparent,
          shape: const StadiumBorder(),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onTap,
            onHighlightChanged: onPress,
            child: ConstrainedBox(
              constraints: const BoxConstraints(minWidth: 36, minHeight: 28),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 8),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    Icon(
                      locked
                          ? PhosphorIconsFill.lock
                          : PhosphorIconsRegular.lockOpen,
                      size: locked ? 13 : 15,
                      color: locked ? NfColors.accent : NfColors.text3,
                    ),
                    if (locked) ...[
                      const SizedBox(width: 5),
                      Text(
                        'Locked',
                        style: nfText(12, weight: 600, color: NfColors.accent),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    ),
  );
}

/// One line that loses its start rather than its end when it's too long, so a
/// folder keeps the names nearest the file.
class _StartClipped extends StatelessWidget {
  const _StartClipped(this.text, {required this.style});

  final String text;
  final TextStyle style;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final scaler = MediaQuery.textScalerOf(context);
      bool fits(String line) {
        final painter = TextPainter(
          text: TextSpan(text: line, style: style),
          textDirection: TextDirection.ltr,
          textScaler: scaler,
          maxLines: 1,
        )..layout();
        final width = painter.width;
        painter.dispose();
        return width <= constraints.maxWidth;
      }

      var shown = text;
      if (!fits(text)) {
        // The fewest characters to drop from the start.
        var low = 1, high = text.length;
        while (low < high) {
          final mid = (low + high) ~/ 2;
          if (fits('…${text.substring(mid)}')) {
            high = mid;
          } else {
            low = mid + 1;
          }
        }
        shown = '…${text.substring(low)}';
      }
      return Tooltip(
        message: text,
        child: Text(shown, maxLines: 1, softWrap: false, style: style),
      );
    },
  );
}
