// SPDX-License-Identifier: AGPL-3.0-only
//
// Choosing photos and videos from this phone's gallery to upload, through
// photo_manager as backup reads them: the system's own pickers hand over
// copies, which on iOS can't reach the camera roll's originals and on
// Android lose their location without `ACCESS_MEDIA_LOCATION`.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:photo_manager/photo_manager.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../browse/work_browser.dart';
import 'backup/device_library.dart';
import 'photo_tile.dart';

/// Let the viewer choose photos and videos on this device; null when they
/// leave without choosing. [action] names what choosing does ("Upload").
Future<List<AssetEntity>?> pickDevicePhotos({
  required String title,
  required String action,
}) => getIt<NavService>().push<List<AssetEntity>>(
  DevicePickerPage(title: title, action: action),
);

final _newestFirst = FilterOptionGroup(
  orders: const [OrderOption(type: OrderOptionType.createDate, asc: false)],
);

/// Assets read per page as the grid scrolls to them.
const _pageSize = 120;

class DevicePickerPage extends StatefulWidget {
  const DevicePickerPage({
    super.key,
    required this.title,
    required this.action,
  });

  final String title;
  final String action;

  @override
  State<DevicePickerPage> createState() => _DevicePickerPageState();
}

class _DevicePickerPageState extends State<DevicePickerPage> {
  final _access = signal<DeviceAccess?>(null);
  final _albums = signal<List<AssetPathEntity>>(const []);
  final _album = signal<AssetPathEntity?>(null);

  /// Null while it's being counted.
  final _count = signal<int?>(null);
  final _pages = signal<Map<int, List<AssetEntity>>>(const {});
  final _picked = signal<Map<String, AssetEntity>>(const {});
  final _loading = <int>{};

  /// Bumped on every change of album, so pages read for one before it are
  /// dropped.
  var _generation = 0;

  @override
  void initState() {
    super.initState();
    unawaited(_start());
  }

  Future<void> _start() async {
    final access = await deviceAccess(ask: true);
    if (!mounted) return;
    _access.value = access;
    if (access != DeviceAccess.none) await _loadAlbums();
  }

  Future<void> _loadAlbums() async {
    final paths = await PhotoManager.getAssetPathList(
      type: RequestType.common,
      hasAll: true,
      filterOption: _newestFirst,
    );
    if (!mounted) return;
    final all = paths.where((path) => path.isAll).firstOrNull;
    final current = _album.value;
    _albums.value = paths;
    await _open(
      paths.where((path) => path.id == current?.id).firstOrNull ??
          all ??
          paths.firstOrNull,
    );
  }

  Future<void> _open(AssetPathEntity? album) async {
    final generation = ++_generation;
    _loading.clear();
    batch(() {
      _album.value = album;
      _pages.value = const {};
      _count.value = album == null ? 0 : null;
    });
    if (album == null) return;
    final count = await album.assetCountAsync;
    if (!mounted || generation != _generation) return;
    _count.value = count;
  }

  Future<void> _loadPage(int page) async {
    final album = _album.value;
    if (album == null || !_loading.add(page)) return;
    final generation = _generation;
    final assets = await album.getAssetListPaged(page: page, size: _pageSize);
    if (!mounted || generation != _generation) return;
    _pages.value = {..._pages.value, page: assets};
  }

  AssetEntity? _assetAt(int index) {
    final page = index ~/ _pageSize;
    final assets = _pages.value[page];
    if (assets == null) {
      // Read it after this frame: reading a signal's page mid-build mustn't
      // write to it.
      scheduleMicrotask(() => unawaited(_loadPage(page)));
      return null;
    }
    final at = index % _pageSize;
    return at < assets.length ? assets[at] : null;
  }

  void _toggle(AssetEntity asset) {
    final picked = {..._picked.value};
    if (picked.remove(asset.id) == null) picked[asset.id] = asset;
    _picked.value = picked;
  }

  Future<void> _chooseAlbum() async {
    final albums = _albums.value;
    if (albums.length < 2) return;
    final counts = await Future.wait(albums.map((a) => a.assetCountAsync));
    final chosen = await pickOption<String>(
      title: 'Album',
      selected: _album.value?.id,
      options: [
        for (final (i, album) in albums.indexed)
          NfOption(album.id, _albumName(album), detail: '${counts[i]}'),
      ],
    );
    if (chosen == null || chosen == _album.value?.id) return;
    await _open(albums.firstWhere((album) => album.id == chosen));
  }

