// SPDX-License-Identifier: AGPL-3.0-only
//
// The music playing, docked above the navigation (the phone bar, or under
// the content beside the rail and sidebar), never the floating video card:
// art, title and artist, play or pause, next, and a hairline of progress
// along its top edge. A tap or a swipe up opens Now playing.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../music_service.dart';
import 'music_widgets.dart';
import 'now_playing.dart';

class MusicBar extends SignalWidget {
  const MusicBar({super.key});

  @override
  Widget build(BuildContext context) {
    final music = getIt<MusicService>();
    final track = music.currentTrack.value;
    if (!music.active.value || track == null) return const SizedBox.shrink();
    final length = music.duration.value;
    final fraction = length > 0
        ? (music.position.value / length).clamp(0.0, 1.0)
        : 0.0;
    final playing = music.playing.value;
    final compact = MediaQuery.sizeOf(context).width < 560;
    return Semantics(
      container: true,
      label: 'Now playing: ${track.title}',
      child: GestureDetector(
        onVerticalDragEnd: (details) {
          if ((details.primaryVelocity ?? 0) < -200) openNowPlaying();
        },
        child: Container(
          margin: const EdgeInsets.fromLTRB(8, 0, 8, 8),
          decoration: BoxDecoration(
            color: const Color(0xF0080A0C),
            borderRadius: BorderRadius.circular(NfRadii.l),
            border: Border.all(color: NfColors.lineStrong),
          ),
          clipBehavior: Clip.antiAlias,
          child: Material(
            type: MaterialType.transparency,
            child: InkWell(
              onTap: openNowPlaying,
              child: Stack(
                children: [
                  Padding(
                    padding: const EdgeInsets.fromLTRB(8, 8, 4, 8),
                    child: Row(
                      children: [
                        AnimatedSwitcher(
                          duration: NfMotion.base,
                          child: MusicArt(
                            key: ValueKey(track.id),
                            work: track.work,
                            size: 46,
                            radius: NfRadii.xs,
                          ),
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: AnimatedSwitcher(
                            duration: NfMotion.base,
                            layoutBuilder: (current, previous) => Stack(
                              alignment: Alignment.centerLeft,
                              children: [...previous, ?current],
                            ),
                            child: Column(
                              key: ValueKey(track.id),
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  track.title,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: nfText(14.5, weight: 600),
                                ),
                                Text(
                                  track.artistCredit,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: NfType.caption,
                                ),
                              ],
                            ),
                          ),
                        ),
                        if (!compact)
                          NfIconButton(
                            icon: PhosphorIconsFill.skipBack,
                            iconSize: 18,
                            label: 'Previous',
                            onPressed: () => unawaited(music.previous()),
                          ),
                        music.buffering.value && !playing
                            ? const SizedBox.square(
                                dimension: 44,
                                child: Padding(
                                  padding: EdgeInsets.all(13),
                                  child: CircularProgressIndicator(
                                    strokeWidth: 2,
                                  ),
                                ),
                              )
                            : NfIconButton(
                                icon: playing
                                    ? PhosphorIconsFill.pause
                                    : PhosphorIconsFill.play,
                                label: playing ? 'Pause' : 'Play',
                                onPressed: () => unawaited(music.toggle()),
                              ),
                        NfIconButton(
                          icon: PhosphorIconsFill.skipForward,
                          iconSize: 18,
                          label: 'Next',
                          onPressed: () => unawaited(music.next()),
                        ),
                        if (!compact)
                          NfIconButton(
                            icon: PhosphorIconsRegular.x,
                            iconSize: 18,
                            label: 'Stop and close',
                            color: NfColors.text2,
                            onPressed: () => unawaited(music.close()),
                          ),
                      ],
                    ),
                  ),
                  // The hairline of progress along the top edge.
                  Positioned(
                    left: 0,
                    right: 0,
                    top: 0,
                    child: Align(
                      alignment: Alignment.centerLeft,
                      child: FractionallySizedBox(
                        widthFactor: fraction,
                        child: Container(height: 2, color: NfColors.accent),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
