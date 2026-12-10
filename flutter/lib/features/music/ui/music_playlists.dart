// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's playlists: the tab's grids (the listener's own, then those shared
// with them), a playlist's page (play, keep, rename, delete, reorder,
// remove, share, or for one shared with them save a copy), adding to one
// from the shared menu, and smart playlists, whose tracks are whatever
// matches their rules.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/add_to_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/copy_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/create_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/delete_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/music_playlist_page.req.gql.dart';
import '../../../graphql/queries/__generated__/music_playlists.req.gql.dart';
import '../../../graphql/queries/__generated__/playlist_menu.req.gql.dart';
import '../../../graphql/queries/__generated__/search_playlists.req.gql.dart';
import '../../../graphql/queries/__generated__/set_playlist_items.req.gql.dart';
import '../../../graphql/queries/__generated__/shared_playlists.req.gql.dart';
import '../../../graphql/queries/fragments/__generated__/playlist_card_fields.data.gql.dart';
import '../../../graphql/queries/__generated__/unshare_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/update_playlist.req.gql.dart';
import '../../../graphql/query.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/session.dart';
import '../../../services/toast_service.dart';
import '../../../services/tokens.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_field.dart';
import '../../../widgets/nf_overlays.dart';
import '../../../widgets/nf_state.dart';
import '../../detail/work_actions.dart';
import '../music_models.dart';
import '../music_service.dart';
import '../offline/music_offline.dart';
import 'music_widgets.dart';
import 'playlist_files.dart';
import 'playlist_share.dart';
import 'smart_playlist_editor.dart';
import 'track_row.dart';
import 'music_motion.dart';

/// A playlist as Music's grid draws it.
class MusicPlaylist {
  const MusicPlaylist({
    required this.id,
    required this.title,
    this.overview,
    this.smart = false,
    this.cover,
    this.access = GPlaylistAccess.OWNER,
    this.ownerId,
    this.ownerName,
  });

  factory MusicPlaylist.of(GPlaylistCardFields list) => MusicPlaylist(
    id: list.id,
    title: list.title,
    overview: list.overview,
    smart: list.smart,
    cover: playlistCover(list.id, list.title, list.coverUrl),
    access: list.access,
    ownerId: list.owner?.id,
    ownerName: list.owner?.name,
  );

  final String id;
  final String title;
  final String? overview;
  final bool smart;

  /// Its cover mosaic, as a work [MusicArt] draws; null without one.
  final WorkSummary? cover;
  final GPlaylistAccess access;
  final String? ownerId;
  final String? ownerName;

  /// Someone else's, shared with the listener.
  bool get sharedWithMe => ownerId != null && ownerId != viewerId();
}

/// Who's signed in, to tell their playlists from those shared with them.
String? viewerId() => getIt<SessionService>().viewer.peek()?.id;

/// Whose a playlist is, as its card and page say: "Ana’s".
String whose(String? name) => name == null ? 'Shared' : '$name’s';

/// The listener's playlists a page at a time, then those shared with them:
/// the first of those comes with the last of their own, so the section
/// shows without a scroll asking for more.
Pager<MusicPlaylist> musicPlaylistPager() => Pager((after) async {
  final graphql = getIt<GraphqlService>();
  const sharedMark = 'shared:';
  Future<(List<MusicPlaylist>, String?)> shared(String? cursor) async {
    final data = await graphql.run(
      GSharedPlaylistsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.after = cursor,
      ),
    );
    final info = data.sharedPlaylists.pageInfo;
    return (
      [for (final list in data.sharedPlaylists.nodes) MusicPlaylist.of(list)],
      info.hasNextPage ? '$sharedMark${info.endCursor}' : null,
    );
  }

  if (after != null && after.startsWith(sharedMark)) {
    return shared(after.substring(sharedMark.length));
  }
  final data = await graphql.run(
    GMusicPlaylistsReq(
      (b) => b
        ..fetchPolicy = FetchPolicy.NetworkOnly
        ..vars.after = after,
    ),
  );
  final own = [for (final list in data.playlists.nodes) MusicPlaylist.of(list)];
  final info = data.playlists.pageInfo;
  if (info.hasNextPage) return (own, info.endCursor);
  final (theirs, next) = await shared(null);
  return ([...own, ...theirs], next);
});

