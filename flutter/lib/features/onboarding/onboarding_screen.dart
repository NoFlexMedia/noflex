// SPDX-License-Identifier: AGPL-3.0-only
//
// Bringing media into a server, one library at a time: what it holds, where it
// lives on the server, what to call it, then the libraries added so far with
// their first scans. The web's `/welcome` is the reference for its steps and
// copy. Administration keeps the full form for everything this leaves out.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../services/nav_service.dart';
import '../../theme.dart';
import '../../widgets/brand_mark.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_press.dart';
import '../account/account_widgets.dart';
import '../admin/admin_format.dart';
import '../admin/admin_widgets.dart';
import '../admin/folder_picker.dart';
import '../admin/storage_folders.dart';
import 'library_setup.dart';

/// Opens onboarding over the app, at choosing what a library holds.
Future<void> openOnboarding() => getIt<NavService>().pushFullWindow<void>(
  const OnboardingScreen(skipIntro: true),
);

enum _Step { intro, storage, kind, folders, name, done }

typedef _Kind = ({
  GLibraryKind kind,
  String label,
  String hint,
  IconData icon,
  String name,
});

const List<_Kind> _kinds = [
  (
    kind: GLibraryKind.MOVIES,
    label: 'Movies',
    hint: 'Films, one folder or file each',
    icon: PhosphorIconsRegular.filmStrip,
    name: 'Movies',
  ),
  (
    kind: GLibraryKind.SHOWS,
    label: 'TV shows',
    hint: 'Series, sorted into seasons',
    icon: PhosphorIconsRegular.television,
    name: 'TV Shows',
  ),
  (
    kind: GLibraryKind.MUSIC,
    label: 'Music',
    hint: 'Artists, albums and tracks',
    icon: PhosphorIconsRegular.musicNotes,
    name: 'Music',
  ),
  (
    kind: GLibraryKind.AUDIOBOOKS,
    label: 'Audiobooks',
    hint: 'Books read aloud, chapter by chapter',
    icon: PhosphorIconsRegular.headphones,
    name: 'Audiobooks',
  ),
  (
    kind: GLibraryKind.BOOKS,
    label: 'Books',
    hint: 'EPUB, PDF and comics',
    icon: PhosphorIconsRegular.book,
    name: 'Books',
  ),
  (
    kind: GLibraryKind.PHOTOS,
    label: 'Photos',
    hint: 'Pictures and home videos',
    icon: PhosphorIconsRegular.image,
    name: 'Photos',
  ),
  (
    kind: GLibraryKind.MIXED,
    label: 'A bit of everything',
    hint: 'NoFlex sorts out each title',
    icon: PhosphorIconsRegular.stack,
    name: 'Media',
  ),
];

_Kind _kindOf(GLibraryKind kind) =>
    _kinds.firstWhere((entry) => entry.kind == kind, orElse: () => _kinds.last);

const _schedules = [
  NfOption(GScanSchedule.DISABLED, 'Manual only'),
  NfOption(GScanSchedule.HOURLY, 'Every hour'),
  NfOption(GScanSchedule.DAILY, 'Daily'),
  NfOption(GScanSchedule.WEEKLY, 'Weekly'),
];

class OnboardingScreen extends StatefulWidget {
  const OnboardingScreen({super.key, this.onDone, this.skipIntro = false});

  /// Leaves onboarding. Without it, the route closes.
  final VoidCallback? onDone;

  /// Starts at choosing a kind, for someone who asked to add a library.
  final bool skipIntro;

  @override
  State<OnboardingScreen> createState() => _OnboardingScreenState();
}

class _OnboardingScreenState extends State<OnboardingScreen> {
  late final _step = signal(widget.skipIntro ? _Step.kind : _Step.intro);
  final _kind = signal<GLibraryKind?>(null);
  final _folders = signal<List<String>>(const []);
  final _name = TextEditingController();
  final _languages = TextEditingController();
  final _named = signal(false);
  final _watching = signal(true);
  final _schedule = signal(GScanSchedule.DAILY);
  final _advanced = signal(false);
  final _saving = signal(false);
  final _setup = getIt<LibrarySetup>();
  var _forward = true;

