// SPDX-License-Identifier: AGPL-3.0-only
//
// An album's actions, shared by its page and its card's menu (a long press,
// a right click, or the ⋮ a pointer reveals), as a title's are by
// `work_actions.dart`. Only what the viewer's role in it permits is offered.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/delete_photo_album.req.gql.dart';
import '../../graphql/queries/__generated__/photo_album_page.req.gql.dart';
import '../../graphql/queries/__generated__/remove_photo_album_member.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_overlays.dart';
import 'album_sheets.dart';
import 'backup/device_library.dart';
import 'link_sheet.dart';
import 'photo_actions.dart' as act;
import 'photo_saving.dart';
import 'scope_view.dart';
import 'scoped_timeline.dart';
import 'upload_from_device.dart';

enum _Act { open, members, link, add, edit, download, fidelity, delete, leave }

/// The album's page as its sheets need it, read fresh.
Future<AlbumPageData?> _page(String id) =>
    getIt<ToastService>().attempt<AlbumPageData?>(() async {
      final data = await getIt<GraphqlService>().run(
        GPhotoAlbumPageReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = id,
        ),
      );
      return data.photoAlbum;
    });

/// [album]'s menu from its card. [onOpen] opens its page; [onChanged]
/// follows anything that changes the albums list.
Future<void> openAlbumMenu(
  act.AlbumSummary album, {
  required VoidCallback onOpen,
  required VoidCallback onChanged,
}) async {
  Icon icon(IconData data, {bool danger = false}) =>
      Icon(data, size: 18, color: danger ? NfColors.danger : null);
  final owner = album.owned;
  final choice = await pickOption<_Act>(
    title: album.title,
    subtitle: [
      '${album.itemCount} ${album.itemCount == 1 ? 'item' : 'items'}',
      if (!owner) album.ownerName ?? 'Shared with you',
    ].join(' · '),
    options: [
      NfOption(
        _Act.open,
        'Open',
        leading: icon(PhosphorIconsRegular.arrowRight),
      ),
      if (owner) ...[
        NfOption(
          _Act.members,
          'Share…',
          detail: 'With people on this server',
          leading: icon(PhosphorIconsRegular.usersThree),
        ),
        NfOption(
          _Act.link,
          'Get link…',
          leading: icon(PhosphorIconsRegular.linkSimple),
        ),
      ],
      if (album.canAdd)
        NfOption(
          _Act.add,
          'Add photos',
          leading: icon(PhosphorIconsRegular.plus),
        ),
      if (owner)
        NfOption(
          _Act.edit,
          'Rename or describe…',
          leading: icon(PhosphorIconsRegular.pencilSimple),
        ),
      if (album.itemCount > 0)
        NfOption(
          _Act.download,
          hasCameraRoll ? 'Save to phone' : 'Download',
          leading: icon(PhosphorIconsRegular.downloadSimple),
        ),
      if (owner) ...[
        NfOption(
          _Act.fidelity,
          'Keep photos as…',
          detail: 'Original, or with the storage saver',
          leading: icon(PhosphorIconsRegular.hardDrives),
        ),
        NfOption(
          _Act.delete,
          'Delete album',
          leading: icon(PhosphorIconsRegular.trash, danger: true),
        ),
      ] else
        NfOption(
          _Act.leave,
          'Leave album',
          leading: icon(PhosphorIconsRegular.signOut, danger: true),
        ),
    ],
  );
  switch (choice) {
    case null:
      return;
    case _Act.open:
      onOpen();
    case _Act.add:
      await addPhotosTo(album, onAdded: onChanged);
    case _Act.download:
      await downloadAlbum(album);
    case _Act.delete:
      if (await deleteAlbum(album.id, album.title)) onChanged();
    case _Act.leave:
      if (await leaveAlbum(album.id, album.title)) onChanged();
    case _Act.members || _Act.link || _Act.edit || _Act.fidelity:
      final page = await _page(album.id);
      if (page == null) return;
      switch (choice) {
        case _Act.members:
          await openMembersSheet(
            page,
            me: getIt<SessionService>().viewer.value?.id,
            onChanged: onChanged,
          );
        case _Act.link:
          await openLinkSheet(
            albumId: page.id,
            links: [
              for (final link in page.links) ShareLinkInfo.fromFields(link),
            ],
            onChanged: onChanged,
          );
        case _Act.edit:
          if (await openAlbumEdit(page) ?? false) onChanged();
        case _Act.fidelity:
          await openAlbumFidelity(page);
        default:
      }
  }
}

/// Add photos to [album]: from the viewer's library, or uploaded from this
/// device into it.
Future<void> addPhotosTo(
  act.AlbumSummary album, {
  VoidCallback? onAdded,
}) async {
  // Uploads land in the uploader's own library, so it takes one.
  if (getIt<SessionService>().photoLibraryId.value != null) {
    final from = await pickOption<String>(
      title: 'Add photos',
      subtitle: album.title,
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
    AddToAlbumPage(album: album, onAdded: onAdded),
  );
}

/// Every photo in [album], saved through the download step: to the phone's
/// gallery, or to Downloads as a zip.
Future<void> downloadAlbum(act.AlbumSummary album) async {
  final api = getIt<TimelineApi>();
  final scope = PhotoScope.album(album.id);
  final photos = await getIt<ToastService>().attempt(() async {
    final months = await api.months(scope);
    final read = await Future.wait([
      for (final (month, _) in months) api.month(scope, month),
    ]);
    return [for (final month in read) ...month];
  });
  if (photos == null) return;
  if (photos.isEmpty) {
    getIt<ToastService>().show('Nothing in it to save yet.');
    return;
  }
  await savePhotos(
    photos,
    title: '${hasCameraRoll ? 'Save' : 'Download'} “${album.title}”',
  );
}

/// Delete [id] for everyone, after asking; whether it went.
Future<bool> deleteAlbum(String id, String title) async {
  final ok = await confirmAction(
    title: 'Delete “$title”?',
    message:
        'The album goes for everyone it’s shared with, with its links. The '
        'photos stay in their owners’ libraries.',
    confirmLabel: 'Delete album',
    danger: true,
  );
  if (!ok) return false;
  final done = await getIt<ToastService>().attempt(
    () => getIt<GraphqlService>().run(
      GDeletePhotoAlbumReq((b) => b.vars.id = id),
    ),
    success: 'Album deleted',
  );
  return done != null;
}

/// Leave [id], shared with the viewer, after asking; whether they left.
Future<bool> leaveAlbum(String id, String title) async {
  final me = getIt<SessionService>().viewer.value?.id;
  if (me == null) return false;
  final ok = await confirmAction(
    title: 'Leave “$title”?',
    message:
        'You stop seeing it, and any photos you added leave it. They stay '
        'in your library.',
    confirmLabel: 'Leave',
    danger: true,
  );
  if (!ok) return false;
  final done = await getIt<ToastService>().attempt(
    () => getIt<GraphqlService>().run(
      GRemovePhotoAlbumMemberReq(
        (b) => b.vars
          ..id = id
          ..userId = me,
      ),
    ),
    success: 'You left the album',
  );
  return done != null;
}