/// The Playlists tab's grids: the listener's own, then "Shared with you".
List<Widget> playlistSlivers(
  BuildContext context,
  Pager<MusicPlaylist> pager, {
  required VoidCallback onChanged,
}) {
  final items = pager.items.value;
  final gutter = context.gutter;
  if (items.isEmpty) {
    return [
      SliverToBoxAdapter(
        child: pager.loading.value
            ? Padding(
                padding: EdgeInsets.symmetric(horizontal: gutter, vertical: 8),
                child: const MusicGridSkeleton(),
              )
            : pager.error.value != null
            ? NfState.error(
                title: 'Couldn’t load your playlists',
                message: pager.error.value.toString(),
                retry: () => unawaited(pager.refresh()),
              )
            : const MusicEmpty(
                'No playlists yet. Make one here, or add tracks to one from '
                'their menu.',
              ),
      ),
    ];
  }
  final own = [
    for (final list in items)
      if (!list.sharedWithMe) list,
  ];
  final shared = [
    for (final list in items)
      if (list.sharedWithMe) list,
  ];
  Widget grid(List<MusicPlaylist> lists) => SliverPadding(
    padding: EdgeInsets.symmetric(horizontal: gutter, vertical: 8),
    sliver: SliverGrid.builder(
      gridDelegate: musicGrid(MediaQuery.sizeOf(context).width),
      itemCount: lists.length,
      itemBuilder: (context, index) =>
          MusicPlaylistCard(list: lists[index], onChanged: onChanged),
    ),
  );
  return [
    if (own.isNotEmpty) grid(own),
    if (shared.isNotEmpty) ...[
      SliverPadding(
        padding: EdgeInsets.symmetric(horizontal: gutter),
        sliver: const SliverToBoxAdapter(
          child: MusicSectionHead('Shared with you'),
        ),
      ),
      grid(shared),
    ],
  ];
}

/// The playlists tab's actions above its grid.
class PlaylistActions extends StatelessWidget {
  const PlaylistActions({super.key, required this.onChanged});
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return Padding(
      padding: EdgeInsets.fromLTRB(gutter, 4, gutter, 4),
      child: Wrap(
        spacing: 10,
        runSpacing: 10,
        children: [
          NfButton(
            label: 'New playlist',
            icon: const Icon(PhosphorIconsRegular.plus, size: 16),
            onPressed: () => unawaited(() async {
              if (await createMusicPlaylist() != null) onChanged();
            }()),
          ),
          NfButton(
            label: 'New smart playlist',
            icon: const Icon(PhosphorIconsRegular.sparkle, size: 16),
            onPressed: () => unawaited(() async {
              final made = await getIt<NavService>().push<bool>(
                const SmartPlaylistEditor(),
              );
              if (made == true) onChanged();
            }()),
          ),
          NfButton(
            label: 'Import',
            style: NfButtonStyle.ghost,
            icon: const Icon(PhosphorIconsRegular.fileArrowUp, size: 16),
            onPressed: () => unawaited(() async {
              final id = await importPlaylistFile();
              if (id == null) return;
              onChanged();
              await getIt<NavService>().push<bool>(MusicPlaylistPage(id: id));
            }()),
          ),
        ],
      ),
    );
  }
}

class MusicPlaylistCard extends StatelessWidget {
  const MusicPlaylistCard({super.key, required this.list, this.onChanged});
  final MusicPlaylist list;
  final VoidCallback? onChanged;

  @override
  Widget build(BuildContext context) {
    final cover = list.cover;
    void open() => unawaited(() async {
      final changed = await getIt<NavService>().push<bool>(
        MusicPlaylistPage(id: list.id, seed: list),
      );
      if (changed == true) onChanged?.call();
    }());
    return MusicCard(
      work: cover ?? _blank,
      art: cover == null ? const PlaylistPlaceholder() : null,
      playing: false,
      title: list.title,
      subtitle: list.sharedWithMe
          ? whose(list.ownerName)
          : list.smart
          ? 'Smart playlist'
          : 'Playlist',
      onTap: open,
      onMenu: open,
    );
  }
}

