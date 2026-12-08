// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/fragments/__generated__/scan_status_fields.data.gql.dart';
import '../../../services/session.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_field.dart';
import '../../../widgets/nf_overlays.dart';
import '../../../widgets/nf_press.dart';
import '../../account/account_widgets.dart';
import '../../admin/admin_format.dart';
import '../../admin/admin_libraries.dart';
import '../../admin/admin_widgets.dart';
import '../../admin/folder_picker.dart';
import '../library_setup.dart';
import '../setup_guide.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

typedef _Kind = ({
  GLibraryKind kind,
  String label,
  String name,
  String hint,
  IconData icon,
});

const List<_Kind> _kinds = [
  (
    kind: GLibraryKind.MOVIES,
    label: 'Films',
    name: 'Films',
    hint: 'One folder or file each',
    icon: PhosphorIconsRegular.filmStrip,
  ),
  (
    kind: GLibraryKind.SHOWS,
    label: 'TV shows',
    name: 'TV Shows',
    hint: 'Series, sorted into seasons',
    icon: PhosphorIconsRegular.television,
  ),
  (
    kind: GLibraryKind.MUSIC,
    label: 'Music',
    name: 'Music',
    hint: 'Artists, albums and tracks',
    icon: PhosphorIconsRegular.musicNotes,
  ),
  (
    kind: GLibraryKind.BOOKS,
    label: 'Books',
    name: 'Books',
    hint: 'EPUB, PDF and comics',
    icon: PhosphorIconsRegular.book,
  ),
  (
    kind: GLibraryKind.AUDIOBOOKS,
    label: 'Audiobooks',
    name: 'Audiobooks',
    hint: 'One folder per book',
    icon: PhosphorIconsRegular.bookOpen,
  ),
  (
    kind: GLibraryKind.MIXED,
    label: 'A bit of everything',
    name: 'Media',
    hint: 'NoFlex sorts out each title',
    icon: PhosphorIconsRegular.stack,
  ),
];

const _schedules = [
  NfOption(GScanSchedule.DISABLED, 'Never — watching is enough'),
  NfOption(GScanSchedule.HOURLY, 'Every hour'),
  NfOption(GScanSchedule.DAILY, 'Daily'),
  NfOption(GScanSchedule.WEEKLY, 'Weekly'),
];

enum _Stage { list, kind, folders, name }

const _headings = {
  _Stage.list: (
    eyebrow: 'Bring it in',
    title: 'Your libraries',
    lead:
        'A library is a set of folders holding one kind of media. Add one for '
        'each kind you keep; films and shows usually live apart. Scanning '
        'starts at once and carries on while you finish setting up.',
  ),
  _Stage.kind: (
    eyebrow: 'New library',
    title: 'What’s in it?',
    lead:
        'Pick the closest fit. It decides how titles are matched and how '
        'they’re laid out.',
  ),
  _Stage.folders: (
    eyebrow: 'New library',
    title: 'Where is it on the server?',
    lead:
        'Browse the server’s folders (not this device’s) and add each one '
        'that holds this media.',
  ),
  _Stage.name: (
    eyebrow: 'New library',
    title: 'What should it be called?',
    lead: 'This is what everyone sees in the navigation.',
  ),
};

/// Adding libraries: what one holds, where it lives, what it's called. Each
/// starts scanning as soon as it's added. Photos kept by people are set up on
/// a later step, not here.
class LibrariesStep extends StatefulWidget {
  const LibrariesStep(this.guide, {super.key});
  final StepContext guide;

  @override
  State<LibrariesStep> createState() => _LibrariesStepState();
}

class _LibrariesStepState extends State<LibrariesStep> {
  final _setup = getIt<LibrarySetup>();
  // Straight into adding one when there's nothing yet.
  late final _stage = signal(
    getIt<SessionService>().libraries.value.isEmpty ? _Stage.kind : _Stage.list,
  );
  final _kind = signal<_Kind?>(null);
  final _folders = signal<List<String>>(const []);
  final _name = TextEditingController();
  final _named = signal(false);
  final _languages = TextEditingController();
  final _watch = signal(true);
  final _schedule = signal(GScanSchedule.DAILY);
  late final void Function() _stopNav;

  @override
  void initState() {
    super.initState();
    final setNav = widget.guide.setNav;
    _stopNav = effect(() {
      final any = _libraries.value.isNotEmpty;
      setNav(switch (_stage.value) {
        // Skipping stays open throughout: nobody should need media at hand to
        // get past this.
        _Stage.list => NavSpec(
          label: any ? 'Continue' : 'Continue without media',
          skip: false,
        ),
        _Stage.kind => const NavSpec(
          label: 'Choose what it holds',
          disabled: true,
        ),
        _Stage.folders => NavSpec(
          disabled: _folders.value.isEmpty,
          action: _toName,
        ),
        _Stage.name => NavSpec(
          label: 'Add and scan',
          disabled: !_named.value,
          action: _create,
        ),
      });
    });
  }

