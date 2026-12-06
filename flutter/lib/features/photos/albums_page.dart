// SPDX-License-Identifier: AGPL-3.0-only
//
// Albums, as the web's `/photos/albums`: the viewer's own and those shared
// with them, and one album's page with its photos, who it's shared with,
// its activity and its links.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/delete_photo_album.req.gql.dart';
import '../../graphql/queries/__generated__/photo_album_page.req.gql.dart';
import '../../graphql/queries/__generated__/photo_albums.req.gql.dart';
import '../../graphql/queries/__generated__/remove_photo_album_member.req.gql.dart';
import '../../layout/window.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_press.dart';
import '../../widgets/nf_state.dart';
import '../browse/work_browser.dart';
import 'album_sheets.dart';
import 'backup/device_library.dart';
import 'link_sheet.dart';
import 'photo_actions.dart' as act;
import 'photo_tile.dart';
import 'photos_service.dart';
import 'scope_view.dart';
import 'scoped_timeline.dart';
import 'social/album_panel.dart';
import 'social/album_social.dart';
import 'social/photo_thread.dart';
import 'thumbhash.dart';
import 'upload_from_device.dart';
import 'upload_tray.dart';

/// A square picture: its ThumbHash, the thumbnail over it.
class ThumbSquare extends StatelessWidget {
  const ThumbSquare({
    super.key,
    this.thumbUrl,
    this.thumbhash,
    this.radius = NfRadii.m,
    this.empty,
  });

  final String? thumbUrl;
  final String? thumbhash;
  final double radius;

  /// What stands in when there's no picture at all.
  final Widget? empty;

  @override
  Widget build(BuildContext context) => ClipRRect(
    borderRadius: BorderRadius.circular(radius),
    child: ColoredBox(
      color: NfColors.surface2,
      child: Stack(
        fit: StackFit.expand,
        children: [
          if (thumbhash case final hash?)
            Image(image: ThumbHashImage(hash), fit: BoxFit.cover),
          if (thumbUrl case final url?)
            Image(
              image: photoImage(url),
              fit: BoxFit.cover,
              errorBuilder: (_, _, _) => const SizedBox.shrink(),
            )
          else if (thumbhash == null && empty != null)
            Center(child: empty),
        ],
      ),
    ),
  );
}

class AlbumCover extends StatelessWidget {
  const AlbumCover({super.key, required this.album, this.radius = NfRadii.m});

  final act.AlbumSummary album;
  final double radius;

  @override
  Widget build(BuildContext context) => ThumbSquare(
    thumbUrl: album.coverThumbUrl,
    thumbhash: album.coverThumbhash,
    radius: radius,
    empty: const Icon(
      PhosphorIconsRegular.images,
      size: 26,
      color: NfColors.text3,
    ),
  );
}

class AlbumCard extends StatelessWidget {
  const AlbumCard({super.key, required this.album, required this.onOpen});