  @override
  void initState() {
    super.initState();
    _setup.onScreen.value = true;
  }

  @override
  void dispose() {
    _setup.onScreen.value = false;
    _name.dispose();
    _languages.dispose();
    super.dispose();
  }

  void _go(_Step next) {
    _forward = next.index > _step.value.index;
    _step.value = next;
  }

  void _leave() {
    final onDone = widget.onDone;
    if (onDone != null) {
      onDone();
    } else {
      Navigator.of(context).pop();
    }
  }

  void _chooseKind(GLibraryKind kind) {
    final previous = _kind.value;
    final typed = _name.text.trim();
    // A name still the default follows the kind; one typed stays.
    if (typed.isEmpty ||
        (previous != null && typed == _kindOf(previous).name)) {
      _name.text = _kindOf(kind).name;
    }
    batch(() {
      _kind.value = kind;
      _named.value = _name.text.trim().isNotEmpty;
    });
    _go(_Step.folders);
  }

  void _another() {
    _name.clear();
    _languages.clear();
    batch(() {
      _kind.value = null;
      _folders.value = const [];
      _named.value = false;
      _watching.value = true;
      _schedule.value = GScanSchedule.DAILY;
      _advanced.value = false;
    });
    _go(_Step.kind);
  }

  Future<void> _create() async {
    final kind = _kind.value;
    if (kind == null || _folders.value.isEmpty || !_named.value) return;
    _saving.value = true;
    final library = await _setup.create(
      name: _name.text.trim(),
      kind: kind,
      paths: _folders.value,
      languages: splitList(_languages.text),
      watching: _watching.value,
      schedule: _schedule.value,
    );
    if (!mounted) return;
    _saving.value = false;
    if (library != null) _go(_Step.done);
  }

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    return Scaffold(
      backgroundColor: NfColors.bg,
      body: SafeArea(
        child: SignalBuilder(
          builder: (context) {
            final step = _step.value;
            final previous = switch (step) {
              _Step.storage => _Step.intro,
              _Step.kind when !widget.skipIntro => _Step.intro,
              _Step.folders => _Step.kind,
              _Step.name => _Step.folders,
              _ => null,
            };
            final content = Column(
              children: [
                _TopBar(
                  step: step,
                  onClose: step == _Step.intro || step == _Step.storage
                      ? null
                      : _leave,
                ),
                Expanded(
                  child: AnimatedSwitcher(
                    duration: still ? Duration.zero : NfMotion.base,
                    switchInCurve: NfMotion.easeOut,
                    switchOutCurve: NfMotion.easeOut,
                    transitionBuilder: (child, animation) {
                      final entering = child.key == ValueKey(step);
                      final from = (_forward == entering ? 1 : -1) * 0.04;
                      return FadeTransition(
                        opacity: animation,
                        child: SlideTransition(
                          position: Tween(
                            begin: Offset(from, 0),
                            end: Offset.zero,
                          ).animate(animation),
                          child: child,
                        ),
                      );
                    },
                    child: KeyedSubtree(
                      key: ValueKey(step),
                      child: _Page(
                        centered: step == _Step.intro,
                        child: switch (step) {
                          _Step.intro => _intro(),
                          _Step.storage => _storageStep(),
                          _Step.kind => _kindStep(),
                          _Step.folders => _foldersStep(),
                          _Step.name => _nameStep(),
                          _Step.done => _doneStep(),
                        },
                      ),
                    ),
                  ),
                ),
              ],
            );
            return PopScope<void>(
              canPop: previous == null,
              onPopInvokedWithResult: (didPop, _) {
                if (!didPop && previous != null) _go(previous);
              },
              child: content,
            );
          },
        ),
      ),
    );
  }

  Widget _intro() => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    mainAxisSize: MainAxisSize.min,
    children: [
      Container(
        width: 64,
        height: 64,
        decoration: BoxDecoration(
          color: NfColors.accentSoft,
          borderRadius: BorderRadius.circular(20),
        ),
        child: const Icon(
          PhosphorIconsRegular.sparkle,
          size: 28,
          color: NfColors.accent,
        ),
      ),
      const SizedBox(height: 22),
      Text('Let’s bring in your media.', style: _headline(context)),
      const SizedBox(height: 14),
      Text(
        'Tell NoFlex what you have and where it lives on the server. It finds titles, artwork and details on its own.',
        style: NfType.bodyMuted.copyWith(fontSize: 17),
      ),
      const SizedBox(height: 30),
      Wrap(
        spacing: 10,
        runSpacing: 10,
        children: [
          NfButton(
            label: 'Add a library',
            style: NfButtonStyle.primary,
            size: NfButtonSize.large,
            icon: const Icon(PhosphorIconsRegular.arrowRight),
            onPressed: () => _go(_Step.kind),
          ),
          NfButton(
            label: 'Skip for now',
            style: NfButtonStyle.ghost,
            size: NfButtonSize.large,
            onPressed: _leave,
          ),
        ],
      ),
      const SizedBox(height: 22),
      TextButton.icon(
        onPressed: () => _go(_Step.storage),
        icon: const Icon(PhosphorIconsRegular.gearSix, size: 15),
        label: Text(
          'Advanced: choose where NoFlex keeps its data',
          style: nfText(13, weight: 550, color: NfColors.text3),
        ),
      ),
    ],
  );

  Widget _storageStep() => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      const _Heading(
        'Where NoFlex keeps its data',
        'Your server is brand new, so moving now is instant.',
      ),
      const StorageFolders(),
      const SizedBox(height: 18),
      Row(
        children: [
          NfButton(
            label: 'Back',
            style: NfButtonStyle.ghost,
            icon: const Icon(PhosphorIconsRegular.arrowLeft),
            onPressed: () => _go(_Step.intro),
          ),
        ],
      ),
    ],
  );

  Widget _kindStep() {
    // Read here, so the step rebuilds; the grid lays out later.
    final selected = _kind.value;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _Heading('What’s in this library?'),
        LayoutBuilder(
          builder: (context, constraints) {
            const gap = 12.0;
            final columns = constraints.maxWidth >= 520 ? 3 : 2;
            final width =
                (constraints.maxWidth - gap * (columns - 1)) / columns;
            return Wrap(
              spacing: gap,
              runSpacing: gap,
              children: [
                for (final kind in _kinds)
                  SizedBox(
                    width: width,
                    child: _KindTile(
                      kind: kind,
                      selected: selected == kind.kind,
                      onTap: () => _chooseKind(kind.kind),
                    ),
                  ),
              ],
            );
          },
        ),
      ],
    );
  }

  Widget _foldersStep() {
    final folders = _folders.value;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _Heading(
          'Where is it on the server?',
          'Browse the server’s folders — not this device’s — and add each one that holds this media.',
        ),
        FolderBrowser(
          from: folders.lastOrNull,
          chosen: folders,
          onChoose: (path) => _folders.value = [...folders, path],
        ),
        const SizedBox(height: 18),
        AnimatedSize(
          duration: NfMotion.base,
          curve: NfMotion.easeOut,
          alignment: Alignment.topCenter,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (folders.isNotEmpty) ...[
                Text(
                  folders.length == 1
                      ? 'ADDED FOLDER'
                      : 'ADDED FOLDERS · ${folders.length}',
                  style: NfType.eyebrow,
                ),
                const SizedBox(height: 8),
                for (final path in folders)
                  _ChosenFolder(
                    path: path,
                    onRemove: () => _folders.value = [
                      for (final other in folders)
                        if (other != path) other,
                    ],
                  ),
              ],
            ],
          ),
        ),
        const SizedBox(height: 16),
        _Actions(
          onBack: () => _go(_Step.kind),
          primary: NfButton(
            label: 'Continue',
            style: NfButtonStyle.primary,
            icon: const Icon(PhosphorIconsRegular.arrowRight),
            onPressed: folders.isEmpty ? null : () => _go(_Step.name),
          ),
        ),
      ],
    );
  }

  Widget _nameStep() {
    final kind = _kindOf(_kind.value ?? GLibraryKind.MIXED);
    final folders = _folders.value;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _Heading('Name your library'),
        NfField(
          controller: _name,
          label: 'Name',
          hint: kind.name,
          autofocus: true,
          textCapitalization: TextCapitalization.words,
          textInputAction: TextInputAction.done,
          onChanged: (value) => _named.value = value.trim().isNotEmpty,
          onSubmitted: (_) => unawaited(_create()),
        ),
        const SizedBox(height: 16),
        DecoratedBox(
          decoration: BoxDecoration(
            color: NfColors.surface,
            borderRadius: BorderRadius.circular(NfRadii.l),
            border: Border.all(color: NfColors.line),
          ),
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    _KindIcon(kind.icon, size: 36),
                    const SizedBox(width: 12),
                    Expanded(child: Text(kind.label, style: NfType.label)),
                  ],
                ),
                const SizedBox(height: 12),
                for (final path in folders)
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Row(
                      children: [
                        const Icon(
                          PhosphorIconsRegular.folderSimple,
                          size: 15,
                          color: NfColors.text3,
                        ),
                        const SizedBox(width: 8),
                        Expanded(child: Text(path, style: NfType.mono)),
                      ],
                    ),
                  ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 10),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            onPressed: () => _advanced.value = !_advanced.value,
            icon: AnimatedRotation(
              turns: _advanced.value ? 0.25 : 0,
              duration: NfMotion.fast,
              child: const Icon(PhosphorIconsRegular.caretRight, size: 14),
            ),
            label: Text(
              'Advanced',
              style: nfText(13, weight: 600, color: NfColors.text2),
            ),
          ),
        ),
        AnimatedSize(
          duration: NfMotion.base,
          curve: NfMotion.easeOut,
          alignment: Alignment.topCenter,
          child: !_advanced.value
              ? const SizedBox(width: double.infinity)
              : Padding(
                  padding: const EdgeInsets.only(top: 4, bottom: 8),
                  child: AdminStack(
                    gap: 14,
                    children: [
                      Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          NfField(
                            controller: _languages,
                            label: 'Preferred metadata languages',
                            hint: 'en, ja',
                            autocorrect: false,
                          ),
                          const FieldNote(
                            'BCP-47 tags, most preferred first. Empty uses the server’s default.',
                          ),
                        ],
                      ),
                      AccountToggle(
                        title: 'Watch folders for changes',
                        detail: 'Pick up new media as it arrives',
                        value: _watching.value,
                        onChanged: (value) => _watching.value = value,
                      ),
                      AdminSelect<GScanSchedule>(
                        label: 'Scheduled rescans',
                        options: _schedules,
                        value: _schedule.value,
                        onChanged: (value) => _schedule.value = value,
                      ),
                    ],
                  ),
                ),
        ),
        const SizedBox(height: 16),
        _Actions(
          onBack: () => _go(_Step.folders),
          primary: NfButton(
            label: 'Add library',
            style: NfButtonStyle.primary,
            icon: const Icon(PhosphorIconsRegular.plus),
            busy: _saving.value,
            onPressed: _named.value && !_saving.value
                ? () => unawaited(_create())
                : null,
          ),
        ),
      ],
    );
  }

  Widget _doneStep() {
    final added = _setup.added.value;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _Heading(
          'Your libraries',
          'Scanning runs in the background — you can start watching as titles appear.',
        ),
        for (final entry in added) _AddedRow(entry: entry),
        const SizedBox(height: 18),
        Wrap(
          alignment: WrapAlignment.end,
          spacing: 10,
          runSpacing: 10,
          children: [
            NfButton(
              label: 'Add another library',
              icon: const Icon(PhosphorIconsRegular.plus),
              onPressed: _another,
            ),
            NfButton(
              label: 'Go to home',
              style: NfButtonStyle.primary,
              icon: const Icon(PhosphorIconsRegular.arrowRight),
              onPressed: _leave,
            ),
          ],
        ),
      ],
    );
  }
}

