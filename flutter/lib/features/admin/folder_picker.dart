// SPDX-License-Identifier: AGPL-3.0-only
//
// The server's folders, browsed from here, for a library's folders: the server
// may be another machine, so typing its paths from memory is the alternative.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/folder_places.req.gql.dart';
import '../../graphql/queries/__generated__/directory_listing.data.gql.dart';
import '../../graphql/queries/__generated__/directory_listing.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_state.dart';
import 'admin_widgets.dart';

typedef FolderListing = GDirectoryListingData_directoryListing;

/// Opens the server's folders at [from], or where media usually lives, and
/// returns the folder chosen. With [allowNew], a typed path that isn't there
/// can be chosen too, for a caller that creates it.
Future<String?> pickServerFolder({String? from, bool allowNew = false}) =>
    getIt<NavService>().openSheet<String>(
      (context) => AdminSheet(
        title: 'Choose a folder',
        description: 'Folders on the server, as it sees them.',
        footer: [
          NfButton(
            label: 'Cancel',
            style: NfButtonStyle.ghost,
            onPressed: () => Navigator.of(context).pop(),
          ),
        ],
        child: FolderBrowser(
          from: from,
          allowNew: allowNew,
          onChoose: (path) => Navigator.of(context).pop(path),
        ),
      ),
      wide: true,
    );

/// The last component of a server path, whichever separator it uses.
String folderName(String path) => path
    .split(RegExp(r'[/\\]'))
    .lastWhere((part) => part.isNotEmpty, orElse: () => path);

