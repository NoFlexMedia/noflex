// SPDX-License-Identifier: AGPL-3.0-only
//
// Public links to an album, or to some photos of the viewer's own, as the
// web's `LinkSheet.svelte`. Anyone holding one opens it at `/s/{token}` on
// the web, signed in or not, so the app makes and copies them and needs no
// viewer of its own.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/create_photo_share_link.req.gql.dart';
import '../../graphql/queries/__generated__/delete_photo_share_link.req.gql.dart';
import '../../graphql/queries/__generated__/update_photo_share_link.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/photo_share_link_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../account/account_widgets.dart';

/// A public link, as the app lists it.
class ShareLinkInfo {
  const ShareLinkInfo({
    required this.id,
    required this.itemCount,
    required this.allowDownload,
    required this.hasPassword,
    this.albumId,
    this.title,
    this.expiresAt,
    this.token,
    this.albumTitle,
  });

  factory ShareLinkInfo.fromFields(
    GPhotoShareLinkFields link, {
    String? albumTitle,
  }) => ShareLinkInfo(
    id: link.id,
    albumId: link.albumId,
    title: link.title,
    expiresAt: link.expiresAt,
    allowDownload: link.allowDownload,
    hasPassword: link.hasPassword,
    itemCount: link.itemCount,
    token: link.token,
    albumTitle: albumTitle,
  );

  final String id;
  final String? albumId;
  final String? title;
  final DateTime? expiresAt;
  final bool allowDownload;
  final bool hasPassword;
  final int itemCount;
  final String? token;
  final String? albumTitle;

  /// Where it opens, on the web.
  String? get url =>
      token == null ? null : getIt<TokenStore>().absolute('/s/$token');

  String get name =>
      albumTitle ??
      title ??
      '$itemCount ${itemCount == 1 ? 'photo' : 'photos'}';

  String get summary => [
    '$itemCount ${itemCount == 1 ? 'item' : 'items'}',
    if (expiresAt case final until?)
      'until ${DateFormat.yMMMd().format(until.toLocal())}'
    else
      'no expiry',
    if (allowDownload) 'saving allowed',
    if (hasPassword) 'password',
  ].join(' · ');
}

Future<void> copyLink(ShareLinkInfo link) async {
  final url = link.url;
  if (url == null) return;
  await Clipboard.setData(ClipboardData(text: url));
  getIt<ToastService>().show('Link copied', kind: ToastKind.success);
}

Future<bool> deleteLink(ShareLinkInfo link) async {
  final ok = await confirmAction(
    title: 'Delete this link?',
    message:
        'Anyone who has it can’t open it any more. A new link has a new '
        'address.',
    confirmLabel: 'Delete link',
    danger: true,
  );
  if (!ok) return false;
  final done = await getIt<ToastService>().attempt(
    () => getIt<GraphqlService>().run(
      GDeletePhotoShareLinkReq((b) => b.vars.id = link.id),
    ),
    success: 'Link deleted',
  );
  return done != null;
}

/// Links to an album ([albumId], with its [links]) or to [ids].
Future<void> openLinkSheet({
  String? albumId,
  List<String> ids = const [],
  List<ShareLinkInfo> links = const [],
  VoidCallback? onChanged,
}) => getIt<NavService>().openSheet<void>(
  (context) => _LinkSheet(
    albumId: albumId,
    ids: ids,
    links: links,
    onChanged: onChanged,
  ),
);

enum _Expiry {
  never('Never', null),
  day('In a day', 1),
  week('In a week', 7),
  month('In 30 days', 30);

  const _Expiry(this.label, this.days);
  final String label;
  final int? days;
}

class _LinkSheet extends StatefulWidget {
  const _LinkSheet({
    required this.albumId,
    required this.ids,
    required this.links,
    this.onChanged,
  });

  final String? albumId;
  final List<String> ids;
  final List<ShareLinkInfo> links;
  final VoidCallback? onChanged;

  @override
  State<_LinkSheet> createState() => _LinkSheetState();
}

class _LinkSheetState extends State<_LinkSheet> {
  final _title = TextEditingController();
  final _password = TextEditingController();
  final _expiry = signal(_Expiry.never);
  final _download = signal(false);
  final _busy = signal(false);
  late final _links = signal<List<ShareLinkInfo>>(widget.links);

  /// The link made here, for chosen photos; the form gives way to it.
  final _made = signal<ShareLinkInfo?>(null);

  @override
  void dispose() {
    _title.dispose();
    _password.dispose();
    super.dispose();
  }

  Future<void> _create() async {
    _busy.value = true;
    final days = _expiry.value.days;
    final album = widget.albumId;
    final title = _title.text.trim();
    final password = _password.text;
    final made = await getIt<ToastService>().attempt(() async {
      final data = await getIt<GraphqlService>().run(
        GCreatePhotoShareLinkReq((b) {
          final input = b.vars.input
            ..expiresAt = days == null
                ? null
                : DateTime.now().toUtc().add(Duration(days: days))
            ..password = password.isEmpty ? null : password
            ..allowDownload = _download.value;
          if (album != null) {
            input.albumId = album;
          } else {
            input
              ..workIds.replace(widget.ids)
              ..title = title.isEmpty ? null : title;
          }
        }),
      );
      return ShareLinkInfo.fromFields(data.createPhotoShareLink);
    });
    if (!mounted) return;
    _busy.value = false;
    if (made == null) return;
    batch(() {
      _made.value = made;
      _links.value = [made, ..._links.value];
    });
    _password.clear();
    widget.onChanged?.call();
    unawaited(copyLink(made));
  }

