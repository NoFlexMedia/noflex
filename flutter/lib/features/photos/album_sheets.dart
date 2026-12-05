// SPDX-License-Identifier: AGPL-3.0-only
//
// Sheets about albums: choosing one to add to (the web's `AlbumPicker`),
// who one is shared with (`MembersSheet`), what happened in it, and its
// name and description.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/add_photo_album_member.req.gql.dart';
import '../../graphql/queries/__generated__/photo_album_activity.data.gql.dart';
import '../../graphql/queries/__generated__/photo_album_activity.req.gql.dart';
import '../../graphql/queries/__generated__/photo_album_page.data.gql.dart';
import '../../graphql/queries/__generated__/photo_albums.req.gql.dart';
import '../../graphql/queries/__generated__/remove_photo_album_member.req.gql.dart';
import '../../graphql/queries/__generated__/set_photo_album_member_role.req.gql.dart';
import '../../graphql/queries/__generated__/update_photo_album.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import 'albums_page.dart';
import 'photo_actions.dart' as act;

typedef AlbumPageData = GPhotoAlbumPageData_photoAlbum;

/// Put [ids] (the viewer's own) in an album they own or add to, or a new
/// one. Completes with the album, or null when nothing was added.
Future<act.AlbumSummary?> openAlbumPicker(List<String> ids) async {
  final album = await getIt<NavService>().openSheet<act.AlbumSummary>(
    (context) => _AlbumPicker(ids: ids),
  );
  if (album != null) {
    getIt<ToastService>().show(
      'Added to ${album.title}',
      kind: ToastKind.success,
      actionLabel: 'Open',
      action: () =>
          unawaited(getIt<NavService>().push<void>(AlbumPage(id: album.id))),
    );
    act.photosChanged.value++;
  }
  return album;
}

class _AlbumPicker extends StatefulWidget {
  const _AlbumPicker({required this.ids});
  final List<String> ids;

  @override
  State<_AlbumPicker> createState() => _AlbumPickerState();
}

class _AlbumPickerState extends State<_AlbumPicker> {
  final _title = TextEditingController();
  final _albums = signal<List<act.AlbumSummary>?>(null);
  final _error = signal<String?>(null);
  final _busy = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _title.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoAlbumsReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      _albums.value = [
        for (final card in data.photoAlbums)
          if (card.access != GAlbumAccess.VIEWER)
            act.AlbumSummary.fromCard(card),
      ];
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  Future<void> _done(Future<act.AlbumSummary> Function() task) async {
    _busy.value = true;
    final album = await getIt<ToastService>().attempt(task);
    if (!mounted) return;
    _busy.value = false;
    if (album != null) Navigator.of(context).pop(album);
  }