  @override
  void dispose() {
    _stopNav();
    _name.dispose();
    _languages.dispose();
    super.dispose();
  }

  late final _libraries = computed<List<AdminLibrary>>(() {
    final List<AdminLibrary> all =
        widget.guide.admin.admin.data.value?.libraries.toList() ?? const [];
    return [
      for (final library in all)
        if (library.kind != GLibraryKind.PHOTOS) library,
    ];
  });

  Future<bool> _toName() async {
    _stage.value = _Stage.name;
    return true;
  }

  void _begin() {
    _name.clear();
    _languages.clear();
    batch(() {
      _kind.value = null;
      _folders.value = const [];
      _named.value = false;
      _watch.value = true;
      _schedule.value = GScanSchedule.DAILY;
      _stage.value = _Stage.kind;
    });
  }

  void _choose(_Kind kind) {
    final previous = _kind.value;
    final typed = _name.text.trim();
    // A name still the default follows the kind; one typed stays.
    if (typed.isEmpty || typed == previous?.name) _name.text = kind.name;
    batch(() {
      _kind.value = kind;
      _named.value = _name.text.trim().isNotEmpty;
      _stage.value = _Stage.folders;
    });
  }

  Future<bool> _create() async {
    final kind = _kind.value;
    if (kind == null) return true;
    final library = await _setup.create(
      name: _name.text.trim(),
      kind: kind.kind,
      paths: _folders.value,
      languages: splitList(_languages.text),
      watching: _watch.value,
      schedule: _schedule.value,
    );
    if (library != null && mounted) {
      widget.guide.admin.admin.refetch();
      _stage.value = _Stage.list;
    }
    return true;
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final stage = _stage.value;
      final heading = _headings[stage]!;
      return StepPage(
        eyebrow: heading.eyebrow,
        title: heading.title,
        lead: heading.lead,
        // A new key per stage, so each rolls in as a step does.
        key: ValueKey(stage),
        children: switch (stage) {
          _Stage.list => _list(),
          _Stage.kind => _kindStage(),
          _Stage.folders => _foldersStage(),
          _Stage.name => _nameStage(),
        },
      );
    },
  );

  List<Widget> _list() {
    final libraries = _libraries.value;
    final scans = _setup.scans.value;
    return [
      if (libraries.isNotEmpty) ...[
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 8,
          children: [
            for (final (index, library) in libraries.indexed)
              FadeUp(
                delay: NfMotion.staggerStep * index,
                child: _LibraryRow(library: library, scan: scans[library.id]),
              ),
          ],
        ),
        Align(
          alignment: Alignment.centerLeft,
          child: NfButton(
            label: 'Add another library',
            icon: const Icon(PhosphorIconsRegular.plus),
            onPressed: _begin,
          ),
        ),
      ] else
        Container(
          padding: const EdgeInsets.all(22),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(NfRadii.l),
            border: Border.all(color: NfColors.lineStrong),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            spacing: 12,
            children: [
              const SIcon(PhosphorIconsRegular.folderOpen),
              Text(
                'No libraries yet. You can add them now, or later from '
                'Administration → Libraries.',
                style: NfType.bodyMuted,
              ),
              NfButton(
                label: 'Add a library',
                style: NfButtonStyle.primary,
                icon: const Icon(PhosphorIconsRegular.plus),
                onPressed: _begin,
              ),
            ],
          ),
        ),
      Learn(
        title: 'How to lay out your folders',
        figure: Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
          decoration: BoxDecoration(
            color: NfColors.bg,
            borderRadius: BorderRadius.circular(NfRadii.m),
          ),
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Text.rich(
              TextSpan(
                style: NfType.mono.copyWith(color: NfColors.text3, height: 1.6),
                children: const [
                  TextSpan(
                    text: 'Films/\n',
                    style: TextStyle(color: NfColors.accent),
                  ),
                  TextSpan(
                    text: '  Dune (2021)/Dune (2021).mkv\n  Heat (1995).mkv\n',
                  ),
                  TextSpan(
                    text: 'TV Shows/\n',
                    style: TextStyle(color: NfColors.accent),
                  ),
                  TextSpan(text: '  Andor/Season 01/Andor - S01E01.mkv\n'),
                  TextSpan(
                    text: 'Music/\n',
                    style: TextStyle(color: NfColors.accent),
                  ),
                  TextSpan(text: '  Artist/Album (Year)/01 - Track.flac'),
                ],
              ),
            ),
          ),
        ),
        children: const [
          LearnText(
            'NoFlex works with folders as most people already keep them. A '
            'film named with its year, and episodes named with their season '
            'and number, match almost every time.',
          ),
          LearnText(
            'A library **watches its folders**, so new files appear within '
            'moments. A **full rescan** on a schedule catches what watching '
            'can miss, like changes on a network share.',
          ),
          LearnText(
            'Editions and versions are understood: **“Blade Runner (1982) - '
            'Final Cut.mkv”** becomes an edition of one film, and a 4K and a '
            '1080p copy become versions of it, not two titles.',
          ),
        ],
      ),
    ];
  }

  List<Widget> _kindStage() => [
    SGrid(
      minWidth: 170,
      gap: 10,
      stagger: true,
      children: [
        for (final kind in _kinds)
          _KindTile(
            kind: kind,
            selected: _kind.value?.kind == kind.kind,
            onTap: () => _choose(kind),
          ),
      ],
    ),
    const SSub(
      'Photos people keep for themselves are set up a couple of steps from now.',
    ),
    if (_libraries.value.isNotEmpty)
      Align(
        alignment: Alignment.centerLeft,
        child: NfButton(
          label: 'Back to your libraries',
          style: NfButtonStyle.ghost,
          icon: const Icon(PhosphorIconsRegular.arrowLeft),
          onPressed: () => _stage.value = _Stage.list,
        ),
      ),
  ];

  List<Widget> _foldersStage() {
    final folders = _folders.value;
    return [
      FolderBrowser(
        from: folders.lastOrNull,
        chosen: folders,
        onChoose: (path) {
          if (!folders.contains(path)) _folders.value = [...folders, path];
        },
      ),
      if (folders.isNotEmpty)
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 4,
          children: [
            for (final path in folders)
              FadeUp(
                key: ValueKey(path),
                child: _ChosenFolder(
                  path: path,
                  onRemove: () => _folders.value = [
                    for (final other in folders)
                      if (other != path) other,
                  ],
                ),
              ),
          ],
        ),
      Align(
        alignment: Alignment.centerLeft,
        child: NfButton(
          label: '${_kind.value?.label ?? 'Kind'}: choose again',
          style: NfButtonStyle.ghost,
          icon: const Icon(PhosphorIconsRegular.arrowLeft),
          onPressed: () => _stage.value = _Stage.kind,
        ),
      ),
    ];
  }

  List<Widget> _nameStage() {
    final kind = _kind.value;
    final folders = _folders.value;
    return [
      NfField(
        controller: _name,
        label: 'Name',
        hint: kind?.name,
        autofocus: true,
        textCapitalization: TextCapitalization.words,
        onChanged: (value) => _named.value = value.trim().isNotEmpty,
      ),
      Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 12,
        children: [
          _Recap('Holds', [
            Text(kind?.label ?? '', style: nfText(14.5, weight: 550)),
          ]),
          _Recap(folders.length == 1 ? 'Folder' : 'Folders', [
            for (final path in folders)
              Text(path, style: NfType.mono.copyWith(color: NfColors.text2)),
          ]),
        ],
      ),
      Learn(
        title: 'Scanning and languages',
        icon: PhosphorIconsRegular.slidersHorizontal,
        openIcon: PhosphorIconsFill.slidersHorizontal,
        controls: true,
        children: [
          AccountToggle(
            title: 'Watch the folders',
            detail: 'Pick up new and changed files as they happen.',
            value: _watch.value,
            onChanged: (value) => _watch.value = value,
          ),
          Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              AdminSelect<GScanSchedule>(
                label: 'Full rescans',
                options: _schedules,
                value: _schedule.value,
                onChanged: (value) => _schedule.value = value,
              ),
              const FieldNote(
                'A safety net for changes watching can miss, like network shares.',
              ),
            ],
          ),
          Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              NfField(
                controller: _languages,
                label: 'Preferred languages',
                hint: 'en, ja',
                autocorrect: false,
              ),
              const FieldNote(
                'For titles and synopses, most preferred first. Empty uses '
                'each source’s default.',
              ),
            ],
          ),
        ],
      ),
      Align(
        alignment: Alignment.centerLeft,
        child: NfButton(
          label: 'Back to folders',
          style: NfButtonStyle.ghost,
          icon: const Icon(PhosphorIconsRegular.arrowLeft),
          onPressed: () => _stage.value = _Stage.folders,
        ),
      ),
    ];
  }
}