  Future<void> _setDownload(ShareLinkInfo link, bool allow) async {
    final saved = await getIt<ToastService>().attempt(() async {
      final data = await getIt<GraphqlService>().run(
        GUpdatePhotoShareLinkReq(
          (b) => b.vars
            ..id = link.id
            ..input.expiresAt = link.expiresAt
            ..input.allowDownload = allow,
        ),
      );
      return ShareLinkInfo.fromFields(data.updatePhotoShareLink);
    });
    if (saved == null) return;
    _links.value = [
      for (final each in _links.value) each.id == saved.id ? saved : each,
    ];
    widget.onChanged?.call();
  }

  Future<void> _delete(ShareLinkInfo link) async {
    if (!await deleteLink(link)) return;
    batch(() {
      _links.value = [
        for (final each in _links.value)
          if (each.id != link.id) each,
      ];
      if (_made.value?.id == link.id) _made.value = null;
    });
    widget.onChanged?.call();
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
        final forAlbum = widget.albumId != null;
        final shown = forAlbum ? _links.value : [?_made.value];
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              forAlbum ? 'Share by link' : 'Share these by link',
              style: NfType.sectionTitle,
            ),
            const SizedBox(height: 4),
            Text(
              'Anyone with a link sees what it shows, signed in or not. It '
              'never shows where a photo was taken, and never offers '
              'originals.',
              style: NfType.small,
            ),
            if (_made.value == null) ...[
              const SizedBox(height: 18),
              if (!forAlbum) ...[
                Text(
                  '${widget.ids.length} '
                  '${widget.ids.length == 1 ? 'photo' : 'photos'}',
                  style: NfType.label,
                ),
                const SizedBox(height: 10),
                NfField(
                  controller: _title,
                  label: 'Title',
                  hint: 'Shared photos',
                ),
                const SizedBox(height: 14),
              ],
              Text('Expires', style: NfType.label),
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  for (final expiry in _Expiry.values)
                    NfChip(
                      expiry.label,
                      selected: _expiry.value == expiry,
                      onTap: () => _expiry.value = expiry,
                      size: NfChipSize.regular,
                    ),
                ],
              ),
              const SizedBox(height: 14),
              NfField(
                controller: _password,
                label: 'Password',
                hint: 'None',
                obscure: true,
                autocorrect: false,
              ),
              const SizedBox(height: 4),
              Text(
                'Asked for before anything shows. It can’t be changed later.',
                style: NfType.caption,
              ),
              const SizedBox(height: 8),
              AccountToggle(
                title: 'Let people save the pictures',
                value: _download.value,
                onChanged: (value) => _download.value = value,
              ),
              const SizedBox(height: 12),
              NfButton(
                label: 'Create link',
                style: NfButtonStyle.primary,
                busy: _busy.value,
                icon: const Icon(PhosphorIconsRegular.linkSimple),
                onPressed: () => unawaited(_create()),
              ),
            ],
            for (final link in shown) ...[
              const SizedBox(height: 16),
              _LinkCard(
                link: link,
                onDownload: (allow) => unawaited(_setDownload(link, allow)),
                onDelete: () => unawaited(_delete(link)),
              ),
            ],
          ],
        );
      },
    ),
  );
}

class _LinkCard extends StatelessWidget {
  const _LinkCard({
    required this.link,
    required this.onDownload,
    required this.onDelete,
  });

  final ShareLinkInfo link;
  final ValueChanged<bool> onDownload;
  final VoidCallback onDelete;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.fromLTRB(14, 12, 6, 6),
    decoration: BoxDecoration(
      color: NfColors.surface,
      borderRadius: BorderRadius.circular(NfRadii.m),
      border: Border.all(color: NfColors.line),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(
              child: SelectableText(
                link.url ?? '',
                style: nfText(13, color: NfColors.text2),
                maxLines: 1,
              ),
            ),
            NfIconButton(
              icon: PhosphorIconsRegular.copy,
              label: 'Copy the link',
              size: 38,
              onPressed: () => unawaited(copyLink(link)),
            ),
          ],
        ),
        Text(link.summary, style: NfType.caption),
        Row(
          children: [
            Expanded(
              child: AccountToggle(
                title: 'Saving allowed',
                value: link.allowDownload,
                onChanged: onDownload,
              ),
            ),
            NfIconButton(
              icon: PhosphorIconsRegular.trash,
              label: 'Delete the link',
              size: 38,
              iconSize: 18,
              onPressed: onDelete,
            ),
          ],
        ),
      ],
    ),
  );
}