TextStyle _headline(BuildContext context) => nfText(
  MediaQuery.sizeOf(context).width >= 600 ? 44 : 34,
  weight: 750,
  letterSpacing: -1.6,
  height: 1.05,
);

/// A step's column: centered at most 720 wide, scrolling when it overflows.
class _Page extends StatelessWidget {
  const _Page({required this.child, this.centered = false});
  final Widget child;
  final bool centered;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) => SingleChildScrollView(
      padding: EdgeInsets.symmetric(
        horizontal: constraints.maxWidth >= 600 ? 32 : 20,
        vertical: 24,
      ),
      child: ConstrainedBox(
        constraints: BoxConstraints(
          minHeight: centered ? constraints.maxHeight - 48 : 0,
        ),
        child: Align(
          alignment: centered ? Alignment.center : Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 720),
            child: child,
          ),
        ),
      ),
    ),
  );
}

class _TopBar extends StatelessWidget {
  const _TopBar({required this.step, required this.onClose});
  final _Step step;
  final VoidCallback? onClose;

  @override
  Widget build(BuildContext context) {
    // Intro and storage have no place in the count; the overview is the last
    // segment.
    final at = step.index - _Step.kind.index;
    const segments = 4;
    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 12, 12, 0),
      child: Column(
        children: [
          SizedBox(
            height: 44,
            child: Row(
              children: [
                const BrandMark(size: 26),
                const SizedBox(width: 10),
                Text('NoFlex', style: nfText(15, weight: 700)),
                const Spacer(),
                if (onClose != null)
                  NfIconButton(
                    icon: PhosphorIconsRegular.x,
                    label: 'Close',
                    iconSize: 18,
                    onPressed: onClose,
                  ),
              ],
            ),
          ),
          const SizedBox(height: 8),
          AnimatedOpacity(
            opacity: at < 0 ? 0 : 1,
            duration: NfMotion.base,
            child: Padding(
              padding: const EdgeInsets.only(right: 8),
              child: Row(
                children: [
                  for (var i = 0; i < segments; i++) ...[
                    if (i > 0) const SizedBox(width: 6),
                    Expanded(
                      child: AnimatedContainer(
                        duration: NfMotion.base,
                        curve: NfMotion.easeOut,
                        height: 3,
                        decoration: BoxDecoration(
                          color: i <= at ? NfColors.accent : NfColors.surface3,
                          borderRadius: BorderRadius.circular(NfRadii.pill),
                        ),
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _Heading extends StatelessWidget {
  const _Heading(this.title, [this.detail]);
  final String title;
  final String? detail;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 8, bottom: 22),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(title, style: NfType.pageTitle),
        if (detail != null) ...[
          const SizedBox(height: 8),
          Text(detail!, style: NfType.bodyMuted),
        ],
      ],
    ),
  );
}

class _Actions extends StatelessWidget {
  const _Actions({required this.onBack, required this.primary});
  final VoidCallback onBack;
  final Widget primary;

  @override
  Widget build(BuildContext context) => Row(
    mainAxisAlignment: MainAxisAlignment.spaceBetween,
    children: [
      NfButton(
        label: 'Back',
        style: NfButtonStyle.ghost,
        icon: const Icon(PhosphorIconsRegular.arrowLeft),
        onPressed: onBack,
      ),
      const SizedBox(width: 12),
      // Gives way before the row overflows: the label ellipsizes.
      Flexible(child: primary),
    ],
  );
}

class _KindIcon extends StatelessWidget {
  const _KindIcon(this.icon, {this.size = 44});
  final IconData icon;
  final double size;

  @override
  Widget build(BuildContext context) => Container(
    width: size,
    height: size,
    decoration: BoxDecoration(
      color: NfColors.accentSoft,
      borderRadius: BorderRadius.circular(NfRadii.m),
    ),
    child: Icon(icon, size: size / 2, color: NfColors.accent),
  );
}

class _KindTile extends StatelessWidget {
  const _KindTile({
    required this.kind,
    required this.selected,
    required this.onTap,
  });

  final _Kind kind;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => NfPressable(
    scale: 0.97,
    builder: (context, onPress) => Material(
      color: NfColors.surface,
      clipBehavior: Clip.antiAlias,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(NfRadii.l),
        side: BorderSide(color: selected ? NfColors.accent : NfColors.line),
      ),
      child: InkWell(
        onTap: onTap,
        onHighlightChanged: onPress,
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              _KindIcon(kind.icon),
              const SizedBox(height: 14),
              Text(kind.label, style: nfText(15, weight: 650)),
              const SizedBox(height: 3),
              Text(
                kind.hint,
                style: NfType.caption,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
              ),
            ],
          ),
        ),
      ),
    ),
  );
}

class _ChosenFolder extends StatelessWidget {
  const _ChosenFolder({required this.path, required this.onRemove});
  final String path;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: 6),
    child: DecoratedBox(
      decoration: BoxDecoration(
        color: NfColors.accentSoft,
        borderRadius: BorderRadius.circular(NfRadii.m),
      ),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14, 4, 4, 4),
        child: Row(
          children: [
            const Icon(
              PhosphorIconsRegular.folderSimple,
              size: 17,
              color: NfColors.accent,
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Text(
                path,
                style: NfType.mono.copyWith(color: NfColors.text),
              ),
            ),
            NfIconButton(
              icon: PhosphorIconsRegular.x,
              label: 'Remove ${folderName(path)}',
              size: 36,
              iconSize: 15,
              onPressed: onRemove,
            ),
          ],
        ),
      ),
    ),
  );
}