class _Recap extends StatelessWidget {
  const _Recap(this.label, this.values);
  final String label;
  final List<Widget> values;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: 4,
    children: [
      Text(label.toUpperCase(), style: NfType.eyebrow),
      ...values,
    ],
  );
}

class _LibraryRow extends StatelessWidget {
  const _LibraryRow({required this.library, required this.scan});
  final AdminLibrary library;
  final GScanStatusFields? scan;

  @override
  Widget build(BuildContext context) {
    final kind = _kinds.where((kind) => kind.kind == library.kind).firstOrNull;
    final scan = this.scan;
    final (SStatusTone tone, String text) = switch (scan?.state) {
      null => (SStatusTone.plain, 'Checking…'),
      GScanState.RUNNING => (SStatusTone.busy, 'Scanning…'),
      GScanState.FAILED => (SStatusTone.bad, scan?.error ?? 'The scan failed'),
      GScanState.COMPLETED when (scan?.summary?.added ?? 0) > 0 => (
        SStatusTone.ok,
        '${plural(scan!.summary!.added, 'title')} found',
      ),
      GScanState.COMPLETED => (
        SStatusTone.warn,
        'Nothing found yet: check the folders hold media',
      ),
      _ => (SStatusTone.plain, 'Up to date'),
    };
    final status = AnimatedSwitcher(
      duration: NfMotion.base,
      child: SStatus(
        text,
        key: ValueKey(text),
        tone: tone,
        icon: tone == SStatusTone.plain ? PhosphorIconsRegular.clock : null,
      ),
    );
    final paths = library.paths.length == 1
        ? library.paths.first
        : '${library.paths.length} folders';
    return SCard(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
      child: LayoutBuilder(
        builder: (context, constraints) {
          final narrow = constraints.maxWidth < 520;
          final head = Row(
            children: [
              SIcon(
                kind?.icon ?? PhosphorIconsRegular.books,
                tone: switch (tone) {
                  SStatusTone.busy => SIconTone.on,
                  SStatusTone.ok => SIconTone.ok,
                  _ => SIconTone.plain,
                },
              ),
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(library.name, style: nfText(15, weight: 600)),
                    Text(
                      paths,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: NfType.mono.copyWith(color: NfColors.text3),
                    ),
                  ],
                ),
              ),
              if (!narrow) ...[
                const SizedBox(width: 12),
                ConstrainedBox(
                  constraints: BoxConstraints(
                    maxWidth: constraints.maxWidth * 0.45,
                  ),
                  child: status,
                ),
              ],
            ],
          );
          if (!narrow) return head;
          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              head,
              Padding(
                padding: const EdgeInsets.only(left: 54, top: 8),
                child: status,
              ),
            ],
          );
        },
      ),
    );
  }
}