/// The folder above [path], lexically: `/` above a top-level folder, `D:\`
/// above one on a drive.
String _parentOf(String path) {
  final trimmed = path.length > 1
      ? path.replaceAll(RegExp(r'[/\\]+$'), '')
      : path;
  final cut = trimmed.replaceFirst(RegExp(r'[/\\][^/\\]*$'), '');
  if (cut.isEmpty) {
    return path.contains(r'\') && !path.contains('/') ? r'\' : '/';
  }
  return RegExp(r'^[A-Za-z]:$').hasMatch(cut) ? '$cut\\' : cut;
}

/// The server's folders, one level at a time: places to start from, a path to
/// type, the folders inside, and a button to choose the one open. Opening at
/// a folder that's gone opens the nearest one above it that exists.
class FolderBrowser extends StatefulWidget {
  const FolderBrowser({
    super.key,
    required this.onChoose,
    this.from,
    this.chosen = const [],
    this.allowNew = false,
  });

  final ValueChanged<String> onChoose;
  final String? from;

  /// Folders already chosen, which can't be chosen twice.
  final List<String> chosen;

  /// Whether a typed folder that doesn't exist may be chosen, for a caller
  /// whose server creates it.
  final bool allowNew;

  @override
  State<FolderBrowser> createState() => _FolderBrowserState();
}

class _FolderBrowserState extends State<FolderBrowser> {
  /// How far up a missing start is followed before giving up.
  static const _fallBackTries = 12;

  final _typed = TextEditingController();
  final _listing = signal<FolderListing?>(null);
  final _places = signal<List<({String name, String path})>>(const []);
  final _loading = signal(true);
  final _error = signal<String?>(null);
  final _showHidden = signal(false);

  /// A typed folder that isn't there, offered for creating.
  final _missing = signal<String?>(null);
  var _run = 0;

  @override
  void initState() {
    super.initState();
    final begin = widget.from?.trim() ?? '';
    if (begin.isNotEmpty) unawaited(_go(begin, fallBack: true));
    unawaited(_loadPlaces(open: begin.isEmpty));
  }

  @override
  void dispose() {
    _typed.dispose();
    super.dispose();
  }

  /// Somewhere media usually lives beats the top of the filesystem.
  Future<void> _loadPlaces({required bool open}) async {
    try {
      final data = await getIt<GraphqlService>().run(
        GFolderPlacesReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      if (!mounted) return;
      _places.value = [
        for (final place in data.folderPlaces)
          (name: place.name, path: place.path),
      ];
      if (open) {
        await _go(_places.value.firstOrNull?.path ?? '', fallBack: true);
      }
    } on Exception {
      if (mounted && open) await _go('');
    }
  }

  Future<void> _go(String path, {bool fallBack = false}) async {
    final mine = ++_run;
    batch(() {
      _loading.value = true;
      _error.value = null;
      _missing.value = null;
    });
    var tries = fallBack ? _fallBackTries : 1;
    String? target = path.isEmpty ? null : path;
    while (tries-- > 0) {
      try {
        final data = await getIt<GraphqlService>().run(
          GDirectoryListingReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.path = target
              ..vars.showHidden = _showHidden.value,
          ),
        );
        if (!mounted || mine != _run) return;
        _typed.text = data.directoryListing.path;
        batch(() {
          _listing.value = data.directoryListing;
          _loading.value = false;
        });
        return;
      } on Exception catch (cause) {
        if (!mounted || mine != _run) return;
        final codes = cause is ApiError ? cause.codes : const <String>[];
        final absent = target != null && codes.contains('NOT_FOUND');
        final fallible =
            tries > 0 &&
            target != null &&
            (absent || codes.contains('NOT_A_FOLDER'));
        if (!fallible) {
          batch(() {
            _error.value = switch (cause) {
              ApiError(:final message) => message,
              ServerUnreachable(:final message) => message,
              _ => cause.toString(),
            };
            if (absent && widget.allowNew) _missing.value = target;
            _loading.value = false;
          });
          return;
        }
        final up = _parentOf(target);
        target = up == target ? null : up;
      }
    }
  }

  void _submitTyped() {
    final path = _typed.text.trim();
    if (path.isNotEmpty && path != _listing.value?.path) unawaited(_go(path));
  }

  void _toggleHidden(bool show) {
    _showHidden.value = show;
    final current = _listing.value;
    if (current != null) unawaited(_go(current.path));
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final current = _listing.value;
      final loading = _loading.value;
      final error = _error.value;
      final missing = _missing.value;
      final drives = current?.path == '';
      final here =
          missing ??
          (current != null && error == null && !drives ? current.path : '');
      final already = here.isNotEmpty && widget.chosen.contains(here);
      final selection = here.isNotEmpty && !loading && !already ? here : null;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              NfIconButton(
                icon: PhosphorIconsRegular.arrowUp,
                label: 'Up one folder',
                size: 42,
                iconSize: 18,
                onPressed: current?.parent == null || loading
                    ? null
                    : () => unawaited(_go(current!.parent!)),
              ),
              const SizedBox(width: 6),
              Expanded(
                child: NfField(
                  controller: _typed,
                  hint: '/',
                  autocorrect: false,
                  textInputAction: TextInputAction.go,
                  onSubmitted: (_) => _submitTyped(),
                  suffix: NfIconButton(
                    icon: PhosphorIconsRegular.arrowRight,
                    label: 'Go to this path',
                    size: 38,
                    iconSize: 16,
                    onPressed: _submitTyped,
                  ),
                ),
              ),
            ],
          ),
          if (_places.value.isNotEmpty) ...[
            const SizedBox(height: 10),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final place in _places.value)
                  Tooltip(
                    message: place.path,
                    child: NfChip(
                      place.name,
                      selected: place.path == current?.path,
                      icon: PhosphorIconsRegular.hardDrives,
                      onTap: () => unawaited(_go(place.path)),
                      size: NfChipSize.regular,
                    ),
                  ),
              ],
            ),
          ],
          const SizedBox(height: 10),
          DecoratedBox(
            decoration: BoxDecoration(
              color: NfColors.surface,
              borderRadius: BorderRadius.circular(NfRadii.m),
              border: Border.all(color: NfColors.line),
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(minHeight: 140, maxHeight: 300),
              child: switch (()) {
                _ when missing != null => _Compact(
                  icon: PhosphorIconsRegular.folderSimple,
                  title: 'No folder here yet',
                  message: 'The server can create $missing for you.',
                ),
                _ when error != null => _Compact(
                  icon: PhosphorIconsRegular.warningCircle,
                  danger: true,
                  title: 'Couldn’t open this folder',
                  message: error,
                  actionLabel: current != null ? 'Back' : 'Try again',
                  onAction: () => unawaited(_go(current?.path ?? '')),
                ),
                _ when current == null => const Padding(
                  padding: EdgeInsets.all(6),
                  child: NfSkeletonRows(count: 4, height: 40),
                ),
                _ when current.entries.isEmpty => _Compact(
                  icon: PhosphorIconsRegular.folderSimple,
                  title: 'No folders inside',
                  message: _showHidden.value
                      ? 'Pick this folder, or go up.'
                      : 'Pick this folder, go up, or show hidden folders.',
                ),
                _ => AnimatedOpacity(
                  opacity: loading ? 0.5 : 1,
                  duration: NfMotion.fast,
                  child: ListView(
                    shrinkWrap: true,
                    padding: const EdgeInsets.all(4),
                    children: [
                      for (final entry in current.entries)
                        _FolderRow(
                          name: entry.name,
                          drive: drives,
                          hidden: entry.hidden,
                          added: widget.chosen.contains(entry.path),
                          onTap: () => unawaited(_go(entry.path)),
                        ),
                      if (current.truncated)
                        Padding(
                          padding: const EdgeInsets.fromLTRB(10, 8, 10, 10),
                          child: Text(
                            'Only the first ${current.entries.length} are shown. Type a path to go further.',
                            style: NfType.caption,
                          ),
                        ),
                    ],
                  ),
                ),
              },
            ),
          ),
          const SizedBox(height: 4),
          AdminCheck(
            label: 'Show hidden folders',
            value: _showHidden.value,
            onChanged: _toggleHidden,
          ),
          const SizedBox(height: 4),
          LayoutBuilder(
            builder: (context, constraints) {
              final picked = Text(
                here.isEmpty ? 'Choose a folder' : here,
                style: here.isEmpty
                    ? NfType.caption
                    : NfType.mono.copyWith(color: NfColors.text3),
                overflow: TextOverflow.ellipsis,
              );
              final button = NfButton(
                expand: constraints.maxWidth <= 480,
                label: already
                    ? 'Added'
                    : missing != null
                    ? 'Create and use this folder'
                    : 'Use “${folderName(here.isEmpty ? 'this folder' : here)}”',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                icon: Icon(
                  missing != null
                      ? PhosphorIconsRegular.folderPlus
                      : PhosphorIconsRegular.check,
                ),
                onPressed: selection == null
                    ? null
                    : () => widget.onChoose(selection),
              );
              // A folder's name can be long: on a phone the button takes a
              // line of its own rather than pushing past the edge.
              if (constraints.maxWidth <= 480) {
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [picked, const SizedBox(height: 8), button],
                );
              }
              return Row(
                children: [
                  Expanded(flex: 3, child: picked),
                  const SizedBox(width: 10),
                  Flexible(
                    flex: 2,
                    child: Align(
                      alignment: Alignment.centerRight,
                      child: button,
                    ),
                  ),
                ],
              );
            },
          ),
        ],
      );
    },
  );
}