class _AddedRow extends StatelessWidget {
  const _AddedRow({required this.entry});
  final AddedLibrary entry;

  @override
  Widget build(BuildContext context) {
    final library = entry.library;
    final kind = _kindOf(library.kind);
    final scan = entry.scan;
    final Widget status = switch (scan?.state) {
      GScanState.RUNNING => Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          const SizedBox.square(
            dimension: 14,
            child: CircularProgressIndicator(strokeWidth: 1.8),
          ),
          const SizedBox(width: 8),
          Flexible(child: Text('Scanning…', style: NfType.small)),
        ],
      ),
      GScanState.FAILED => Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          const Icon(
            PhosphorIconsRegular.warningCircle,
            size: 15,
            color: NfColors.danger,
          ),
          const SizedBox(width: 6),
          Flexible(
            child: Text(
              'Scan failed',
              style: NfType.small.copyWith(color: NfColors.danger),
            ),
          ),
        ],
      ),
      null => Text('Not scanned yet', style: NfType.caption),
      GScanState.IDLE => Text('Not scanning right now', style: NfType.caption),
      _ => Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          const Icon(
            PhosphorIconsRegular.checkCircle,
            size: 15,
            color: NfColors.success,
          ),
          const SizedBox(width: 6),
          Flexible(
            child: Text(
              'Found ${plural(scan?.summary?.added ?? 0, 'title')}',
              style: NfType.small.copyWith(color: NfColors.success),
            ),
          ),
        ],
      ),
    };
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: NfColors.surface,
          borderRadius: BorderRadius.circular(NfRadii.l),
          border: Border.all(color: NfColors.line),
        ),
        child: Padding(
          padding: const EdgeInsets.all(14),
          child: LayoutBuilder(
            builder: (context, constraints) {
              final changing = AnimatedSwitcher(
                duration: NfMotion.base,
                child: KeyedSubtree(key: ValueKey(scan?.state), child: status),
              );
              // Beside the name, the status squeezes it on a phone; under it,
              // both get the width.
              final narrow = constraints.maxWidth <= 480;
              return Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      _KindIcon(kind.icon, size: 40),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              library.name,
                              style: NfType.label,
                              overflow: TextOverflow.ellipsis,
                            ),
                            const SizedBox(height: 2),
                            Text(
                              '${kind.label} · ${plural(library.paths.length, 'folder')}',
                              style: NfType.caption,
                            ),
                          ],
                        ),
                      ),
                      if (!narrow) ...[const SizedBox(width: 10), changing],
                    ],
                  ),
                  if (narrow)
                    Padding(
                      padding: const EdgeInsets.only(top: 10, left: 52),
                      child: changing,
                    ),
                  if (scan?.state == GScanState.FAILED && scan?.error != null)
                    Padding(
                      padding: EdgeInsets.only(top: 10, left: narrow ? 52 : 0),
                      child: Text(scan!.error!, style: NfType.small),
                    ),
                ],
              );
            },
          ),
        ),
      ),
    );
  }
}