  @override
  Widget build(BuildContext context) {
    final count = widget.ids.length;
    return Padding(
      padding: EdgeInsets.fromLTRB(
        22,
        20,
        22,
        16 + MediaQuery.viewInsetsOf(context).bottom,
      ),
      child: SignalBuilder(
        builder: (context) {
          final albums = _albums.value;
          return Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text('Add to an album', style: NfType.sectionTitle),
              const SizedBox(height: 4),
              Text(
                '$count ${count == 1 ? 'photo' : 'photos'}. Only your own go '
                'in; anyone the album is shared with sees them, through its '
                'links too.',
                style: NfType.small,
              ),
              const SizedBox(height: 16),
              Row(
                crossAxisAlignment: CrossAxisAlignment.end,
                children: [
                  Expanded(
                    child: NfField(
                      controller: _title,
                      label: 'New album',
                      hint: 'Name it',
                      textCapitalization: TextCapitalization.sentences,
                    ),
                  ),
                  const SizedBox(width: 10),
                  NfButton(
                    label: 'Create',
                    style: NfButtonStyle.primary,
                    icon: const Icon(PhosphorIconsRegular.plus),
                    onPressed: _busy.value
                        ? null
                        : () {
                            final title = _title.text.trim();
                            if (title.isEmpty) return;
                            unawaited(
                              _done(
                                () => act.createAlbum(title, ids: widget.ids),
                              ),
                            );
                          },
                  ),
                ],
              ),
              const SizedBox(height: 16),
              if (_error.value case final error?)
                Text(error, style: nfText(13, color: NfColors.danger))
              else if (albums == null)
                const NfSkeletonRows(count: 3, height: 60)
              else
                Flexible(
                  child: ListView(
                    shrinkWrap: true,
                    children: [
                      for (final album in albums)
                        InkWell(
                          borderRadius: BorderRadius.circular(NfRadii.s),
                          onTap: _busy.value
                              ? null
                              : () => unawaited(
                                  _done(
                                    () => act.addToAlbum(album.id, widget.ids),
                                  ),
                                ),
                          child: Padding(
                            padding: const EdgeInsets.all(8),
                            child: Row(
                              children: [
                                SizedBox.square(
                                  dimension: 48,
                                  child: AlbumCover(
                                    album: album,
                                    radius: NfRadii.xs,
                                  ),
                                ),
                                const SizedBox(width: 12),
                                Expanded(
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: [
                                      Text(
                                        album.title,
                                        style: NfType.label,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                      ),
                                      Text(
                                        '${album.itemCount} '
                                        '${album.itemCount == 1 ? 'item' : 'items'}'
                                        '${album.owned ? '' : ' · ${album.ownerName ?? 'someone'}’s'}',
                                        style: NfType.caption,
                                      ),
                                    ],
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

String _roleLabel(GAlbumRole role) =>
    role == GAlbumRole.CONTRIBUTOR ? 'Can add' : 'Can view';

Widget _avatar(String? name) => Container(
  width: 34,
  height: 34,
  alignment: Alignment.center,
  decoration: const BoxDecoration(
    shape: BoxShape.circle,
    color: NfColors.surface3,
  ),
  child: Text(
    (name == null || name.isEmpty) ? '?' : name.characters.first.toUpperCase(),
    style: nfText(14, weight: 650),
  ),
);

/// Who [album] is shared with; its owner invites people on this server by
/// username, which they have to know: nobody's account is listed.
Future<void> openMembersSheet(
  AlbumPageData album, {
  required String? me,
  required VoidCallback onChanged,
}) => getIt<NavService>().openSheet<void>(
  (context) => _MembersSheet(album: album, onChanged: onChanged),
);

class _MembersSheet extends StatefulWidget {
  const _MembersSheet({required this.album, required this.onChanged});

  final AlbumPageData album;
  final VoidCallback onChanged;

  @override
  State<_MembersSheet> createState() => _MembersSheetState();
}

class _MembersSheetState extends State<_MembersSheet> {
  final _username = TextEditingController();
  final _role = signal(GAlbumRole.VIEWER);
  final _busy = signal(false);
  late final _members = signal(widget.album.members.toList());

  bool get _owner => widget.album.access == GAlbumAccess.OWNER;

  @override
  void dispose() {
    _username.dispose();
    super.dispose();
  }

  Future<void> _invite() async {
    final username = _username.text.trim();
    if (username.isEmpty) return;
    _busy.value = true;
    final added = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GAddPhotoAlbumMemberReq(
          (b) => b.vars
            ..id = widget.album.id
            ..username = username
            ..role = _role.value,
        ),
      ),
    );
    if (!mounted) return;
    _busy.value = false;
    if (added == null) return;
    final member = added.addPhotoAlbumMember;
    _username.clear();
    _members.value = [
      for (final each in _members.value)
        if (each.userId != member.userId) each,
      GPhotoAlbumPageData_photoAlbum_members(
        (b) => b
          ..albumId = member.albumId
          ..userId = member.userId
          ..name = member.name
          ..role = member.role
          ..addedAt = member.addedAt,
      ),
    ];
    widget.onChanged();
  }

  Future<void> _setRole(GPhotoAlbumPageData_photoAlbum_members member) async {
    final role = await pickOption<GAlbumRole>(
      title: member.name ?? 'Their role',
      selected: member.role,
      options: [
        for (final role in [GAlbumRole.VIEWER, GAlbumRole.CONTRIBUTOR])
          NfOption(role, _roleLabel(role)),
      ],
    );
    if (role == null || role == member.role) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetPhotoAlbumMemberRoleReq(
          (b) => b.vars
            ..id = widget.album.id
            ..userId = member.userId
            ..role = role,
        ),
      ),
    );
    if (done == null) return;
    _members.value = [
      for (final each in _members.value)
        each.userId == member.userId
            ? each.rebuild((b) => b..role = role)
            : each,
    ];
    widget.onChanged();
  }

  Future<void> _remove(GPhotoAlbumPageData_photoAlbum_members member) async {
    final ok = await confirmAction(
      title: 'Take ${member.name ?? 'them'} off this album?',
      message:
          'They stop seeing it, and the photos they added leave it. Their '
          'photos stay in their own library.',
      confirmLabel: 'Take off',
      danger: true,
    );
    if (!ok) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GRemovePhotoAlbumMemberReq(
          (b) => b.vars
            ..id = widget.album.id
            ..userId = member.userId,
        ),
      ),
    );
    if (done == null) return;
    _members.value = [
      for (final each in _members.value)
        if (each.userId != member.userId) each,
    ];
    widget.onChanged();
  }

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
    padding: EdgeInsets.fromLTRB(
      22,
      20,
      22,
      22 + MediaQuery.viewInsetsOf(context).bottom,
    ),
    child: SignalBuilder(
      builder: (context) {
        final members = _members.value;
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Shared with', style: NfType.sectionTitle),
            if (_owner) ...[
              const SizedBox(height: 4),
              Text(
                'People on this server see this album once you add them. '
                'Anyone you let add can put their own photos in, which stay '
                'on their storage.',
                style: NfType.small,
              ),
              const SizedBox(height: 16),
              NfField(
                controller: _username,
                label: 'Username',
                hint: 'Their username on this server',
                autocorrect: false,
                onSubmitted: (_) => unawaited(_invite()),
              ),
              const SizedBox(height: 10),
              Row(
                children: [
                  for (final role in [
                    GAlbumRole.VIEWER,
                    GAlbumRole.CONTRIBUTOR,
                  ])
                    Padding(
                      padding: const EdgeInsets.only(right: 6),
                      child: NfChoiceChip(
                        label: _roleLabel(role),
                        selected: _role.value == role,
                        onTap: () => _role.value = role,
                      ),
                    ),
                  const Spacer(),
                  NfButton(
                    label: 'Add',
                    style: NfButtonStyle.primary,
                    busy: _busy.value,
                    icon: const Icon(PhosphorIconsRegular.userPlus),
                    onPressed: () => unawaited(_invite()),
                  ),
                ],
              ),
            ],
            const SizedBox(height: 16),
            _MemberRow(
              name: widget.album.owner?.name ?? 'Someone',
              detail: 'Owner',
            ),
            for (final member in members)
              _MemberRow(
                name: member.name ?? 'Someone who left',
                detail: _roleLabel(member.role),
                onRole: _owner ? () => unawaited(_setRole(member)) : null,
                onRemove: _owner ? () => unawaited(_remove(member)) : null,
              ),
            if (members.isEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  _owner ? 'Nobody else yet.' : 'Only you and its owner.',
                  style: NfType.caption,
                ),
              ),
          ],
        );
      },
    ),
  );
}

class _MemberRow extends StatelessWidget {
  const _MemberRow({
    required this.name,
    required this.detail,
    this.onRole,
    this.onRemove,
  });

  final String name;
  final String detail;
  final VoidCallback? onRole;
  final VoidCallback? onRemove;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 6),
    child: Row(
      children: [
        _avatar(name),
        const SizedBox(width: 12),
        Expanded(
          child: Text(
            name,
            style: NfType.label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
        if (onRole != null)
          NfButton(
            label: detail,
            size: NfButtonSize.small,
            style: NfButtonStyle.ghost,
            icon: const Icon(PhosphorIconsRegular.caretDown, size: 14),
            onPressed: onRole,
          )
        else
          Text(detail, style: NfType.caption),
        if (onRemove != null)
          NfIconButton(
            icon: PhosphorIconsRegular.x,
            label: 'Take $name off',
            size: 36,
            iconSize: 17,
            onPressed: onRemove,
          ),
      ],
    ),
  );
}

/// Who added what to [albumId], and who came and went.
Future<void> openActivitySheet(String albumId) => getIt<NavService>()
    .openSheet<void>((context) => _ActivitySheet(albumId: albumId));

class _ActivitySheet extends StatefulWidget {
  const _ActivitySheet({required this.albumId});
  final String albumId;

  @override
  State<_ActivitySheet> createState() => _ActivitySheetState();
}

class _ActivitySheetState extends State<_ActivitySheet> {
  final _entries = signal<List<GPhotoAlbumActivityData_photoAlbum_activity>?>(
    null,
  );
  final _error = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoAlbumActivityReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = widget.albumId,
        ),
      );
      _entries.value = data.photoAlbum?.activity.toList() ?? const [];
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  static String _said(GPhotoAlbumActivityData_photoAlbum_activity entry) {
    final who = entry.actor?.name ?? 'Someone';
    return switch (entry.kind) {
      GAlbumActivityKind.ADDED =>
        '$who added ${entry.itemCount} '
            '${entry.itemCount == 1 ? 'photo' : 'photos'}',
      GAlbumActivityKind.JOINED => '$who joined',
      _ => '$who left',
    };
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(22, 20, 22, 16),
    child: SignalBuilder(
      builder: (context) {
        final entries = _entries.value;
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Activity', style: NfType.sectionTitle),
            const SizedBox(height: 4),
            Text('Who added what, and who came and went.', style: NfType.small),
            const SizedBox(height: 16),
            if (_error.value case final error?)
              Text(error, style: nfText(13, color: NfColors.danger))
            else if (entries == null)
              const NfSkeletonRows(count: 4, height: 52)
            else if (entries.isEmpty)
              Text('Nothing yet.', style: NfType.caption)
            else
              Flexible(
                child: ListView.separated(
                  shrinkWrap: true,
                  itemCount: entries.length,
                  separatorBuilder: (_, _) => const SizedBox(height: 16),
                  itemBuilder: (context, index) {
                    final entry = entries[index];
                    return Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        _avatar(entry.actor?.name),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(_said(entry), style: NfType.label),
                              Text(
                                DateFormat.yMMMd().add_jm().format(
                                  entry.at.toLocal(),
                                ),
                                style: NfType.caption,
                              ),
                              if (entry.items.isNotEmpty) ...[
                                const SizedBox(height: 8),
                                Wrap(
                                  spacing: 4,
                                  runSpacing: 4,
                                  children: [
                                    for (final item in entry.items)
                                      SizedBox.square(
                                        dimension: 52,
                                        child: ThumbSquare(
                                          thumbUrl: item.thumbUrl,
                                          thumbhash: item.thumbhash,
                                          radius: NfRadii.xs,
                                        ),
                                      ),
                                  ],
                                ),
                              ],
                            ],
                          ),
                        ),
                      ],
                    );
                  },
                ),
              ),
          ],
        );
      },
    ),
  );
}