  final act.AlbumSummary album;
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final shared = album.memberCount > 0 || !album.owned;
    return Semantics(
      button: true,
      label: album.title,
      child: NfPressable(
        builder: (context, onPress) => InkWell(
          onTap: onOpen,
          onHighlightChanged: onPress,
          borderRadius: BorderRadius.circular(NfRadii.m),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              AspectRatio(
                aspectRatio: 1,
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    AlbumCover(album: album),
                    if (_fresh(album) case final fresh?)
                      Positioned(
                        left: 8,
                        top: 8,
                        child: Tooltip(
                          message: 'New since you last looked',
                          child: Container(
                            height: 22,
                            padding: const EdgeInsets.symmetric(horizontal: 9),
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: NfColors.accent,
                              borderRadius: BorderRadius.circular(NfRadii.pill),
                            ),
                            child: Text(
                              fresh,
                              style: nfText(
                                11.5,
                                weight: 700,
                                color: NfColors.accentInk,
                              ),
                            ),
                          ),
                        ),
                      ),
                    if (shared)
                      Positioned(
                        right: 8,
                        bottom: 8,
                        child: Container(
                          width: 26,
                          height: 26,
                          decoration: const BoxDecoration(
                            color: Color(0x80000000),
                            shape: BoxShape.circle,
                          ),
                          child: const Icon(
                            PhosphorIconsRegular.usersThree,
                            size: 14,
                            color: Colors.white,
                            semanticLabel: 'Shared',
                          ),
                        ),
                      ),
                  ],
                ),
              ),
              const SizedBox(height: 8),
              Text(
                album.title,
                style: NfType.label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              Text(
                '${album.itemCount} ${album.itemCount == 1 ? 'item' : 'items'}'
                '${album.owned ? '' : ' · ${album.ownerName ?? 'Shared'}'}',
                style: NfType.caption,
                maxLines: 1,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// New since the viewer last looked: a count, or "New" for one shared with
/// them they've never opened.
String? _fresh(act.AlbumSummary album) {
  if (album.unread > 0) {
    return '${album.unread > 99 ? '99+' : album.unread} new';
  }
  return !album.owned && album.neverSeen ? 'New' : null;
}

/// A grid of album cards, more columns as there's more room.
class AlbumGrid extends StatelessWidget {
  const AlbumGrid({super.key, required this.albums, required this.onChanged});

  final List<act.AlbumSummary> albums;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final columns = (constraints.maxWidth / 190).floor().clamp(2, 8);
      const gap = 14.0;
      final width = (constraints.maxWidth - gap * (columns - 1)) / columns;
      return Wrap(
        spacing: gap,
        runSpacing: 20,
        children: [
          for (final album in albums)
            SizedBox(
              width: width,
              child: AlbumCard(
                album: album,
                onOpen: () => unawaited(
                  getIt<NavService>()
                      .push<void>(AlbumPage(id: album.id))
                      .then((_) => onChanged()),
                ),
              ),
            ),
        ],
      );
    },
  );
}

class AlbumsPage extends StatefulWidget {
  const AlbumsPage({super.key, this.pushed = false});
  final bool pushed;

  @override
  State<AlbumsPage> createState() => _AlbumsPageState();
}

class _AlbumsPageState extends State<AlbumsPage> {
  final _albums = signal<List<act.AlbumSummary>?>(null);
  final _error = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoAlbumsReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      _albums.value = [
        for (final card in data.photoAlbums) act.AlbumSummary.fromCard(card),
      ];
      _error.value = null;
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  Future<void> _create() async {
    final album = await getIt<NavService>().openSheet<act.AlbumSummary>(
      (context) => const _NewAlbum(),
    );
    if (album == null) return;
    unawaited(_load());
    await getIt<NavService>().push<void>(AlbumPage(id: album.id));
    unawaited(_load());
  }

  @override
  Widget build(BuildContext context) {
    final body = SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        final albums = _albums.value;
        final newAlbum = NfButton(
          label: 'New album',
          style: NfButtonStyle.primary,
          size: NfButtonSize.small,
          icon: const Icon(PhosphorIconsRegular.plus, size: 16),
          onPressed: () => unawaited(_create()),
        );
        if (albums == null) {
          if (_error.value case final error?) {
            return NfState.error(
              title: 'Albums couldn’t load',
              message: error,
              retry: () => unawaited(_load()),
            );
          }
          return Padding(
            padding: EdgeInsets.all(gutter),
            child: const NfSkeleton(height: 220),
          );
        }
        if (albums.isEmpty) {
          return NfState(
            icon: PhosphorIconsRegular.squaresFour,
            title: 'No albums yet',
            message:
                'Gather photos for a trip or a person, then share the album '
                'with people on this server or by link.',
            child: Padding(
              padding: const EdgeInsets.only(top: 16),
              child: newAlbum,
            ),
          );
        }
        final mine = [
          for (final album in albums)
            if (album.owned) album,
        ];
        final shared = [
          for (final album in albums)
            if (!album.owned) album,
        ];
        return RefreshIndicator(
          onRefresh: _load,
          child: ListView(
            padding: EdgeInsets.fromLTRB(gutter, 16, gutter, 48),
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      '${albums.length} '
                      '${albums.length == 1 ? 'album' : 'albums'}',
                      style: NfType.small,
                    ),
                  ),
                  newAlbum,
                ],
              ),
              if (mine.isNotEmpty) ...[
                const SizedBox(height: 18),
                Text('Yours', style: NfType.sectionTitle),
                const SizedBox(height: 12),
                AlbumGrid(albums: mine, onChanged: () => unawaited(_load())),
              ],
              if (shared.isNotEmpty) ...[
                const SizedBox(height: 30),
                Text('Shared with you', style: NfType.sectionTitle),
                const SizedBox(height: 12),
                AlbumGrid(albums: shared, onChanged: () => unawaited(_load())),
              ],
            ],
          ),
        );
      },
    );
    if (!widget.pushed) return body;
    return Scaffold(
      appBar: const NfPageBar(title: 'Albums'),
      body: body,
    );
  }
}