/// An empty or failed listing, inside the list's frame.
class _Compact extends StatelessWidget {
  const _Compact({
    required this.icon,
    required this.title,
    required this.message,
    this.danger = false,
    this.actionLabel,
    this.onAction,
  });

  final IconData icon;
  final String title;
  final String message;
  final bool danger;
  final String? actionLabel;
  final VoidCallback? onAction;

  @override
  Widget build(BuildContext context) => Center(
    child: Padding(
      padding: const EdgeInsets.all(18),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(
            icon,
            size: 22,
            color: danger ? NfColors.danger : NfColors.text3,
          ),
          const SizedBox(height: 8),
          Text(title, style: NfType.label, textAlign: TextAlign.center),
          const SizedBox(height: 4),
          Text(message, style: NfType.small, textAlign: TextAlign.center),
          if (actionLabel != null) ...[
            const SizedBox(height: 10),
            NfButton(
              label: actionLabel!,
              size: NfButtonSize.small,
              onPressed: onAction,
            ),
          ],
        ],
      ),
    ),
  );
}

class _FolderRow extends StatelessWidget {
  const _FolderRow({
    required this.name,
    required this.onTap,
    this.drive = false,
    this.hidden = false,
    this.added = false,
  });

  final String name;
  final VoidCallback? onTap;
  final bool drive;
  final bool hidden;
  final bool added;

  @override
  Widget build(BuildContext context) => InkWell(
    borderRadius: BorderRadius.circular(NfRadii.s),
    onTap: onTap,
    child: Padding(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 11),
      child: Row(
        children: [
          Icon(
            drive
                ? PhosphorIconsRegular.hardDrives
                : PhosphorIconsFill.folderSimple,
            size: 18,
            color: hidden ? NfColors.text3 : NfColors.text2,
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              name,
              style: nfText(
                14,
                weight: 550,
                color: hidden ? NfColors.text2 : NfColors.text,
              ),
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (added) ...[
            const NfChip('Added', tone: ChipTone.progress),
            const SizedBox(width: 6),
          ],
          if (hidden)
            const Padding(
              padding: EdgeInsets.only(right: 6),
              child: Icon(
                PhosphorIconsRegular.eyeSlash,
                size: 15,
                color: NfColors.text3,
              ),
            ),
          const Icon(
            PhosphorIconsRegular.caretRight,
            size: 15,
            color: NfColors.text3,
          ),
        ],
      ),
    ),
  );
}