/// Search's playlists that match [text], the listener's own and those
/// shared with them; empty for none or a failure, which the rest of the
/// search shows anyway.
Future<List<MusicPlaylist>> searchMusicPlaylists(String text) async {
  try {
    final data = await getIt<GraphqlService>().run(
      GSearchPlaylistsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.text = text,
      ),
    );
    return [for (final list in data.searchPlaylists) MusicPlaylist.of(list)];
  } on Exception {
    return const [];
  }
}

/// Search's group of playlists: a row of their cards.
class PlaylistSearchStrip extends StatelessWidget {
  const PlaylistSearchStrip({super.key, required this.lists});
  final List<MusicPlaylist> lists;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return Padding(
      padding: const EdgeInsets.only(top: 6, bottom: 18),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: EdgeInsets.symmetric(horizontal: gutter),
            child: const NfSectionHead('Playlists'),
          ),
          const SizedBox(height: 10),
          SizedBox(
            height: 212,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              padding: EdgeInsets.symmetric(horizontal: gutter),
              itemCount: lists.length,
              separatorBuilder: (_, _) => const SizedBox(width: 14),
              itemBuilder: (context, index) => SizedBox(
                width: 150,
                child: MusicPlaylistCard(list: lists[index]),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

const _blank = WorkSummary(id: '', kind: 'TRACK', libraryId: '', title: '');

/// A playlist's cover before any of its albums has one.
class PlaylistPlaceholder extends StatelessWidget {
  const PlaylistPlaceholder({super.key});

  @override
  Widget build(BuildContext context) => AspectRatio(
    aspectRatio: 1,
    child: DecoratedBox(
      decoration: BoxDecoration(
        color: NfColors.surface2,
        borderRadius: BorderRadius.circular(NfRadii.m),
      ),
      child: const Icon(
        PhosphorIconsRegular.playlist,
        size: 36,
        color: NfColors.text3,
      ),
    ),
  );
}

// ---- adding ----------------------------------------------------------------

/// Asks which playlist [works] go in, or makes a new one for them: the
/// listener's own, or one shared with them to edit. Smart playlists choose
/// their own tracks, so they aren't offered.
Future<void> addToMusicPlaylist(List<WorkSummary> works) async {
  if (works.isEmpty) return;
  final graphql = getIt<GraphqlService>();
  final toasts = getIt<ToastService>();
  final data = await toasts.attempt(
    () => graphql.run(
      GPlaylistMenuReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
    ),
  );
  if (data == null) return;
  const fresh = '\u0000new';
  final choice = await pickOption<String>(
    title: 'Add to playlist',
    options: [
      const NfOption(
        fresh,
        'New playlist…',
        leading: Icon(PhosphorIconsRegular.plus, size: 18),
      ),
      for (final list in data.playlists.nodes)
        if (!list.smart) NfOption(list.id, list.title),
      for (final list in data.sharedPlaylists.nodes)
        if (!list.smart && list.access == GPlaylistAccess.EDIT)
          NfOption(list.id, list.title, detail: whose(list.owner?.name)),
    ],
  );
  if (choice == null) return;
  final id = choice == fresh ? await createMusicPlaylist() : choice;
  if (id == null) return;
  await toasts.attempt(
    () => graphql.run(
      GAddToPlaylistReq(
        (b) => b.vars
          ..id = id
          ..items = ListBuilder([
            for (final work in works) playTarget(work.id),
          ]),
      ),
    ),
    success: 'Added to playlist',
  );
}

/// Asks for a title and makes the playlist; its id, or null.
Future<String?> createMusicPlaylist() async {
  final title = await promptText(
    title: 'New playlist',
    label: 'Title',
    hint: 'Sunday night',
    action: 'Create',
  );
  if (title == null) return null;
  final data = await getIt<ToastService>().attempt(
    () => getIt<GraphqlService>().run(
      GCreatePlaylistReq((b) => b.vars.title = title),
    ),
    success: 'Playlist created',
  );
  return data?.createPlaylist.id;
}

/// One line of text from a sheet; null when dismissed or left empty.
Future<String?> promptText({
  required String title,
  required String action,
  String? label,
  String? hint,
  String initial = '',
}) => getIt<NavService>().openSheet<String>(
  (_) => _PromptSheet(
    title: title,
    action: action,
    label: label,
    hint: hint,
    initial: initial,
  ),
);

class _PromptSheet extends StatefulWidget {
  const _PromptSheet({
    required this.title,
    required this.action,
    required this.initial,
    this.label,
    this.hint,
  });

  final String title;
  final String action;
  final String initial;
  final String? label;
  final String? hint;

  @override
  State<_PromptSheet> createState() => _PromptSheetState();
}

class _PromptSheetState extends State<_PromptSheet> {
  late final _text = TextEditingController(text: widget.initial);
  late final _ready = signal(widget.initial.trim().isNotEmpty);

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _done() {
    final value = _text.text.trim();
    if (value.isNotEmpty) Navigator.of(context).pop(value);
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.only(
      bottom: context.windowClass.isCompact
          ? MediaQuery.viewInsetsOf(context).bottom
          : 0,
    ),
    child: SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.all(22),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(widget.title, style: NfType.sectionTitle),
            const SizedBox(height: 16),
            NfField(
              controller: _text,
              voice: true,
              label: widget.label,
              hint: widget.hint,
              autofocus: true,
              textInputAction: TextInputAction.done,
              onChanged: (value) => _ready.value = value.trim().isNotEmpty,
              onSubmitted: (_) => _done(),
            ),
            const SizedBox(height: 20),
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
                    label: widget.action,
                    style: NfButtonStyle.primary,
                    onPressed: _ready.value ? _done : null,
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    ),
  );
}

/// [entries] with [id] moved to just after [after], or to the top for null.
/// An entry gone from under it leaves the list as it is; a place gone puts
/// it at the end.
List<PlaylistEntry> movedAfter(
  List<PlaylistEntry> entries,
  String id,
  String? after,
) {
  final moving = entries.where((entry) => entry.id == id).firstOrNull;
  if (moving == null) return entries;
  final rest = [
    for (final entry in entries)
      if (entry.id != id) entry,
  ];
  final at = after == null
      ? 0
      : switch (rest.indexWhere((entry) => entry.id == after)) {
          -1 => rest.length,
          final found => found + 1,
        };
  return rest..insert(at, moving);
}

// ---- a playlist's page -----------------------------------------------------------

/// One entry of a playlist: its id names it in a change.
typedef PlaylistEntry = ({String id, GPlayTargetKind kind, MusicTrack? track});

class MusicPlaylistPage extends StatefulWidget {
  const MusicPlaylistPage({super.key, required this.id, this.seed});
  final String id;
  final MusicPlaylist? seed;

  @override
  State<MusicPlaylistPage> createState() => _MusicPlaylistPageState();
}

enum _ListAct { share, rename, rules, export, delete, copy, leave }

class _MusicPlaylistPageState extends State<MusicPlaylistPage> {
  final _entries = signal<List<PlaylistEntry>>(const []);
  late final _title = signal(widget.seed?.title ?? '');
  final _overview = signal<String?>(null);
  late final _smart = signal(widget.seed?.smart ?? false);
  final _rules = signal<Object?>(null);
  late final _access = signal(widget.seed?.access ?? GPlaylistAccess.OWNER);
  late final _ownerName = signal(widget.seed?.ownerName);
  late final _cover = signal(widget.seed?.cover);
  final _loading = signal(true);
  final _error = signal<Object?>(null);

  /// The version the entries were read at, sent with a change so one made
  /// against someone else's newer edit is refused rather than undoing it.
  int? _version;
  var _changed = false;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    _loading.value = true;
    _error.value = null;
    try {
      final entries = <PlaylistEntry>[];
      String? after;
      do {
        final data = await getIt<GraphqlService>().run(
          GMusicPlaylistPageReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.id = widget.id
              ..vars.after = after,
          ),
        );
        final list = data.playlist;
        if (list == null) throw const ApiError('That playlist is gone.');
        _version = list.version;
        batch(() {
          _title.value = list.title;
          _overview.value = list.overview;
          _smart.value = list.smart;
          _rules.value = list.smartRules?.value;
          _access.value = list.access;
          _ownerName.value = list.owner?.id == viewerId()
              ? null
              : list.owner?.name;
          _cover.value = playlistCover(list.id, list.title, list.coverUrl);
        });
        for (final node in list.items.nodes) {
          final work = node.work;
          entries.add((
            id: node.id,
            kind: node.kind,
            track: work != null && work.kind == GWorkKind.TRACK
                ? MusicTrack.of(work)
                : null,
          ));
        }
        final info = list.items.pageInfo;
        after = info.hasNextPage ? info.endCursor : null;
      } while (after != null && entries.length < 1000);
      if (mounted) _entries.value = entries;
    } on Exception catch (error) {
      if (mounted) _error.value = error;
    } finally {
      if (mounted) _loading.value = false;
    }
  }