class _NewAlbum extends StatefulWidget {
  const _NewAlbum();

  @override
  State<_NewAlbum> createState() => _NewAlbumState();
}

class _NewAlbumState extends State<_NewAlbum> {
  final _title = TextEditingController();
  final _busy = signal(false);

  @override
  void dispose() {
    _title.dispose();
    super.dispose();
  }

  Future<void> _create() async {
    final title = _title.text.trim();
    if (title.isEmpty) return;
    _busy.value = true;
    final made = await getIt<ToastService>().attempt(
      () => act.createAlbum(title),
    );
    if (!mounted) return;
    _busy.value = false;
    if (made != null) Navigator.of(context).pop(made);
  }

  @override
  Widget build(BuildContext context) => Padding(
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
        Text('New album', style: NfType.sectionTitle),
        const SizedBox(height: 16),
        NfField(
          controller: _title,
          label: 'Name',
          hint: 'Summer 2026',
          autofocus: true,
          textCapitalization: TextCapitalization.sentences,
          onSubmitted: (_) => unawaited(_create()),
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
                label: 'Create',
                style: NfButtonStyle.primary,
                busy: _busy.value,
                onPressed: () => unawaited(_create()),
              ),
            ),
          ],
        ),
      ],
    ),
  );
}

/// One album: its photos, and what its owner and members can do with it.
class AlbumPage extends StatefulWidget {
  const AlbumPage({super.key, required this.id});
  final String id;

  @override
  State<AlbumPage> createState() => _AlbumPageState();
}

class _AlbumPageState extends State<AlbumPage> {
  late final _timeline = ScopedTimeline(PhotoScope.album(widget.id));
  late final _social = AlbumSocial(widget.id);
  final _album = signal<AlbumPageData?>(null);
  final _loaded = signal(false);
  final _error = signal<String?>(null);
  ScopeController? _controller;

  /// The activity panel, beside the album with room.
  final _panel = signal(false);

