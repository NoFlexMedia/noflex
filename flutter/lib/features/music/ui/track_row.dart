// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../theme.dart';
import '../../../utils/format.dart';
import '../../../widgets/nf_button.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_menu.dart';
import 'music_widgets.dart';

/// How much of a hidden track's art shows, in its row and the queue's.
const hiddenArtOpacity = 0.5;

/// The glyph before a hidden track's length ("Don't play this"), in the
/// track row and the queue row alike.
class HiddenMark extends StatelessWidget {
  const HiddenMark({super.key});

  @override
  Widget build(BuildContext context) => const Padding(
    padding: EdgeInsets.only(left: 8),
    child: Tooltip(
      message: 'Hidden from autoplay',
      child: Icon(
        PhosphorIconsRegular.eyeSlash,
        size: 15,
        color: NfColors.text3,
        semanticLabel: 'Hidden from autoplay',
      ),
    ),
  );
}

/// One track in a list: its number (or the playing glyph), title, the
/// artists beyond the album's own in the secondary tone, and its length.
/// A track the listener hid is dimmed, with [HiddenMark] before its length.
class TrackRow extends StatelessWidget {
  const TrackRow({
    super.key,
    required this.track,
    required this.onTap,
    this.albumArtist,
    this.showArt = false,
    this.leading,
  });

  final MusicTrack track;
  final VoidCallback onTap;

  /// The album's credit: a track credited the same shows no artist line.
  final String? albumArtist;

  /// Art in place of the number, for lists of tracks from many albums.
  final bool showArt;
  final String? leading;

  @override
  Widget build(BuildContext context) {
    final credit = track.artistCredit;
    final featured = credit.isNotEmpty && credit != albumArtist ? credit : null;
    return SignalBuilder(
      builder: (context) {
        final music = getIt<MusicService>();
        final here = music.currentTrack.value?.id == track.id;
        final playing = here && music.playing.value;
        final hidden = trackHidden(track);
        return GestureDetector(
          onSecondaryTap: () =>
              unawaited(openMusicMenu(track.work, track: track)),
          child: InkWell(
            onTap: onTap,
            onLongPress: () =>
                unawaited(openMusicMenu(track.work, track: track)),
            borderRadius: BorderRadius.circular(NfRadii.s),
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: 6, horizontal: 4),
              child: Row(
                children: [
                  SizedBox(
                    width: showArt ? 44 : 30,
                    child: showArt
                        ? Stack(
                            alignment: Alignment.center,
                            children: [
                              Opacity(
                                opacity: hidden ? hiddenArtOpacity : 1,
                                child: MusicArt(
                                  work: track.work,
                                  size: 44,
                                  radius: NfRadii.xs,
                                ),
                              ),
                              if (here)
                                Container(
                                  width: 44,
                                  height: 44,
                                  decoration: BoxDecoration(
                                    color: NfColors.bgOverlay,
                                    borderRadius: BorderRadius.circular(
                                      NfRadii.xs,
                                    ),
                                  ),
                                  alignment: Alignment.center,
                                  child: PlayingGlyph(playing: playing),
                                ),
                            ],
                          )
                        : Center(
                            child: here
                                ? PlayingGlyph(playing: playing)
                                : Text(
                                    leading ?? '${track.number ?? ''}',
                                    style: nfText(
                                      13.5,
                                      color: NfColors.text3,
                                      features: NfType.tabular,
                                    ),
                                  ),
                          ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          track.title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: nfText(
                            14.5,
                            weight: 550,
                            color: here
                                ? NfColors.accent
                                : hidden
                                ? NfColors.text3
                                : NfColors.text,
                          ),
                        ),
                        if (featured != null)
                          Text(
                            featured,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: NfType.caption,
                          ),
                      ],
                    ),
                  ),
                  if (hidden) const HiddenMark(),
                  if (track.durationMs > 0)
                    Padding(
                      padding: const EdgeInsets.only(left: 8),
                      child: Text(
                        timecode(track.durationMs),
                        style: nfText(
                          13,
                          color: NfColors.text3,
                          features: NfType.tabular,
                        ),
                      ),
                    ),
                  NfIconButton(
                    icon: PhosphorIconsRegular.dotsThree,
                    label: 'More for ${track.title}',
                    color: NfColors.text2,
                    size: 36,
                    iconSize: 18,
                    onPressed: () =>
                        unawaited(openMusicMenu(track.work, track: track)),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}