/// An album's name and description, for its owner.
Future<bool?> openAlbumEdit(AlbumPageData album) =>
    getIt<NavService>().openSheet<bool>((context) => _AlbumEdit(album: album));

class _AlbumEdit extends StatefulWidget {
  const _AlbumEdit({required this.album});
  final AlbumPageData album;

  @override
  State<_AlbumEdit> createState() => _AlbumEditState();
}

class _AlbumEditState extends State<_AlbumEdit> {
  late final _title = TextEditingController(text: widget.album.title);
  late final _description = TextEditingController(
    text: widget.album.description ?? '',
  );
  final _busy = signal(false);

  @override
  void dispose() {
    _title.dispose();
    _description.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final title = _title.text.trim();
    if (title.isEmpty) return;
    final description = _description.text.trim();
    _busy.value = true;
    final saved = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GUpdatePhotoAlbumReq(
          (b) => b.vars
            ..id = widget.album.id
            ..input.title = title
            ..input.description = description.isEmpty ? null : description
            ..input.coverWorkId = widget.album.coverWorkId,
        ),
      ),
      success: 'Album saved',
    );
    if (!mounted) return;
    _busy.value = false;
    if (saved != null) Navigator.of(context).pop(true);
  }

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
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
        Text('Album', style: NfType.sectionTitle),
        const SizedBox(height: 16),
        NfField(controller: _title, label: 'Name'),
        const SizedBox(height: 12),
        NfField(controller: _description, label: 'Description', maxLines: 4),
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