  /// What was new when the album was opened, then what came while the
  /// panel was shut.
  DateTime? _since;
  final _unreadAtOpen = signal(0);
  final _countedFrom = signal(DateTime.now());
  late final _unseen = computed(() {
    if (_panel.value) return 0;
    final feed = _social.feed.data.value ?? const [];
    final me = getIt<SessionService>().viewer.value?.id;
    return _unreadAtOpen.value + newSince(feed, _countedFrom.value, me);
  });
  late final void Function() _stopSeeing;
  late final void Function() _stopGaining;
  Timer? _seen;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    unawaited(_timeline.refresh().catchError((Object _) {}));
    // Looking at the album is seeing what's new in it, for the Albums list.
    _stopSeeing = effect(() {
      if (_social.feed.data.value == null) return;
      _seen?.cancel();
      _seen = Timer(const Duration(milliseconds: 1200), () {
        if (WidgetsBinding.instance.lifecycleState ==
            AppLifecycleState.resumed) {
          unawaited(_social.markSeen());
        }
      });
    });
    // Uploads sent into it join it whenever they land.
    final opened = DateTime.now();
    _stopGaining = effect(() {
      final gained = getIt<PhotosService>().albumGained.value;
      if (gained != null &&
          gained.albumId == widget.id &&
          gained.at.isAfter(opened)) {
        untracked(() => unawaited(_reload()));
      }
    });
  }

  @override
  void dispose() {
    _stopSeeing();
    _stopGaining();
    _seen?.cancel();
    _controller?.dispose();
    _social.dispose();
    _timeline.dispose();
    super.dispose();
  }

  static bool _wide(BuildContext context) =>
      MediaQuery.sizeOf(context).width >= 1100;

  void _togglePanel() {
    batch(() {
      _unreadAtOpen.value = 0;
      _countedFrom.value = DateTime.now();
    });
    if (_wide(context)) {
      _panel.value = !_panel.value;
      return;
    }
    unawaited(
      getIt<NavService>().openSheet<void>(
        (context) => SizedBox(
          height: MediaQuery.sizeOf(context).height * 0.8,
          child: Padding(
            padding: EdgeInsets.fromLTRB(
              18,
              18,
              18,
              18 + MediaQuery.viewInsetsOf(context).bottom,
            ),
            child: AlbumPanel(
              social: _social,
              since: _since,
              onOpen: (workId) {
                Navigator.of(context).pop();
                _controller?.openById(workId);
              },
            ),
          ),
        ),
      ),
    );
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoAlbumPageReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = widget.id,
        ),
      );
      final album = data.photoAlbum;
      final first = _album.peek() == null && album != null;
      batch(() {
        _album.value = album;
        _loaded.value = true;
        _error.value = null;
        if (first) {
          _since = album.unread?.since;
          _unreadAtOpen.value = album.unread?.count ?? 0;
          _countedFrom.value = DateTime.now();
          if (mounted && _wide(context)) {
            _panel.value =
                album.memberCount > 0 || album.access != GAlbumAccess.OWNER;
          }
        }
      });
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  Future<void> _reload() async {
    await Future.wait([_load(), _timeline.refresh().catchError((Object _) {})]);
  }

  ScopeController _controllerFor(AlbumPageData album) {
    final summary = act.AlbumSummary.fromCard(album);
    final controller = _controller;
    if (controller != null && controller.album?.access == summary.access) {
      return controller;
    }
    controller?.dispose();
    return _controller = ScopeController(
      source: _timeline,
      kind: ScopeKind.album,
      album: summary,
      social: _social,
      onChanged: () => unawaited(_load()),
    );
  }

  String? _ownerName(AlbumPageData album, String ownerId) {
    if (ownerId == getIt<SessionService>().viewer.value?.id) return null;
    if (ownerId == album.owner?.id) return album.owner?.name;
    for (final member in album.members) {
      if (member.userId == ownerId) return member.name ?? 'Someone';
    }
    return 'Someone';
  }

  Future<void> _addPhotos(AlbumPageData album) async {
    // Uploads land in the uploader's own library, so it takes one.
    if (getIt<SessionService>().photoLibraryId.value != null) {
      final from = await pickOption<String>(
        title: 'Add photos',
        options: [
          const NfOption(
            'library',
            'From your photos',
            leading: Icon(PhosphorIconsRegular.images, size: 20),
          ),
          NfOption(
            'device',
            hasCameraRoll ? 'From this device…' : 'From this computer…',
            detail: 'Uploaded to your library, and added here',
            leading: const Icon(PhosphorIconsRegular.uploadSimple, size: 20),
          ),
        ],
      );
      if (from == null) return;
      if (from == 'device') {
        await uploadFromDevice(albumId: album.id, albumTitle: album.title);
        return;
      }
    }
    await getIt<NavService>().push<void>(
      AddToAlbumPage(
        album: act.AlbumSummary.fromCard(album),
        onAdded: () => unawaited(_reload()),
      ),
    );
  }

  void _openMembers(AlbumPageData album) => unawaited(
    openMembersSheet(
      album,
      me: getIt<SessionService>().viewer.value?.id,
      onChanged: () => unawaited(_load()),
    ),
  );

  void _openLinks(AlbumPageData album) => unawaited(
    openLinkSheet(
      albumId: album.id,
      links: [for (final link in album.links) ShareLinkInfo.fromFields(link)],
      onChanged: () => unawaited(_load()),
    ),
  );

  Future<void> _more(AlbumPageData album, {bool compact = false}) async {
    final owner = album.access == GAlbumAccess.OWNER;
    final choice = await pickOption<String>(
      title: album.title,
      options: [
        // On a phone the bar keeps room for the title.
        if (compact) ...[
          const NfOption(
            'members',
            'Shared with',
            leading: Icon(PhosphorIconsRegular.usersThree, size: 20),
          ),
          if (owner)
            const NfOption(
              'links',
              'Share by link',
              leading: Icon(PhosphorIconsRegular.linkSimple, size: 20),
            ),
        ],
        if (owner) ...const [
          NfOption(
            'edit',
            'Rename or describe…',
            leading: Icon(PhosphorIconsRegular.pencilSimple, size: 20),
          ),
          NfOption(
            'fidelity',
            'Keep photos as…',
            detail: 'Original, or with the storage saver',
            leading: Icon(PhosphorIconsRegular.hardDrives, size: 20),
          ),
          NfOption(
            'delete',
            'Delete album',
            leading: Icon(
              PhosphorIconsRegular.trash,
              size: 20,
              color: NfColors.danger,
            ),
          ),
        ] else
          const NfOption(
            'leave',
            'Leave album',
            leading: Icon(
              PhosphorIconsRegular.signOut,
              size: 20,
              color: NfColors.danger,
            ),
          ),
      ],
    );
    switch (choice) {
      case 'members':
        _openMembers(album);
      case 'links':
        _openLinks(album);
      case 'fidelity':
        if (await openAlbumFidelity(album) ?? false) unawaited(_load());
      case 'edit':
        if (await openAlbumEdit(album) ?? false) unawaited(_load());
      case 'delete':
        await _delete(album);
      case 'leave':
        await _leave(album);
    }
  }

  Future<void> _delete(AlbumPageData album) async {
    final ok = await confirmAction(
      title: 'Delete “${album.title}”?',
      message:
          'The album goes for everyone it’s shared with, with its links. The '
          'photos stay in their owners’ libraries.',
      confirmLabel: 'Delete album',
      danger: true,
    );
    if (!ok) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GDeletePhotoAlbumReq((b) => b.vars.id = album.id),
      ),
      success: 'Album deleted',
    );
    if (done != null && mounted) Navigator.of(context).pop();
  }

  Future<void> _leave(AlbumPageData album) async {
    final me = getIt<SessionService>().viewer.value?.id;
    if (me == null) return;
    final ok = await confirmAction(
      title: 'Leave “${album.title}”?',
      message:
          'You stop seeing it, and any photos you added leave it. They stay '
          'in your library.',
      confirmLabel: 'Leave',
      danger: true,
    );
    if (!ok) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GRemovePhotoAlbumMemberReq(
          (b) => b.vars
            ..id = album.id
            ..userId = me,
        ),
      ),
      success: 'You left the album',
    );
    if (done != null && mounted) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final album = _album.value;
      return Scaffold(
        appBar: NfPageBar(
          title: album?.title ?? 'Album',
          actions: album == null
              ? null
              : [
                  if (album.access != GAlbumAccess.VIEWER)
                    NfIconButton(
                      icon: PhosphorIconsRegular.plus,
                      label: 'Add photos',
                      onPressed: () => unawaited(_addPhotos(album)),
                    ),
                  if (!context.windowClass.isCompact) ...[
                    NfIconButton(
                      icon: PhosphorIconsRegular.usersThree,
                      label: 'Shared with',
                      onPressed: () => _openMembers(album),
                    ),
                    if (album.access == GAlbumAccess.OWNER)
                      NfIconButton(
                        icon: PhosphorIconsRegular.linkSimple,
                        label: 'Share by link',
                        onPressed: () => _openLinks(album),
                      ),
                  ],
                  LikeButton(thread: _social.album),
                  _ActivityButton(
                    unseen: _unseen.value,
                    on: _panel.value && _wide(context),
                    onPressed: _togglePanel,
                  ),
                  NfIconButton(
                    icon: PhosphorIconsRegular.dotsThreeVertical,
                    label: 'More',
                    onPressed: () => unawaited(
                      _more(album, compact: context.windowClass.isCompact),
                    ),
                  ),
                  const SizedBox(width: 4),
                ],
        ),
        body: Stack(
          children: [
            Positioned.fill(child: _content(context, album)),
            // What's being uploaded into it, and anything that didn't join.
            const Positioned(left: 0, right: 0, bottom: 0, child: UploadTray()),
          ],
        ),
      );
    },
  );

  Widget _content(BuildContext context, AlbumPageData? album) =>
      album != null && _panel.value && _wide(context)
      ? Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Expanded(child: _body(context, album)),
            Container(
              width: 380,
              margin: const EdgeInsets.fromLTRB(0, 8, 16, 16),
              padding: const EdgeInsets.fromLTRB(16, 18, 16, 16),
              decoration: BoxDecoration(
                color: NfColors.surface,
                borderRadius: BorderRadius.circular(NfRadii.l),
                border: Border.all(color: NfColors.line),
              ),
              child: AlbumPanel(
                social: _social,
                since: _since,
                onOpen: (workId) => _controller?.openById(workId),
              ),
            ),
          ],
        )
      : _body(context, album);

  Widget _body(BuildContext context, AlbumPageData? album) {
    if (album == null) {
      if (_error.value case final error?) {
        return NfState.error(
          title: 'This album couldn’t load',
          message: error,
          retry: () => unawaited(_load()),
        );
      }
      if (_loaded.value) {
        return const NfState(
          icon: PhosphorIconsRegular.imagesSquare,
          title: 'This album isn’t here',
          message: 'It was deleted, or it isn’t shared with you any more.',
        );
      }
      return const Center(child: CircularProgressIndicator());
    }
    final gutter = context.gutter;
    final owner = album.access == GAlbumAccess.OWNER;
    final canAdd = album.access != GAlbumAccess.VIEWER;
    final description = album.description;
    final line = [
      '${album.itemCount} ${album.itemCount == 1 ? 'item' : 'items'}',
      if (!owner) '${album.owner?.name ?? 'Someone'}’s',
      if (album.memberCount > 0) 'shared with ${album.memberCount}',
    ].join(' · ');
    final extent = description == null || description.isEmpty ? 44.0 : 88.0;
    final head = Padding(
      padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(line, style: NfType.small),
          if (description != null && description.isNotEmpty) ...[
            const SizedBox(height: 6),
            Text(
              description,
              style: NfType.bodyMuted,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ],
        ],
      ),
    );
    if (_timeline.loaded.value && _timeline.months.value.isEmpty) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          head,
          Expanded(
            child: NfState(
              icon: PhosphorIconsRegular.imagesSquare,
              title: 'Nothing in it yet',
              message: canAdd
                  ? 'Add photos from your timeline, or upload some straight '
                        'in. They stay in your library, on your storage.'
                  : 'Its owner hasn’t added anything yet.',
              actionLabel: canAdd ? 'Add photos' : null,
              onAction: canAdd ? () => unawaited(_addPhotos(album)) : null,
            ),
          ),
        ],
      );
    }
    return ScopeView(
      controller: _controllerFor(album),
      header: head,
      headerExtent: extent,
      ownerName: (id) => _ownerName(album, id),
    );
  }
}

/// The activity panel's button, with how much is new.
class _ActivityButton extends StatelessWidget {
  const _ActivityButton({
    required this.unseen,
    required this.on,
    required this.onPressed,
  });

  final int unseen;
  final bool on;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => Stack(
    clipBehavior: Clip.none,
    children: [
      NfIconButton(
        icon: PhosphorIconsRegular.chatsCircle,
        label: unseen > 0
            ? 'Activity and comments, $unseen new'
            : 'Activity and comments',
        background: on ? NfColors.surface3 : Colors.transparent,
        onPressed: onPressed,
      ),
      if (unseen > 0)
        Positioned(
          top: 2,
          right: 2,
          child: IgnorePointer(
            child: Container(
              constraints: const BoxConstraints(minWidth: 18),
              height: 18,
              padding: const EdgeInsets.symmetric(horizontal: 5),
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: NfColors.accent,
                borderRadius: BorderRadius.circular(NfRadii.pill),
              ),
              child: Text(
                unseen > 99 ? '99+' : '$unseen',
                style: nfText(10.5, weight: 700, color: NfColors.accentInk),
              ),
            ),
          ),
        ),
    ],
  );
}
