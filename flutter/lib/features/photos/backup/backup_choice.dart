// SPDX-License-Identifier: AGPL-3.0-only
//
// What to back up, asked before backup starts: the camera's photos, chosen
// to begin with, or albums the viewer picks. Nothing goes up until they say.

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../services/nav_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import 'device_library.dart';

/// Ask which of [albums] to back up, starting from the camera's. Completes
/// with the albums chosen, or null when the sheet is dismissed.
Future<Set<String>?> askWhatToBackUp(List<DeviceAlbum> albums) =>
    getIt<NavService>().openSheet<Set<String>>(
      (context) => BackupChoiceSheet(
        albums: albums,
        onDone: (chosen) => Navigator.of(context).pop(chosen),
      ),
    );

class BackupChoiceSheet extends StatefulWidget {
  const BackupChoiceSheet({
    super.key,
    required this.albums,
    required this.onDone,
  });

  final List<DeviceAlbum> albums;
  final ValueChanged<Set<String>> onDone;

  @override
  State<BackupChoiceSheet> createState() => _BackupChoiceSheetState();
}

class _BackupChoiceSheetState extends State<BackupChoiceSheet> {
  late final _chosen = signal(cameraAlbumIds(widget.albums));

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
    padding: const EdgeInsets.fromLTRB(22, 20, 22, 22),
    child: SignalBuilder(
      builder: (context) {
        final chosen = _chosen.value;
        final hasCamera = widget.albums.any((album) => album.isCamera);
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('What to back up', style: NfType.sectionTitle),
            const SizedBox(height: 4),
            Text(
              hasCamera
                  ? 'What the camera takes goes to your library as it’s '
                        'taken. Screenshots, screen recordings and what '
                        'apps save stay on this phone unless you choose '
                        'their albums too.'
                  : 'This phone has no camera folder yet. Choose the albums '
                        'whose photos and videos go to your library.',
              style: NfType.small,
            ),
            const SizedBox(height: 10),
            BackupAlbumList(
              albums: widget.albums,
              chosen: chosen,
              onChanged: (next) => _chosen.value = next,
            ),
            const SizedBox(height: 6),
            Text('You can change this later.', style: NfType.caption),
            const SizedBox(height: 18),
            Align(
              alignment: Alignment.centerRight,
              child: NfButton(
                label: 'Start backup',
                style: NfButtonStyle.primary,
                icon: const Icon(PhosphorIconsRegular.cloudArrowUp),
                onPressed: chosen.isEmpty ? null : () => widget.onDone(chosen),
              ),
            ),
          ],
        );
      },
    ),
  );
}

/// [albums] to tick, the camera's marked as such. The last one chosen can't
/// be taken away when [keepOne], so backup that's on always has somewhere
/// to look.
class BackupAlbumList extends StatelessWidget {
  const BackupAlbumList({
    super.key,
    required this.albums,
    required this.chosen,
    required this.onChanged,
    this.keepOne = false,
  });

  final List<DeviceAlbum> albums;
  final Set<String> chosen;
  final ValueChanged<Set<String>> onChanged;
  final bool keepOne;

  @override
  Widget build(BuildContext context) => Column(
    children: [
      for (final album in albums)
        CheckboxListTile(
          contentPadding: EdgeInsets.zero,
          controlAffinity: ListTileControlAffinity.leading,
          title: Text(album.name, style: NfType.body),
          subtitle: Text(
            [
              if (album.isCamera) 'What the camera takes',
              '${album.count} ${album.count == 1 ? 'item' : 'items'}',
            ].join(' · '),
            style: NfType.caption,
          ),
          value: chosen.contains(album.id),
          onChanged: keepOne && chosen.length == 1 && chosen.contains(album.id)
              ? null
              : (on) => onChanged(
                  on ?? false
                      ? {...chosen, album.id}
                      : ({...chosen}..remove(album.id)),
                ),
        ),
    ],
  );
}
