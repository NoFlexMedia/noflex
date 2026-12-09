// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's playlists: the tab's grid, a playlist's page (play, keep,
// rename, delete, reorder, remove), adding to one from the shared menu,
// and smart playlists, whose tracks are whatever matches their rules.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/add_to_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/create_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/delete_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/music_playlist_page.req.gql.dart';
import '../../../graphql/queries/__generated__/music_playlists.req.gql.dart';
import '../../../graphql/queries/__generated__/playlist_menu.req.gql.dart';
import '../../../graphql/queries/__generated__/set_playlist_items.req.gql.dart';
import '../../../graphql/queries/__generated__/update_playlist.req.gql.dart';
import '../../../graphql/query.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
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
  });

  final String id;
  final String title;
  final String? overview;
  final bool smart;
  final WorkSummary? cover;
}

/// The listener's playlists, a page at a time.
Pager<MusicPlaylist> musicPlaylistPager() => Pager((after) async {
  final data = await getIt<GraphqlService>().run(
    GMusicPlaylistsReq(
      (b) => b
        ..fetchPolicy = FetchPolicy.NetworkOnly
        ..vars.after = after,
    ),
  );
  final info = data.playlists.pageInfo;
  return (
    [
      for (final list in data.playlists.nodes)
        MusicPlaylist(
          id: list.id,
          title: list.title,
          overview: list.overview,
          smart: list.smart,
          cover: switch (list.items.nodes.firstOrNull?.work) {
            final work? => WorkSummary.fromCard(work),
            null => null,
          },
        ),
    ],
    info.hasNextPage ? info.endCursor : null,
  );
});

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
      art: cover == null ? const _EmptyCover() : null,
      title: list.title,
      subtitle: list.smart ? 'Smart playlist' : 'Playlist',
      onTap: open,
      onMenu: open,
    );
  }
}

const _blank = WorkSummary(id: '', kind: 'TRACK', libraryId: '', title: '');

class _EmptyCover extends StatelessWidget {
  const _EmptyCover();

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

/// Asks which playlist [works] go in, or makes a new one for them. Smart
/// playlists choose their own tracks, so they aren't offered.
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
      for (final list in data.playlists.nodes) NfOption(list.id, list.title),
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

// ---- a playlist's page -----------------------------------------------------------

/// One entry of a playlist: its id names it in a change.
typedef _Entry = ({String id, GPlayTargetKind kind, MusicTrack? track});

class MusicPlaylistPage extends StatefulWidget {
  const MusicPlaylistPage({super.key, required this.id, this.seed});
  final String id;
  final MusicPlaylist? seed;

  @override
  State<MusicPlaylistPage> createState() => _MusicPlaylistPageState();
}

enum _ListAct { rename, rules, delete }

class _MusicPlaylistPageState extends State<MusicPlaylistPage> {
  final _entries = signal<List<_Entry>>(const []);
  late final _title = signal(widget.seed?.title ?? '');
  final _overview = signal<String?>(null);
  late final _smart = signal(widget.seed?.smart ?? false);
  final _rules = signal<Object?>(null);
  final _loading = signal(true);
  final _error = signal<Object?>(null);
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
      final entries = <_Entry>[];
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
        batch(() {
          _title.value = list.title;
          _overview.value = list.overview;
          _smart.value = list.smart;
          _rules.value = list.smartRules?.value;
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

  Future<void> _save(List<_Entry> next) async {
    final before = _entries.peek();
    _entries.value = next;
    final ok = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetPlaylistItemsReq(
          (b) => b.vars
            ..id = widget.id
            ..items = ListBuilder([
              for (final entry in next)
                GPlayTargetInput(
                  (t) => t
                    ..kind = entry.kind
                    ..id = entry.id,
                ),
            ]),
        ),
      ),
    );
    if (ok == null) {
      _entries.value = before;
    } else {
      _changed = true;
    }
  }

  Future<void> _menu() async {
    final choice = await pickOption<_ListAct>(
      title: _title.peek(),
      options: [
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
    );
    switch (choice) {
      case null:
        return;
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
        return CustomScrollView(
          slivers: [
            SliverPadding(
              padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 8),
              sliver: SliverToBoxAdapter(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(_title.value, style: NfType.pageTitle),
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
            else if (smart)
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
                  onReorderItem: (from, to) {
                    final next = [...entries];
                    final moving = next.removeAt(from);
                    next.insert(to.clamp(0, next.length), moving);
                    unawaited(_save(next));
                  },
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
                      onDismissed: (_) => unawaited(
                        _save([
                          for (final each in entries)
                            if (each.id != entry.id) each,
                        ]),
                      ),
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