  List<MusicTrack> get _tracks => [
    for (final entry in _entries.peek()) ?entry.track,
  ];

  /// Saves [entries] as the playlist's, made on [_version]; the new version.
  Future<int> _send(List<PlaylistEntry> entries) async {
    final data = await getIt<GraphqlService>().run(
      GSetPlaylistItemsReq(
        (b) => b.vars
          ..id = widget.id
          ..version = _version
          ..items = ListBuilder([
            for (final entry in entries)
              GPlayTargetInput(
                (t) => t
                  ..kind = entry.kind
                  ..id = entry.id,
              ),
          ]),
      ),
    );
    _changed = true;
    return _version = data.setPlaylistItems.version;
  }

  /// Makes one change ([edit] of the entries: a removal or a move) and saves
  /// it. Refused because someone else changed the playlist since it was
  /// read, it reads the playlist again and makes the same change on what's
  /// there now.
  Future<void> _edit(
    List<PlaylistEntry> Function(List<PlaylistEntry> entries) edit,
  ) async {
    final before = _entries.peek();
    _entries.value = edit(before);
    final toasts = getIt<ToastService>();
    try {
      await _send(_entries.peek());
    } on ApiError catch (error) {
      if (!error.codes.contains('CONFLICT')) {
        _entries.value = before;
        toasts.show(error.message, kind: ToastKind.error);
        return;
      }
      await _load();
      if (!mounted) return;
      _entries.value = edit(_entries.peek());
      final saved = await toasts.attempt(() => _send(_entries.peek()));
      if (saved == null) await _load();
    } on SessionExpired {
      _entries.value = before;
    } on Exception catch (error) {
      _entries.value = before;
      toasts.show(error.toString(), kind: ToastKind.error);
    }
  }

