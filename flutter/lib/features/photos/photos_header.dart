// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos' one header, the web's `PhotosHeader.svelte`: a way back on a page
// pushed over another, the title with a face or cover beside it, a line under
// it, the page's own actions, and what every Photos page offers wherever the
// viewer is in it: Upload and Photos settings, plus Search where Photos
// starts. A page's secondary actions go behind its overflow.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';
import 'backup/device_library.dart';
import 'photos_service.dart';
import 'photos_settings.dart';
import 'takeout.dart';
import 'upload_from_device.dart';

/// Photos and videos, or a Google Takeout.
Future<void> openPhotosUpload() async {
  final choice = await pickOption<String>(
    title: 'Upload',
    options: [
      NfOption(
        'files',
        hasCameraRoll ? 'From this device…' : 'Photos and videos…',
        detail: hasCameraRoll ? 'Photos and videos on this phone' : null,
        leading: const Icon(PhosphorIconsRegular.cloudArrowUp, size: 20),
      ),
      const NfOption(
        'takeout',
        'From Google Takeout…',
        detail: 'Your Google Photos library, with its albums',
        leading: Icon(PhosphorIconsRegular.fileZip, size: 20),
      ),
    ],
  );
  if (choice == 'files') await uploadFromDevice();
  if (choice == 'takeout') await openTakeoutImport();
}

/// Photos settings over the page the viewer is on, so closing them comes
/// back to it. The same section is under You → Photos.
Future<void> openPhotosSettings() =>
    getIt<NavService>().push<void>(const PhotosSettingsPage());

/// What every Photos page offers: Search where Photos starts, Upload when
/// there's a library to upload to, and Photos settings.
class PhotosActions extends SignalWidget {
  const PhotosActions({super.key, this.search = false, this.upload = true});

  final bool search;
  final bool upload;

  @override
  Widget build(BuildContext context) {
    final library = getIt<PhotosService>().library.value;
    final compact = context.windowClass.isCompact;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (search)
          NfIconButton(
            icon: PhosphorIconsRegular.magnifyingGlass,
            label: 'Search your photos',
            size: 40,
            onPressed: () => getIt<NavService>().openSearch(photos: true),
          ),
        if (upload && library != null)
          compact
              ? NfIconButton(
                  icon: PhosphorIconsRegular.uploadSimple,
                  label: 'Upload',
                  size: 40,
                  onPressed: () => unawaited(openPhotosUpload()),
                )
              : Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 4),
                  child: NfButton(
                    label: 'Upload',
                    size: NfButtonSize.small,
                    icon: const Icon(PhosphorIconsRegular.uploadSimple),
                    onPressed: () => unawaited(openPhotosUpload()),
                  ),
                ),
        NfIconButton(
          icon: PhosphorIconsRegular.gearSix,
          label: 'Photos settings',
          size: 40,
          onPressed: () => unawaited(openPhotosSettings()),
        ),
      ],
    );
  }
}

class _More extends StatelessWidget {
  const _More(this.onPressed);
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => NfIconButton(
    icon: PhosphorIconsRegular.dotsThreeVertical,
    label: 'More',
    size: 40,
    onPressed: onPressed,
  );
}

/// The header at the top of a place in Photos, in its page: the title large,
/// as the timeline's, scrolling away with what's under it.
class PhotosHeader extends StatelessWidget {
  const PhotosHeader({
    super.key,
    required this.title,
    this.subtitle,
    this.avatar,
    this.actions = const [],
    this.onMore,
  });

  final String title;
  final String? subtitle;

  /// A face or a cover, before the title.
  final Widget? avatar;

  /// The page's own, before Photos' own.
  final List<Widget> actions;

  /// Opens the page's secondary actions, from the overflow at the end.
  final VoidCallback? onMore;

  @override
  Widget build(BuildContext context) => Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      if (avatar != null) ...[avatar!, const SizedBox(width: 14)],
      Expanded(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              title,
              style: NfType.pageTitle,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            if (subtitle != null) ...[
              const SizedBox(height: 4),
              Text(
                subtitle!,
                style: NfType.small,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ],
          ],
        ),
      ),
      ...actions,
      const PhotosActions(search: true),
      if (onMore != null) _More(onMore!),
    ],
  );
}

/// The bar over a Photos page. Pushed over another, it has a way back on
/// every platform and a title the size of any page's bar; a place of Photos'
/// own, opened in place from the sidebar, has the timeline's large title
/// instead, as [PhotosHeader].
class PhotosBar extends StatelessWidget implements PreferredSizeWidget {
  const PhotosBar({
    super.key,
    required this.title,
    this.subtitle,
    this.avatar,
    this.actions,
    this.onMore,
    this.addsPhotos = false,
    this.uploads = true,
  });

  final String title;
  final String? subtitle;
  final Widget? avatar;
  final List<Widget>? actions;

  /// Opens the page's secondary actions, from the overflow at the end.
  final VoidCallback? onMore;

  /// The page has its own way to add photos (an album's Add photos, which
  /// uploads from this device too), so a phone's bar leaves Upload to it
  /// and keeps room for the title.
  final bool addsPhotos;

  /// Upload sends to the library's timeline. A page whose photos are kept
  /// apart (the Locked Folder, which adds its own) leaves it out, so nothing
  /// meant for it lands there.
  final bool uploads;

  /// The large title's: a pushed page's bar is shorter, which the
  /// scaffold allows for.
  @override
  Size get preferredSize => Size.fromHeight(subtitle == null ? 64 : 86);

  @override
  Widget build(BuildContext context) {
    // Not pushed over another page: a place of Photos' own, opened from the
    // sidebar, which is where searching Photos starts too.
    final top = !(ModalRoute.of(context)?.canPop ?? false);
    if (top) {
      final gutter = context.gutter;
      return ColoredBox(
        color: NfColors.bg,
        child: SafeArea(
          bottom: false,
          child: Padding(
            padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 10),
            child: PhotosHeader(
              title: title,
              subtitle: subtitle,
              avatar: avatar,
              actions: actions ?? const [],
              onMore: onMore,
            ),
          ),
        ),
      );
    }
    final compact = context.windowClass.isCompact;
    return AppBar(
      backgroundColor: NfColors.bg,
      surfaceTintColor: Colors.transparent,
      foregroundColor: NfColors.text,
      toolbarHeight: subtitle == null ? 56 : 64,
      // A phone's bar is crowded once a page has actions of its own: the
      // title has what the back button and the gap before it can spare.
      leadingWidth: compact ? 48 : null,
      titleSpacing: compact ? 4 : null,
      title: Row(
        children: [
          if (avatar != null) ...[avatar!, const SizedBox(width: 12)],
          Flexible(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(17, weight: 650, letterSpacing: -0.3),
                ),
                if (subtitle != null)
                  Text(
                    subtitle!,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: NfType.caption,
                  ),
              ],
            ),
          ),
        ],
      ),
      actions: [
        ...?actions,
        PhotosActions(upload: uploads && !(compact && addsPhotos)),
        if (onMore != null) _More(onMore!),
        const SizedBox(width: 8),
      ],
    );
  }
}