  Future<void> _chooseMore() async {
    await PhotoManager.presentLimited();
    if (mounted) await _loadAlbums();
  }

  void _done() {
    final picked = _picked.value.values.toList();
    if (picked.isEmpty) return;
    Navigator.of(context).pop(picked);
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final picked = _picked.value;
      return Scaffold(
        appBar: NfPageBar(
          title: widget.title,
          actions: [
            Padding(
              padding: const EdgeInsets.only(right: 12),
              child: NfButton(
                label: picked.isEmpty
                    ? widget.action
                    : '${widget.action} ${picked.length}',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                onPressed: picked.isEmpty ? null : _done,
              ),
            ),
          ],
        ),
        body: _body(context),
      );
    },
  );

  Widget _body(BuildContext context) {
    final access = _access.value;
    if (access == null) return const Center(child: CircularProgressIndicator());
    if (access == DeviceAccess.none) {
      return NfState(
        icon: PhosphorIconsRegular.images,
        title: 'NoFlex can’t see your photos',
        message:
            'Allow access to your photos and videos in this device’s '
            'settings to choose some to upload.',
        actionLabel: 'Open settings',
        onAction: () => unawaited(PhotoManager.openSetting()),
      );
    }
    final gutter = context.gutter;
    final album = _album.value;
    final count = _count.value;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: EdgeInsets.fromLTRB(gutter, 4, gutter, 10),
          child: Row(
            children: [
              Flexible(
                child: NfButton(
                  label: album == null ? 'No albums' : _albumName(album),
                  size: NfButtonSize.small,
                  icon: const Icon(PhosphorIconsRegular.caretDown, size: 16),
                  onPressed: _albums.value.length < 2
                      ? null
                      : () => unawaited(_chooseAlbum()),
                ),
              ),
              if (_picked.value.isNotEmpty) ...[
                const Spacer(),
                NfButton(
                  label: 'Clear',
                  size: NfButtonSize.small,
                  style: NfButtonStyle.ghost,
                  onPressed: () => _picked.value = const {},
                ),
              ],
            ],
          ),
        ),
        if (access == DeviceAccess.limited)
          Padding(
            padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 10),
            child: NfPanel(
              child: Row(
                children: [
                  const Icon(
                    PhosphorIconsRegular.lockSimple,
                    color: NfColors.text2,
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Text(
                      'NoFlex sees only the photos you’ve chosen.',
                      style: NfType.small,
                    ),
                  ),
                  NfButton(
                    label: 'Choose more',
                    size: NfButtonSize.small,
                    onPressed: () => unawaited(_chooseMore()),
                  ),
                ],
              ),
            ),
          ),
        Expanded(
          child: count == null
              ? const SizedBox.shrink()
              : count == 0
              ? const NfState(
                  icon: PhosphorIconsRegular.images,
                  title: 'No photos here',
                  message: 'Photos and videos on this device show here.',
                )
              : LayoutBuilder(
                  builder: (context, constraints) {
                    final width = constraints.maxWidth - gutter * 2;
                    final columns = (width / 110).floor().clamp(3, 12);
                    return GridView.builder(
                      key: ValueKey(album?.id),
                      padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 48),
                      gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                        crossAxisCount: columns,
                        mainAxisSpacing: 2,
                        crossAxisSpacing: 2,
                      ),
                      itemCount: count,
                      itemBuilder: (context, index) => SignalBuilder(
                        builder: (context) {
                          final asset = _assetAt(index);
                          if (asset == null) {
                            return const ColoredBox(color: NfColors.surface2);
                          }
                          final selected = _picked.value.containsKey(asset.id);
                          return PhotoTile(
                            item: localPhotoOf(asset),
                            markLocal: false,
                            selecting: true,
                            selected: selected,
                            onOpen: () => _toggle(asset),
                            onPick: () => _toggle(asset),
                          );
                        },
                      ),
                    );
                  },
                ),
        ),
      ],
    );
  }
}

String _albumName(AssetPathEntity album) => album.isAll
    ? 'Everything on this device'
    : album.name.isEmpty
    ? 'Unnamed album'
    : album.name;