  void _move(int from, int to) {
    final entries = _entries.peek();
    final moving = entries[from].id;
    final rest = [...entries]..removeAt(from);
    final at = to.clamp(0, rest.length);
    // Where it goes is named by the entry it follows, which still means
    // the same place once someone else's change is read.
    final after = at == 0 ? null : rest[at - 1].id;
    unawaited(_edit((list) => movedAfter(list, moving, after)));
  }

  void _remove(String id) => unawaited(
    _edit(
      (list) => [
        for (final each in list)
          if (each.id != id) each,
      ],
    ),
  );

  Future<void> _saveCopy() async {
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GCopyPlaylistReq((b) => b.vars.id = widget.id),
      ),
    );
    if (data == null) return;
    final copy = data.copyPlaylist;
    _changed = true;
    getIt<ToastService>().show(
      'Saved a copy to your playlists',
      kind: ToastKind.success,
      actionLabel: 'Open',
      action: () => unawaited(
        getIt<NavService>().push<bool>(MusicPlaylistPage(id: copy.id)),
      ),
    );
  }

  Future<void> _leave() async {
    final me = viewerId();
    if (me == null) return;
    final sure = await confirmAction(
      title: 'Remove “${_title.peek()}”?',
      message:
          'It’s no longer shared with you. ${whose(_ownerName.peek())} '
          'playlist stays as it is.',
      confirmLabel: 'Remove',
      danger: true,
    );
    if (!sure) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GUnsharePlaylistReq(
          (b) => b.vars
            ..id = widget.id
            ..userId = me,
        ),
      ),
      success: 'Removed from your playlists',
    );
    if (done == null) return;
    unawaited(getIt<MusicOffline>().removeSource('playlist:${widget.id}'));
    if (mounted) Navigator.of(context).pop(true);
  }

  Future<void> _menu() async {
    final owner = _access.peek() == GPlaylistAccess.OWNER;
    final theirs = _ownerName.peek() != null;
    final choice = await pickOption<_ListAct>(
      title: _title.peek(),
      subtitle: theirs ? '${whose(_ownerName.peek())} playlist' : null,
      options: [
        if (theirs) ...[
          const NfOption(
            _ListAct.copy,
            'Save a copy',
            leading: Icon(PhosphorIconsRegular.copy, size: 18),
          ),
          const NfOption(
            _ListAct.leave,
            'Remove from my playlists',
            leading: Icon(PhosphorIconsRegular.signOut, size: 18),
          ),
        ],
        const NfOption(
          _ListAct.export,
          'Export as M3U8',
          leading: Icon(PhosphorIconsRegular.export, size: 18),
        ),
        if (owner) ...[
          const NfOption(
            _ListAct.share,
            'Share',
            leading: Icon(PhosphorIconsRegular.usersThree, size: 18),
          ),
          const NfOption(
            _ListAct.rename,
            'Rename',
            leading: Icon(PhosphorIconsRegular.pencilSimple, size: 18),
          ),
          if (_smart.peek())
            const NfOption(
              _ListAct.rules,
              'Edit rules',
              leading: Icon(PhosphorIconsRegular.sliders, size: 18),
            ),
          const NfOption(
            _ListAct.delete,
            'Delete playlist',
            leading: Icon(PhosphorIconsRegular.trash, size: 18),
          ),
        ],
      ],
    );
    switch (choice) {
      case null:
        return;
      case _ListAct.share:
        await openPlaylistShare(widget.id, _title.peek());
      case _ListAct.export:
        await exportPlaylistFile(widget.id, _title.peek());
      case _ListAct.copy:
        await _saveCopy();
      case _ListAct.leave:
        await _leave();
      case _ListAct.rename:
        final title = await promptText(
          title: 'Rename playlist',
          label: 'Title',
          initial: _title.peek(),
          action: 'Save',
        );
        if (title == null) return;
        final data = await getIt<ToastService>().attempt(
          () => getIt<GraphqlService>().run(
            GUpdatePlaylistReq(
              (b) => b.vars
                ..id = widget.id
                ..title = title,
            ),
          ),
        );
        if (data != null) {
          _title.value = data.updatePlaylist.title;
          _changed = true;
        }
      case _ListAct.rules:
        final saved = await getIt<NavService>().push<bool>(
          SmartPlaylistEditor(
            playlistId: widget.id,
            title: _title.peek(),
            stored: _rules.peek(),
          ),
        );
        if (saved == true) {
          _changed = true;
          await _load();
        }
      case _ListAct.delete:
        final sure = await confirmAction(
          title: 'Delete “${_title.peek()}”?',
          message: 'The playlist goes; its music stays in your library.',
          confirmLabel: 'Delete',
          danger: true,
        );
        if (!sure) return;
        final data = await getIt<ToastService>().attempt(
          () => getIt<GraphqlService>().run(
            GDeletePlaylistReq((b) => b.vars.id = widget.id),
          ),
          success: 'Playlist deleted',
        );
        if (data != null) {
          unawaited(
            getIt<MusicOffline>().removeSource('playlist:${widget.id}'),
          );
          if (mounted) Navigator.of(context).pop(true);
        }
    }
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(
      backgroundColor: Colors.transparent,
      surfaceTintColor: Colors.transparent,
      foregroundColor: NfColors.text,
      leading: BackButton(onPressed: () => Navigator.of(context).pop(_changed)),
      actions: [
        NfIconButton(
          icon: PhosphorIconsRegular.dotsThree,
          label: 'More for this playlist',
          onPressed: () => unawaited(_menu()),
        ),
      ],
    ),
    body: SignalBuilder(
      builder: (context) {
        final entries = _entries.value;
        final gutter = context.gutter;
        final music = getIt<MusicService>();
        final offline = getIt<MusicOffline>();
        final key = 'playlist:${widget.id}';
        final kept = offline.manifest.value.source(key) != null;
        final keeping = offline.keeping.value.contains(key);
        final progress = offline.progressOf(key);
        if (_error.value != null && entries.isEmpty) {
          return NfState.error(
            title: 'Couldn’t open this playlist',
            message: _error.value.toString(),
            retry: () => unawaited(_load()),
          );
        }
        final tracks = _tracks;
        final smart = _smart.value;
        final access = _access.value;
        // Only the owner edits a smart playlist, through its rules.
        final editable = !smart && access != GPlaylistAccess.LISTEN;
        final cover = _cover.value;
        final ownerName = _ownerName.value;
        return CustomScrollView(
          slivers: [
            SliverPadding(
              padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 8),
              sliver: SliverToBoxAdapter(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    SizedBox.square(
                      dimension: 160,
                      child: cover == null
                          ? const PlaylistPlaceholder()
                          : MusicArt(work: cover, radius: NfRadii.m),
                    ),
                    const SizedBox(height: 16),
                    Text(_title.value, style: NfType.pageTitle),
                    if (ownerName != null) ...[
                      const SizedBox(height: 2),
                      Text(
                        switch (access) {
                          GPlaylistAccess.EDIT =>
                            '${whose(ownerName)} playlist · you can edit it',
                          GPlaylistAccess.LISTEN =>
                            '${whose(ownerName)} playlist, shared with you',
                          // An administrator's reach over anyone's.
                          _ => '${whose(ownerName)} playlist',
                        },
                        style: nfText(14.5, weight: 550, color: NfColors.text2),
                      ),
                    ],
                    const SizedBox(height: 6),
                    Wrap(
                      spacing: 6,
                      children: [
                        if (smart)
                          const NfChip(
                            'Smart',
                            icon: PhosphorIconsRegular.sparkle,
                          ),
                        NfChip(
                          '${tracks.length} '
                          '${tracks.length == 1 ? 'track' : 'tracks'}',
                        ),
                        if (kept)
                          NfChip(
                            progress.done < progress.total
                                ? 'Downloading ${progress.done}/${progress.total}'
                                : 'Downloaded',
                            icon: PhosphorIconsRegular.downloadSimple,
                            tone: ChipTone.success,
                          ),
                      ],
                    ),
                    if (_overview.value case final text?
                        when text.isNotEmpty) ...[
                      const SizedBox(height: 8),
                      Text(text, style: NfType.small),
                    ],
                    const SizedBox(height: 14),
                    Wrap(
                      spacing: 10,
                      runSpacing: 10,
                      children: [
                        NfButton(
                          label: 'Play',
                          style: NfButtonStyle.primary,
                          busy: music.preparing.value == widget.id,
                          icon: const Icon(PhosphorIconsFill.play, size: 16),
                          onPressed: tracks.isEmpty
                              ? null
                              : () => unawaited(
                                  music.playSource(
                                    playlistSource(widget.id),
                                    label: widget.id,
                                  ),
                                ),
                        ),
                        NfButton(
                          label: 'Shuffle',
                          icon: const Icon(
                            PhosphorIconsRegular.shuffle,
                            size: 16,
                          ),
                          onPressed: tracks.isEmpty
                              ? null
                              : () => unawaited(
                                  music.playSource(
                                    playlistSource(widget.id),
                                    shuffle: true,
                                  ),
                                ),
                        ),
                        NfButton(
                          label: kept ? 'Remove download' : 'Download',
                          busy: keeping,
                          icon: Icon(
                            kept
                                ? PhosphorIconsRegular.trash
                                : PhosphorIconsRegular.downloadSimple,
                            size: 16,
                          ),
                          onPressed: tracks.isEmpty
                              ? null
                              : () => unawaited(
                                  kept
                                      ? offline.removeSource(key)
                                      : offline.keepPlaylist(
                                          widget.id,
                                          _title.peek(),
                                          smart: smart,
                                        ),
                                ),
                        ),
                        if (ownerName == null)
                          NfButton(
                            label: 'Share',
                            icon: const Icon(
                              PhosphorIconsRegular.usersThree,
                              size: 16,
                            ),
                            onPressed: () => unawaited(
                              openPlaylistShare(widget.id, _title.peek()),
                            ),
                          )
                        else
                          NfButton(
                            label: 'Save a copy',
                            icon: const Icon(
                              PhosphorIconsRegular.copy,
                              size: 16,
                            ),
                            onPressed: () => unawaited(_saveCopy()),
                          ),
                      ],
                    ),
                  ],
                ),
              ),
            ),
            if (_loading.value && entries.isEmpty)
              SliverPadding(
                padding: EdgeInsets.symmetric(horizontal: context.gutter),
                sliver: const SliverToBoxAdapter(
                  child: TrackRowsSkeleton(art: true),
                ),
              )
            else if (tracks.isEmpty)
              SliverToBoxAdapter(
                child: MusicEmpty(
                  smart
                      ? 'Nothing matches these rules yet.'
                      : 'Nothing here yet. Add tracks from any track’s '
                            'menu.',
                ),
              )
            else if (!editable)
              SliverPadding(
                padding: EdgeInsets.symmetric(horizontal: gutter - 4),
                sliver: SliverList.builder(
                  itemCount: tracks.length,
                  itemBuilder: (context, index) => TrackRow(
                    track: tracks[index],
                    showArt: true,
                    onTap: () => unawaited(
                      music.playSource(
                        playlistSource(widget.id),
                        startWorkId: tracks[index].id,
                      ),
                    ),
                  ),
                ),
              )
            else
              SliverPadding(
                padding: EdgeInsets.symmetric(horizontal: gutter - 4),
                sliver: SliverReorderableList(
                  itemCount: entries.length,
                  onReorderItem: _move,
                  itemBuilder: (context, index) {
                    final entry = entries[index];
                    final track = entry.track;
                    return Dismissible(
                      key: ValueKey(entry.id),
                      direction: DismissDirection.endToStart,
                      background: Container(
                        alignment: Alignment.centerRight,
                        padding: const EdgeInsets.only(right: 22),
                        color: NfColors.dangerSoft,
                        child: const Icon(
                          PhosphorIconsRegular.trash,
                          color: NfColors.danger,
                          size: 20,
                        ),
                      ),
                      onDismissed: (_) => _remove(entry.id),
                      child: Row(
                        children: [
                          Expanded(
                            child: track == null
                                ? const SizedBox(height: 56)
                                : TrackRow(
                                    track: track,
                                    showArt: true,
                                    onTap: () => unawaited(
                                      music.playSource(
                                        playlistSource(widget.id),
                                        startWorkId: track.id,
                                      ),
                                    ),
                                  ),
                          ),
                          ReorderableDragStartListener(
                            index: index,
                            child: const Padding(
                              padding: EdgeInsets.all(10),
                              child: Icon(
                                PhosphorIconsRegular.dotsSixVertical,
                                size: 18,
                                color: NfColors.text3,
                              ),
                            ),
                          ),
                        ],
                      ),
                    );
                  },
                ),
              ),
            const SliverToBoxAdapter(child: SizedBox(height: 120)),
          ],
        );
      },
    ),
  );
}
