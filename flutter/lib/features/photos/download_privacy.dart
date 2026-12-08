// SPDX-License-Identifier: AGPL-3.0-only
//
// What a save or a download leaves out of its files, asked in one small
// sheet before it starts, as the web's `DownloadSheet.svelte`. The server
// rewrites only the files' metadata as they stream; it never re-encodes
// them, and never gives a viewer more than the share they reached a photo
// through allows.

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../services/nav_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';

/// How much a download leaves out of its files.
enum PhotoStripChoice {
  /// Everything the viewer may see stays.
  none,

  /// Where they were taken goes.
  location,

  /// Location, camera, dates and descriptions go; only what showing them
  /// right needs stays.
  all;

  /// As `preparePhotoDownload`'s `strip`; null keeps everything.
  GPhotoStrip? get strip => switch (this) {
    none => null,
    location => GPhotoStrip.LOCATION,
    all => GPhotoStrip.ALL,
  };

  /// [url] asking the byte route to leave this out.
  String apply(String url) {
    if (this == none) return url;
    return '$url${url.contains('?') ? '&' : '?'}strip=$name';
  }
}

/// What the sheet is before.
enum PhotoSaveKind {
  /// Saving or downloading photos: location goes unless the viewer keeps it.
  download,

  /// Exporting the whole library, the viewer's own backup: everything stays
  /// unless they take it out.
  export;

  PhotoStripChoice get fallback => switch (this) {
    download => PhotoStripChoice.location,
    export => PhotoStripChoice.none,
  };

  String get _key => 'photos.strip.$name';
}

/// The last choice made for [kind] on this device.
Future<PhotoStripChoice> rememberedStrip(PhotoSaveKind kind) async {
  final prefs = await SharedPreferences.getInstance();
  final saved = prefs.getString(kind._key);
  return PhotoStripChoice.values.firstWhere(
    (choice) => choice.name == saved,
    orElse: () => kind.fallback,
  );
}

Future<void> rememberStrip(PhotoSaveKind kind, PhotoStripChoice choice) async {
  final prefs = await SharedPreferences.getInstance();
  await prefs.setString(kind._key, choice.name);
}

/// Ask what to leave out before [kind], starting from the last choice made
/// here. [action] names the button. [othersIncluded] says some of the photos
/// are someone else's, shared with the viewer. Completes with the choice,
/// remembered, or null when the sheet is dismissed.
Future<PhotoStripChoice?> askWhatToRemove({
  required PhotoSaveKind kind,
  required String title,
  required String action,
  bool othersIncluded = false,
}) async {
  final start = await rememberedStrip(kind);
  final choice = await getIt<NavService>().openSheet<PhotoStripChoice>(
    (context) => PhotoPrivacySheet(
      kind: kind,
      title: title,
      action: action,
      initial: start,
      othersIncluded: othersIncluded,
      onDone: (choice) => Navigator.of(context).pop(choice),
    ),
  );
  if (choice != null) await rememberStrip(kind, choice);
  return choice;
}

/// The sheet itself: two choices and a button.
class PhotoPrivacySheet extends StatefulWidget {
  const PhotoPrivacySheet({
    super.key,
    required this.kind,
    required this.title,
    required this.action,
    required this.initial,
    required this.onDone,
    this.othersIncluded = false,
  });

  final PhotoSaveKind kind;
  final String title;
  final String action;
  final PhotoStripChoice initial;
  final bool othersIncluded;
  final ValueChanged<PhotoStripChoice> onDone;

  @override
  State<PhotoPrivacySheet> createState() => _PhotoPrivacySheetState();
}

class _PhotoPrivacySheetState extends State<PhotoPrivacySheet> {
  late final _choice = signal(widget.initial);

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
    padding: const EdgeInsets.fromLTRB(22, 20, 22, 22),
    child: SignalBuilder(
      builder: (context) {
        final choice = _choice.value;
        final everything = choice == PhotoStripChoice.all;
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(widget.title, style: NfType.sectionTitle),
            if (widget.kind == PhotoSaveKind.export) ...[
              const SizedBox(height: 4),
              Text(
                'Your export is your own backup, so it keeps where your '
                'photos were taken. Remove it if you’ll share the file.',
                style: NfType.small,
              ),
            ],
            const SizedBox(height: 10),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              title: Text('Remove location', style: NfType.body),
              subtitle: everything
                  ? Text('Removed with everything else', style: NfType.caption)
                  : null,
              value: choice != PhotoStripChoice.none,
              onChanged: everything
                  ? null
                  : (on) => _choice.value = on ?? false
                        ? PhotoStripChoice.location
                        : PhotoStripChoice.none,
            ),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              title: Text(
                'Remove all other details (camera, dates…)',
                style: NfType.body,
              ),
              value: everything,
              onChanged: (on) => _choice.value = on ?? false
                  ? PhotoStripChoice.all
                  : PhotoStripChoice.location,
            ),
            const SizedBox(height: 6),
            Text(
              'Pictures and videos aren’t re-encoded; only what’s written '
              'about them goes. Files whose details can’t be removed, like '
              'RAWs, come as JPEG copies.',
              style: NfType.caption,
            ),
            if (widget.othersIncluded) ...[
              const SizedBox(height: 6),
              Text(
                'Photos shared with you without their location come without '
                'it, whatever you choose here.',
                style: NfType.caption,
              ),
            ],
            const SizedBox(height: 18),
            Align(
              alignment: Alignment.centerRight,
              child: NfButton(
                label: widget.action,
                style: NfButtonStyle.primary,
                icon: const Icon(PhosphorIconsRegular.downloadSimple),
                onPressed: () => widget.onDone(_choice.value),
              ),
            ),
          ],
        );
      },
    ),
  );
}
