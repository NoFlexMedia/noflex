// SPDX-License-Identifier: AGPL-3.0-only
//
// Playlist files: an .m3u/.m3u8 from another player imported as a new
// playlist, and a playlist saved as an M3U8. The server reads and writes
// the files; exported paths are relative to the library's root.

import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:material_ui/material_ui.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/import_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/playlist_m3u.req.gql.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';

/// The largest playlist file the server reads.
const _maxFileBytes = 4 << 20;

/// The name a playlist file gives its playlist: the file's, less `.m3u8`.
String titleFromFileName(String name) =>
    name.replaceFirst(RegExp(r'\.m3u8?$', caseSensitive: false), '').trim();

/// A file name safe on every system for a playlist titled [title].
String playlistFileName(String title) {
  final safe = title
      .replaceAll(RegExp(r'[\\/:*?"<>|\x00-\x1f]+'), ' ')
      .replaceAll(RegExp(r'\s+'), ' ')
      .trim();
  return '${safe.isEmpty ? 'Playlist' : safe}.m3u8';
}

/// Pick an .m3u/.m3u8 file and make a playlist of it. Everything matched
/// says so in a toast; anything that didn't is listed in a sheet. The new
/// playlist's id, or null when nothing was made.
Future<String?> importPlaylistFile() async {
  final picked = await FilePicker.pickFile(
    dialogTitle: 'Import a playlist',
    type: FileType.custom,
    allowedExtensions: const ['m3u', 'm3u8'],
  );
  if (picked == null) return null;
  final toasts = getIt<ToastService>();
  final data = await toasts.attempt(() async {
    final bytes = await picked.readAsBytes();
    if (bytes.length > _maxFileBytes) {
      throw const FormatException('That playlist file is too large.');
    }
    final title = titleFromFileName(picked.name);
    return getIt<GraphqlService>().run(
      GImportPlaylistReq(
        (b) => b.vars
          ..file = base64Encode(bytes)
          ..title = title.isEmpty ? null : title,
      ),
    );
  });
  if (data == null) return null;
  final result = data.importPlaylist;
  final made = result.playlist;
  if (made != null && result.unmatched == 0) {
    toasts.show(
      'Imported “${made.title}”: all ${result.matched} '
      '${result.matched == 1 ? 'track' : 'tracks'}',
      kind: ToastKind.success,
    );
    return made.id;
  }
  await getIt<NavService>().openSheet<void>(
    (context) => _ImportReport(
      title: made == null ? 'Nothing matched' : 'Imported “${made.title}”',
      message: made == null
          ? 'None of the file’s entries matched a track in the library you '
                'can play:'
          : '${result.matched} of ${result.matched + result.unmatched} '
                'entries matched tracks in the library. These didn’t:',
      lines: result.unmatchedEntries.toList(),
      more: result.unmatched - result.unmatchedEntries.length,
    ),
  );
  return made?.id;
}

/// Save playlist [id] as an M3U8 wherever the listener picks.
Future<void> exportPlaylistFile(String id, String title) async {
  final toasts = getIt<ToastService>();
  final data = await toasts.attempt(
    () => getIt<GraphqlService>().run(GPlaylistM3uReq((b) => b.vars.id = id)),
  );
  if (data == null) return;
  final saved = await toasts.attempt(
    () => FilePicker.saveFile(
      dialogTitle: 'Export playlist',
      fileName: playlistFileName(title),
      bytes: Uint8List.fromList(utf8.encode(data.playlistM3u)),
      mimeType: 'audio/x-mpegurl',
    ),
  );
  if (saved != null) toasts.show('Playlist saved', kind: ToastKind.success);
}

class _ImportReport extends StatelessWidget {
  const _ImportReport({
    required this.title,
    required this.message,
    required this.lines,
    required this.more,
  });
  final String title;
  final String message;
  final List<String> lines;
  final int more;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.all(22),
    child: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(title, style: NfType.sectionTitle),
        const SizedBox(height: 8),
        Text(message, style: NfType.bodyMuted),
        const SizedBox(height: 14),
        Flexible(
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: NfColors.surface2,
              borderRadius: BorderRadius.circular(NfRadii.m),
            ),
            child: ListView(
              shrinkWrap: true,
              padding: const EdgeInsets.all(12),
              children: [
                for (final line in lines)
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 2),
                    child: Text(
                      line,
                      style: NfType.caption.copyWith(
                        color: NfColors.text2,
                        fontFamily: 'monospace',
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ),
        if (more > 0) ...[
          const SizedBox(height: 8),
          Text('and $more more', style: NfType.caption),
        ],
        const SizedBox(height: 18),
        Align(
          alignment: Alignment.centerRight,
          child: NfButton(
            label: 'Done',
            style: NfButtonStyle.primary,
            onPressed: () => Navigator.of(context).pop(),
          ),
        ),
      ],
    ),
  );
}