class _KindTile extends StatefulWidget {
  const _KindTile({
    required this.kind,
    required this.selected,
    required this.onTap,
  });

  final _Kind kind;
  final bool selected;
  final VoidCallback onTap;

  @override
  State<_KindTile> createState() => _KindTileState();
}

class _KindTileState extends State<_KindTile> {
  final _hover = signal(false);

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    return SignalBuilder(
      builder: (context) => AnimatedSlide(
        offset: Offset(0, _hover.value ? -0.025 : 0),
        duration: still ? Duration.zero : NfMotion.pressUp,
        curve: NfMotion.spring,
        child: NfPressable(
          builder: (context, onPress) => Material(
            color: _hover.value ? NfColors.surface2 : NfColors.surface,
            clipBehavior: Clip.antiAlias,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(NfRadii.l),
              side: BorderSide(
                color: widget.selected
                    ? NfColors.accent
                    : _hover.value
                    ? NfColors.lineStrong
                    : NfColors.line,
              ),
            ),
            child: InkWell(
              onTap: widget.onTap,
              onHover: (value) => _hover.value = value,
              onHighlightChanged: onPress,
              child: Padding(
                padding: const EdgeInsets.all(18),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    SIcon(widget.kind.icon, tone: SIconTone.on, size: 44),
                    const SizedBox(height: 14),
                    Text(widget.kind.label, style: nfText(15.5, weight: 650)),
                    const SizedBox(height: 4),
                    Text(widget.kind.hint, style: NfType.caption),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _ChosenFolder extends StatelessWidget {
  const _ChosenFolder({required this.path, required this.onRemove});
  final String path;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.fromLTRB(12, 2, 2, 2),
    decoration: BoxDecoration(
      color: NfColors.accentSoft,
      borderRadius: BorderRadius.circular(NfRadii.s),
    ),
    child: Row(
      children: [
        const Icon(PhosphorIconsFill.folder, size: 15, color: NfColors.accent),
        const SizedBox(width: 8),
        Expanded(
          child: Text(path, style: NfType.mono.copyWith(color: NfColors.text)),
        ),
        NfIconButton(
          icon: PhosphorIconsRegular.x,
          label: 'Remove ${folderName(path)}',
          size: 34,
          iconSize: 14,
          onPressed: onRemove,
        ),
      ],
    ),
  );
}
