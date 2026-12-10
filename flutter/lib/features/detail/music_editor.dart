// SPDX-License-Identifier: AGPL-3.0-only
//
// The manage sheet's music editor: an album's release (type, artist, label,
// catalogue number) and a track's performers, as the web's manage sheet
// edits them. Saving locks what changed, so rescans keep it.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/music_edit_details.data.gql.dart';
import '../../graphql/queries/__generated__/music_edit_details.req.gql.dart';
import '../../graphql/queries/__generated__/set_track_artists.req.gql.dart';
import '../../graphql/queries/__generated__/update_music_album.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';

/// The fields the music editor locks beside its own fields.
const musicLocks = {
  GWorkField.ALBUM_TYPE,
  GWorkField.LABEL,
  GWorkField.CATALOG_NUMBER,
  GWorkField.ALBUM_ARTIST,
  GWorkField.ARTISTS,
};

const _releaseTypes = {
  GAlbumType.ALBUM: 'Album',
  GAlbumType.EP: 'EP',
  GAlbumType.SINGLE: 'Single',
  GAlbumType.LIVE: 'Live',
  GAlbumType.COMPILATION: 'Compilation',
  GAlbumType.SOUNDTRACK: 'Soundtrack',
  GAlbumType.REMIX: 'Remix',
  GAlbumType.OTHER: 'Other',
};

class MusicEditor extends StatefulWidget {
  const MusicEditor({
    super.key,
    required this.workId,
    required this.lock,
    required this.onSaved,
  });

  final String workId;

  /// The lock toggle for a field, as the sheet draws its own.
  final Widget Function(GWorkField field, String label) lock;
  final VoidCallback onSaved;

  @override
  State<MusicEditor> createState() => _MusicEditorState();
}

class _Performer {
  _Performer(String name, GCreditRole role)
    : name = TextEditingController(text: name),
      role = signal(role);
  final TextEditingController name;
  final Signal<GCreditRole> role;
}

class _MusicEditorState extends State<MusicEditor> {
  final _work = signal<GMusicEditDetailsData_work?>(null);
  final _type = signal(GAlbumType.ALBUM);
  final _artist = TextEditingController();
  final _label = TextEditingController();
  final _catalog = TextEditingController();
  final _performers = signal(<_Performer>[]);
  final _busy = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    for (final field in [_artist, _label, _catalog]) {
      field.dispose();
    }
    for (final performer in _performers.value) {
      performer.name.dispose();
    }
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GMusicEditDetailsReq((b) => b.vars.id = widget.workId),
      );
      final work = data.work;
      if (!mounted || work == null) return;
      if (work.musicAlbum case final album?) {
        _artist.text = album.artistCredit;
        _label.text = album.label ?? '';
        _catalog.text = album.catalogNumber ?? '';
      }
      final old = _performers.value;
      batch(() {
        _work.value = work;
        if (work.musicAlbum case final album?) _type.value = album.albumType;
        _performers.value = [
          for (final credit in [...?work.musicTrack?.artists])
            _Performer(credit.artist.title, credit.role),
        ];
      });
      for (final performer in old) {
        performer.name.dispose();
      }
    } on Exception {
      // The rest of the sheet works without it.
    }
  }

  Future<void> _saveRelease() async {
    final was = _work.value?.musicAlbum;
    if (was == null) return;
    String? changed(TextEditingController field, String? original) {
      final value = field.text.trim();
      return value == (original ?? '') ? null : value;
    }

    final artist = changed(_artist, was.artistCredit);
    final label = changed(_label, was.label);
    final catalog = changed(_catalog, was.catalogNumber);
    final type = _type.value == was.albumType ? null : _type.value;
    if (type == null &&
        (artist == null || artist.isEmpty) &&
        label == null &&
        catalog == null) {
      return;
    }
    _busy.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GUpdateMusicAlbumReq(
          (b) => b.vars
            ..id = widget.workId
            ..fields.albumType = type
            ..fields.albumArtist = artist == null || artist.isEmpty
                ? null
                : artist
            ..fields.label = label
            ..fields.catalogNumber = catalog,
        ),
      ),
      success: 'Saved. Edited fields are now locked.',
    );
    if (!mounted) return;
    _busy.value = false;
    if (data != null) {
      widget.onSaved();
      unawaited(_load());
    }
  }

  Future<void> _savePerformers() async {
    final artists = [
      for (final performer in _performers.value)
        if (performer.name.text.trim() case final name when name.isNotEmpty)
          GTrackArtistInput(
            (b) => b
              ..name = name
              ..role = performer.role.value,
          ),
    ];
    if (artists.isEmpty) {
      getIt<ToastService>().show(
        'A track needs someone performing it',
        kind: ToastKind.error,
      );
      return;
    }
    _busy.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetTrackArtistsReq(
          (b) => b.vars
            ..id = widget.workId
            ..artists = ListBuilder(artists),
        ),
      ),
      success: 'Saved. The credits are now locked.',
    );
    if (!mounted) return;
    _busy.value = false;
    if (data != null) {
      widget.onSaved();
      unawaited(_load());
    }
  }

  Future<void> _pickType() async {
    final picked = await pickOption<GAlbumType>(
      title: 'Release type',
      selected: _type.value,
      options: [
        for (final entry in _releaseTypes.entries)
          NfOption(entry.key, entry.value),
      ],
    );
    if (picked != null && mounted) _type.value = picked;
  }

  Future<void> _pickRole(_Performer performer) async {
    final picked = await pickOption<GCreditRole>(
      title: 'Credited as',
      selected: performer.role.value,
      options: const [
        NfOption(GCreditRole.MAIN, 'Main'),
        NfOption(GCreditRole.FEATURED, 'Featured'),
      ],
    );
    if (picked != null && mounted) performer.role.value = picked;
  }

  Widget _heading(IconData icon, String title) => Padding(
    padding: const EdgeInsets.only(top: 20, bottom: 12),
    child: Row(
      children: [
        Icon(icon, size: 16, color: NfColors.text3),
        const SizedBox(width: 9),
        Text(title, style: nfText(15, weight: 650)),
      ],
    ),
  );

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final work = _work.value;
      if (work == null) return const SizedBox.shrink();
      if (work.musicAlbum != null) return _release();
      if (work.musicTrack != null) return _credits();
      return const SizedBox.shrink();
    },
  );

  Widget _release() => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _heading(PhosphorIconsRegular.vinylRecord, 'Release'),
      Text(
        'What the files’ tags say of the album. Saving locks what you '
        'changed, so rescans leave it alone.',
        style: NfType.small,
      ),
      const SizedBox(height: 10),
      Row(
        children: [
          Expanded(child: Text('Release type', style: NfType.small)),
          widget.lock(GWorkField.ALBUM_TYPE, 'release type'),
        ],
      ),
      const SizedBox(height: 6),
      Align(
        alignment: Alignment.centerLeft,
        child: NfButton(
          label: _releaseTypes[_type.value] ?? _type.value.name,
          size: NfButtonSize.small,
          icon: const Icon(PhosphorIconsRegular.caretDown),
          onPressed: () => unawaited(_pickType()),
        ),
      ),
      const SizedBox(height: 12),
      NfField(
        controller: _artist,
        label: 'Album artist',
        labelTrailing: widget.lock(GWorkField.ALBUM_ARTIST, 'album artist'),
      ),
      const SizedBox(height: 12),
      NfField(
        controller: _label,
        label: 'Label',
        labelTrailing: widget.lock(GWorkField.LABEL, 'label'),
      ),
      const SizedBox(height: 12),
      NfField(
        controller: _catalog,
        label: 'Catalogue number',
        labelTrailing: widget.lock(
          GWorkField.CATALOG_NUMBER,
          'catalogue number',
        ),
      ),
      const SizedBox(height: 12),
      Align(
        alignment: Alignment.centerRight,
        child: NfButton(
          label: 'Save release',
          style: NfButtonStyle.primary,
          size: NfButtonSize.small,
          busy: _busy.value,
          onPressed: () => unawaited(_saveRelease()),
        ),
      ),
    ],
  );

  Widget _credits() => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _heading(PhosphorIconsRegular.microphoneStage, 'Artists'),
      Row(
        children: [
          Expanded(
            child: Text(
              'Who performs it, in credit order. Saving locks the credits, '
              'so rescans leave them alone.',
              style: NfType.small,
            ),
          ),
          widget.lock(GWorkField.ARTISTS, 'artists'),
        ],
      ),
      const SizedBox(height: 10),
      for (final performer in _performers.value)
        Padding(
          padding: const EdgeInsets.only(bottom: 8),
          child: Row(
            children: [
              Expanded(child: NfField(controller: performer.name)),
              const SizedBox(width: 8),
              NfButton(
                label: performer.role.value == GCreditRole.FEATURED
                    ? 'Featured'
                    : 'Main',
                size: NfButtonSize.small,
                style: NfButtonStyle.ghost,
                onPressed: () => unawaited(_pickRole(performer)),
              ),
              NfIconButton(
                icon: PhosphorIconsRegular.x,
                label: 'Remove ${performer.name.text}',
                onPressed: () {
                  _performers.value = [
                    for (final other in _performers.value)
                      if (other != performer) other,
                  ];
                  performer.name.dispose();
                },
              ),
            ],
          ),
        ),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        alignment: WrapAlignment.end,
        children: [
          NfButton(
            label: 'Add',
            size: NfButtonSize.small,
            style: NfButtonStyle.ghost,
            icon: const Icon(PhosphorIconsRegular.plus),
            onPressed: () => _performers.value = [
              ..._performers.value,
              _Performer(
                '',
                _performers.value.isEmpty
                    ? GCreditRole.MAIN
                    : GCreditRole.FEATURED,
              ),
            ],
          ),
          NfButton(
            label: 'Save',
            style: NfButtonStyle.primary,
            size: NfButtonSize.small,
            busy: _busy.value,
            onPressed: () => unawaited(_savePerformers()),
          ),
        ],
      ),
    ],
  );
}
