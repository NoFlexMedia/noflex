// SPDX-License-Identifier: AGPL-3.0-only
//
// Now playing: the art large over its blurred, tinted copy; title, artist,
// album and the listener's stars; the scrubber; shuffle, previous, play, next
// and repeat; then Lyrics, Queue, Similar, Sleep, Devices and Hide (Don't
// play this), and the line
// saying what's really playing. Wide windows put lyrics, the queue or similar
// tracks in a pane beside the art; narrow ones show them in its place. Changing tracks crossfades the art and words for a sweet fade
// and simply swaps them at a gapless join.

import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../services/device_identity.dart';
import '../../../services/nav_service.dart';
import '../../../services/watch_state.dart';
import '../../../theme.dart';
import '../../../utils/device_icon.dart';
import '../../../utils/format.dart';
import '../../books/listening.dart';
import '../../../utils/images.dart';
import '../../../widgets/ambient_glow.dart';
import '../../../widgets/heart_button.dart';
import '../../../widgets/artwork.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_overlays.dart';
import '../../connect/connect_service.dart';
import '../album_covers.dart';
import '../music_format.dart';
import '../music_models.dart';
import '../music_service.dart';
import '../music_sleep.dart';
import '../offline/music_offline.dart';
import '../waveform.dart';
import 'lyrics_view.dart';
import 'music_keys.dart';
import 'music_menu.dart';
import 'music_motion.dart';
import 'music_widgets.dart';
import 'queue_view.dart';
import 'similar_tracks.dart';
import 'waveform_bar.dart';

enum _Pane { lyrics, queue, similar }

/// Wider than this, lyrics or the queue sit beside the art.
const _sideBySide = 900.0;

void openNowPlaying() => unawaited(
  getIt<NavService>().pushFullWindow<void>(const NowPlayingScreen()),
);

/// What the output line says now.
String currentOutputLine(MusicService music) {
  final ready = music.prepared.value;
  final delivery = ready?.delivery;
  if (delivery == null) return '';
  final output = music.output.value;
  final prefs = music.settings.prefs.value;
  final untouched =
      prefs.output.bitPerfect &&
      (output?.untouched ?? false) &&
      music.volume.value >= 1;
  return outputLine(
    codec: delivery.codec.name,
    transcoded: delivery.route == GAudioRoute.TRANSCODE,
    sourceCodec: delivery.source.codec,
    sampleRate: delivery.sampleRate,
    bitDepth: delivery.bitDepth,
    bitrateBps: delivery.bitrateBps,
    bitPerfect: untouched,
    fading: music.fading.value,
    gainDb: music.gainDb.value,
  );
}

class NowPlayingScreen extends StatefulWidget {
  const NowPlayingScreen({super.key});

  @override
  State<NowPlayingScreen> createState() => _NowPlayingScreenState();
}

class _NowPlayingScreenState extends State<NowPlayingScreen> {
  /// What a narrow window shows in place of the art; a wide one's side pane.
  final _pane = signal<_Pane?>(null);
  final _side = signal(_Pane.queue);
  late final void Function() _stopWatching;
  late final void Function() _stopAsking;
  String? _lyricsAsked;

  @override
  void initState() {
    super.initState();
    // Lyrics are asked for as each track starts, not only when opened: the
    // first ask of a track without its own looks online, which takes seconds.
    _stopAsking = effect(() {
      final id = getIt<MusicService>().currentTrack.value?.id;
      if (id == null || id == _lyricsAsked) return;
      _lyricsAsked = id;
      untracked(() => unawaited(askLyrics(id)));
    });
    // Nothing left to show once the music is put away.
    _stopWatching = effect(() {
      if (!getIt<MusicService>().active.value) {
        untracked(() {
          if (mounted) Navigator.of(context).maybePop();
        });
      }
    });
  }

  @override
  void dispose() {
    _stopWatching();
    _stopAsking();
    super.dispose();
  }

  void _toggle(_Pane pane, {required bool wide}) {
    if (wide) {
      _side.value = pane;
    } else {
      _pane.value = _pane.peek() == pane ? null : pane;
    }
  }

  @override
  Widget build(BuildContext context) => MusicKeys(
    nowPlaying: true,
    child: Scaffold(
      backgroundColor: NfColors.bg,
      body: SignalBuilder(
        builder: (context) {
          final music = getIt<MusicService>();
          final track = music.currentTrack.value;
          if (track == null) return const SizedBox.shrink();
          // A track's art is its album's.
          final cover = getIt<AlbumCovers>().coverOf(track.work);
          final art = pickImage(cover.images, ArtKind.poster);
          // Read here, not in the LayoutBuilder below: its builder runs at
          // layout, outside this builder's tracking.
          final pane = _pane.value;
          final side = _side.value;
          return Stack(
            fit: StackFit.expand,
            children: [
              AmbientGlow(url: art),
              // The art's own blurred copy, crossfading to the next album's,
              // under its tint washing into the dark, which keeps words legible.
              AnimatedSwitcher(
                duration: MediaQuery.disableAnimationsOf(context)
                    ? Duration.zero
                    : NfMotion.slow,
                // Both copies fill the window, as the art did on its own.
                layoutBuilder: (current, previous) => Stack(
                  fit: StackFit.expand,
                  children: [...previous, ?current],
                ),
                // Without art there's nothing to blur.
                child: art == null
                    ? const SizedBox.shrink()
                    : Opacity(
                        key: ValueKey(art),
                        opacity: 0.45,
                        child: ImageFiltered(
                          imageFilter: ui.ImageFilter.blur(
                            sigmaX: 60,
                            sigmaY: 60,
                          ),
                          child: Artwork(work: cover, radius: 0),
                        ),
                      ),
              ),
              ArtWash(url: art),
              SafeArea(
                child: LayoutBuilder(
                  builder: (context, constraints) {
                    final wide = constraints.maxWidth >= _sideBySide;
                    final player = _Player(
                      pane: wide ? null : pane,
                      onPane: (pane) => _toggle(pane, wide: wide),
                      wide: wide,
                      side: side,
                    );
                    if (!wide) return player;
                    return Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Expanded(flex: 5, child: player),
                        Expanded(
                          flex: 4,
                          child: Padding(
                            padding: const EdgeInsets.fromLTRB(0, 56, 24, 24),
                            child: _SidePane(
                              pane: side,
                              onPane: (pane) => _side.value = pane,
                            ),
                          ),
                        ),
                      ],
                    );
                  },
                ),
              ),
            ],
          );
        },
      ),
    ),
  );
}

class _SidePane extends StatelessWidget {
  const _SidePane({required this.pane, required this.onPane});
  final _Pane pane;
  final ValueChanged<_Pane> onPane;

  @override
  Widget build(BuildContext context) => DecoratedBox(
    decoration: BoxDecoration(
      color: const Color(0x66000000),
      borderRadius: BorderRadius.circular(NfRadii.l),
      border: Border.all(color: NfColors.line),
    ),
    child: ClipRRect(
      borderRadius: BorderRadius.circular(NfRadii.l),
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.all(10),
            child: Row(
              children: [
                for (final (value, label) in const [
                  (_Pane.queue, 'Queue'),
                  (_Pane.lyrics, 'Lyrics'),
                  (_Pane.similar, 'Similar'),
                ])
                  Padding(
                    padding: const EdgeInsets.only(right: 6),
                    child: NfButton(
                      label: label,
                      size: NfButtonSize.small,
                      style: pane == value
                          ? NfButtonStyle.light
                          : NfButtonStyle.ghost,
                      onPressed: () => onPane(value),
                    ),
                  ),
              ],
            ),
          ),
          Expanded(
            child: switch (pane) {
              _Pane.queue => const QueueView(),
              _Pane.lyrics => const LyricsView(),
              _Pane.similar => const SimilarTracksView(),
            },
          ),
        ],
      ),
    ),
  );
}

class _Player extends StatelessWidget {
  const _Player({
    required this.pane,
    required this.onPane,
    required this.wide,
    required this.side,
  });

  final _Pane? pane;
  final ValueChanged<_Pane> onPane;
  final bool wide;
  final _Pane side;

  @override
  Widget build(BuildContext context) {
    final music = getIt<MusicService>();
    final track = music.currentTrack.value!;
    final queue = music.queue.value;
    final fading = music.fading.value;
    final still = MediaQuery.disableAnimationsOf(context);
    // A sweet fade crossfades slowly with the sound; a skip quickly; a
    // gapless album change just swaps the words, and its art is the same.
    final gapless = !fading && queue?.source.kind == 'album';
    final swap = still || gapless
        ? Duration.zero
        : fading
        ? NfMotion.slow
        : NfMotion.base;
    final artSwap = still
        ? Duration.zero
        : fading
        ? NfMotion.slow
        : NfMotion.base;
    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(8, 4, 8, 0),
          child: Row(
            children: [
              NfIconButton(
                icon: PhosphorIconsRegular.caretDown,
                label: 'Close Now playing',
                onPressed: () => Navigator.of(context).maybePop(),
              ),
              Expanded(
                child: Column(
                  children: [
                    Text('PLAYING FROM', style: NfType.eyebrow),
                    Text(
                      queue?.title ?? '',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: nfText(13.5, weight: 600),
                    ),
                  ],
                ),
              ),
              NfIconButton(
                icon: PhosphorIconsRegular.dotsThree,
                label: 'More for ${track.title}',
                onPressed: () =>
                    unawaited(openMusicMenu(track.work, track: track)),
              ),
            ],
          ),
        ),
        Expanded(
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 28),
            child: switch (pane) {
              _Pane.lyrics => const LyricsView(),
              _Pane.queue => const QueueView(),
              _Pane.similar => const SimilarTracksView(),
              null => Center(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 520),
                  child: BreathingArt(
                    playing: music.playing,
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        borderRadius: BorderRadius.circular(NfRadii.l),
                        boxShadow: const [
                          BoxShadow(
                            color: Color(0x80000000),
                            blurRadius: 40,
                            offset: Offset(0, 18),
                          ),
                        ],
                      ),
                      child: MusicArtHero(
                        radius: NfRadii.l,
                        child: AnimatedSwitcher(
                          duration: artSwap,
                          child: MusicArt(
                            key: ValueKey(track.albumId ?? track.id),
                            work: track.work,
                            radius: NfRadii.l,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            },
          ),
        ),
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 620),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(28, 18, 28, 8),
            child: Column(
              children: [
                AnimatedSwitcher(
                  duration: swap,
                  layoutBuilder: (current, previous) => Stack(
                    alignment: Alignment.centerLeft,
                    children: [...previous, ?current],
                  ),
                  child: _Words(key: ValueKey(track.id)),
                ),
                const SizedBox(height: 14),
                const _Scrubber(),
                const SizedBox(height: 6),
                const _Transport(),
                const SizedBox(height: 14),
                // Hiding a track needs the server, so it shows only with it.
                SignalBuilder(
                  builder: (context) => Row(
                    children: [
                      for (final (value, icon, label) in const [
                        (_Pane.lyrics, PhosphorIconsRegular.quotes, 'Lyrics'),
                        (_Pane.queue, PhosphorIconsRegular.queue, 'Queue'),
                        (
                          _Pane.similar,
                          PhosphorIconsRegular.waveform,
                          'Similar',
                        ),
                      ])
                        Expanded(
                          child: _Tool(
                            icon: icon,
                            label: label,
                            on: (wide ? side : pane) == value,
                            onTap: () => onPane(value),
                          ),
                        ),
                      const Expanded(child: _SleepButton()),
                      const Expanded(child: _DevicesButton()),
                      if (getIt<MusicOffline>().online.value)
                        Expanded(child: _HideButton(track: track)),
                    ],
                  ),
                ),
                const _QueueModes(),
                const SizedBox(height: 10),
                Text(
                  currentOutputLine(music),
                  textAlign: TextAlign.center,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(12.5, color: NfColors.text2),
                ),
                const SizedBox(height: 10),
              ],
            ),
          ),
        ),
      ],
    );
  }
}

/// Title, artist (a link) and album (a link).
class _Words extends StatelessWidget {
  const _Words({super.key});

  @override
  Widget build(BuildContext context) {
    final music = getIt<MusicService>();
    final track = music.currentTrack.peek()!;
    final artist = track.leadArtist;
    final album = track.albumId;
    void leave() => Navigator.of(context).maybePop();
    return SizedBox(
      width: double.infinity,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(
                child: Text(
                  track.title,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(24, weight: 700, letterSpacing: -0.5),
                ),
              ),
              SignalBuilder(
                builder: (context) {
                  final favorite = getIt<WatchStateService>()
                      .of(track.work)
                      .favorite;
                  return HeartButton(
                    on: favorite,
                    label: favorite
                        ? 'Remove from favorites'
                        : 'Add to favorites',
                    onPressed: () => unawaited(
                      getIt<MusicOffline>().setFavorite(track.work, !favorite),
                    ),
                  );
                },
              ),
            ],
          ),
          const SizedBox(height: 4),
          InkWell(
            onTap: artist == null
                ? null
                : () {
                    leave();
                    openArtist(artist.id);
                  },
            child: Text(
              track.artistCredit,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: nfText(16, weight: 550, color: NfColors.text),
            ),
          ),
          // The stars' own padding lines their first up with the words.
          Transform.translate(
            offset: const Offset(-4, 0),
            child: MusicStars(work: track.work, size: 16),
          ),
          if (album != null && music.queue.peek()?.source.kind != 'album')
            InkWell(
              onTap: () {
                leave();
                openAlbum(album);
              },
              child: Text('Go to album', style: NfType.small),
            ),
        ],
      ),
    );
  }
}

class _Scrubber extends StatefulWidget {
  const _Scrubber();

  @override
  State<_Scrubber> createState() => _ScrubberState();
}

class _ScrubberState extends State<_Scrubber> {
  /// Where a scrub is, for the times beneath to follow.
  final _scrub = signal<int?>(null);

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final music = getIt<MusicService>();
      final length = music.duration.value;
      final position = math.min(math.max(music.position.value, 0), length);
      final shown = _scrub.value ?? position;
      final time = nfText(12, color: NfColors.text2, features: NfType.tabular);
      return Column(
        children: [
          WaveformBar(
            waveform: getIt<TrackWaveforms>().current.value,
            positionMs: position,
            durationMs: length,
            bufferedMs: music.bufferedMs.value,
            height: 52,
            onSeek: (ms) => unawaited(music.seek(ms)),
            onScrub: (ms) => _scrub.value = ms,
          ),
          const SizedBox(height: 6),
          Row(
            children: [
              Text(timecode(shown), style: time),
              const Spacer(),
              Text('−${timecode(math.max(length - shown, 0))}', style: time),
            ],
          ),
        ],
      );
    },
  );
}

class _Transport extends SignalWidget {
  const _Transport();

  @override
  Widget build(BuildContext context) {
    final music = getIt<MusicService>();
    final queue = music.queue.value;
    final playing = music.playing.value;
    final shuffle = queue?.shuffle ?? false;
    final repeat = queue?.repeat ?? GRepeatMode.OFF;
    return Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: [
        NfIconButton(
          icon: PhosphorIconsRegular.shuffle,
          label: shuffle ? 'Shuffle on' : 'Shuffle off',
          color: shuffle ? NfColors.accent : NfColors.text2,
          onPressed: () => unawaited(music.setShuffle(!shuffle)),
        ),
        NfIconButton(
          icon: PhosphorIconsFill.skipBack,
          label: 'Previous',
          size: 52,
          iconSize: 26,
          onPressed: () => unawaited(music.previous()),
        ),
        NfIconButton(
          glyph: PlayPauseGlyph(
            playing: playing,
            size: 32,
            color: NfColors.accentInk,
          ),
          label: playing ? 'Pause' : 'Play',
          size: 72,
          background: NfColors.accent,
          onPressed: () => unawaited(music.toggle()),
        ),
        NfIconButton(
          icon: PhosphorIconsFill.skipForward,
          label: 'Next',
          size: 52,
          iconSize: 26,
          onPressed: () => unawaited(music.next()),
        ),
        NfIconButton(
          icon: repeat == GRepeatMode.ONE
              ? PhosphorIconsRegular.repeatOnce
              : PhosphorIconsRegular.repeat,
          label: switch (repeat) {
            GRepeatMode.ALL => 'Repeating the queue',
            GRepeatMode.ONE => 'Repeating this track',
            _ => 'Repeat off',
          },
          color: repeat == GRepeatMode.OFF ? NfColors.text2 : NfColors.accent,
          onPressed: () => unawaited(music.cycleRepeat()),
        ),
      ],
    );
  }
}

/// One of the tools under the transport: an icon over its name, in the
/// accent while it's on.
class _Tool extends StatelessWidget {
  const _Tool({
    required this.icon,
    required this.label,
    required this.onTap,
    this.on = false,
    this.tooltip,
  });

  final IconData icon;
  final String label;
  final bool on;
  final VoidCallback onTap;
  final String? tooltip;

  @override
  Widget build(BuildContext context) {
    final color = on ? NfColors.accent : NfColors.text2;
    final tool = InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(NfRadii.m),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 8, horizontal: 2),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 20, color: color),
            const SizedBox(height: 4),
            Text(
              label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: nfText(
                12,
                weight: 600,
                color: color,
                features: NfType.tabular,
              ),
            ),
          ],
        ),
      ),
    );
    return tooltip == null ? tool : Tooltip(message: tooltip, child: tool);
  }
}

/// The sleep timer: off, some minutes, or the end of the track. While it
/// runs it reads what's left, in the accent.
class _SleepButton extends SignalWidget {
  const _SleepButton();

  Future<void> _choose(MusicService music) async {
    const off = 0;
    const track = -1;
    final sleep = music.sleep.peek();
    final choice = await pickOption<int>(
      title: 'Sleep timer',
      subtitle: 'Fades out over the last ten seconds, then pauses',
      selected: switch (sleep) {
        SleepAfterMinutes(:final minutes) => minutes,
        SleepAfterTrack() => track,
        null => null,
      },
      options: [
        for (final minutes in musicSleepMinutes)
          NfOption(minutes, 'Pause in ${sleepChoiceLabel(minutes)}'),
        const NfOption(track, 'Pause at the end of this track'),
        if (sleep != null) const NfOption(off, 'Turn off'),
      ],
    );
    if (choice == null) return;
    if (choice == track) {
      music.setSleep(endOfTrack: true);
    } else {
      music.setSleep(minutes: choice == off ? null : choice);
    }
  }

  @override
  Widget build(BuildContext context) {
    final music = getIt<MusicService>();
    final sleep = music.sleep.value;
    final left = music.sleepLeftSec.value;
    final label = switch (sleep) {
      null => 'Sleep',
      SleepAfterTrack() => 'End of track',
      SleepAfterMinutes() => countdownLabel((left ?? 0) * 1000),
    };
    return _Tool(
      icon: sleep == null ? PhosphorIconsRegular.moon : PhosphorIconsFill.moon,
      label: label,
      on: sleep != null,
      tooltip: sleep == null ? 'Sleep timer' : 'Sleep timer: $label',
      onTap: () => unawaited(_choose(music)),
    );
  }
}

/// Don't play this: hides the playing track from what's picked for the
/// listener, in the accent while it's hidden; again lets it play.
class _HideButton extends SignalWidget {
  const _HideButton({required this.track});
  final MusicTrack track;

  @override
  Widget build(BuildContext context) {
    final hidden = trackHidden(track);
    return _Tool(
      icon: PhosphorIconsRegular.eyeSlash,
      label: hidden ? 'Hidden' : 'Hide',
      on: hidden,
      tooltip: hideLabel(hidden: hidden),
      onTap: () => unawaited(setTrackHidden(track.work, !hidden)),
    );
  }
}

/// How the queue keeps going: autoplay once it runs out, and a guest DJ
/// slipping picks in between. A station keeps itself going.
class _QueueModes extends SignalWidget {
  const _QueueModes();

  Future<void> _pickDj(MusicService music, GGuestDj? current) async {
    const off = '';
    final choice = await pickOption<String>(
      title: 'Guest DJ',
      subtitle: 'Slips picks in between your tracks',
      selected: current?.name ?? off,
      options: [
        for (final dj in guestDjs)
          NfOption(dj.name, djLabel(dj), detail: djDetail(dj)),
        const NfOption(off, 'No DJ'),
      ],
    );
    if (choice == null) return;
    await music.setDj(choice == off ? null : GGuestDj.valueOf(choice));
  }

  @override
  Widget build(BuildContext context) {
    final music = getIt<MusicService>();
    final queue = music.queue.value;
    if (queue == null || queue.local) return const SizedBox.shrink();
    final dj = queue.dj;
    return Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Wrap(
        alignment: WrapAlignment.center,
        spacing: 8,
        children: [
          if (queue.radio)
            const NfChip('Radio', icon: PhosphorIconsRegular.radio)
          else
            NfChip(
              'Autoplay',
              icon: PhosphorIconsRegular.infinity,
              selected: queue.autoplay,
              onTap: () => unawaited(music.setAutoplay(!queue.autoplay)),
            ),
          NfChip(
            dj == null ? 'Guest DJ' : 'DJ · ${djLabel(dj)}',
            icon: PhosphorIconsRegular.headphones,
            selected: dj != null,
            onTap: () => unawaited(_pickDj(music, dj)),
          ),
        ],
      ),
    );
  }
}

/// Where the music plays: here, or moved to another of the listener's
/// devices.
class _DevicesButton extends SignalWidget {
  const _DevicesButton();

  Future<void> _choose() async {
    final connect = getIt<ConnectService>();
    final identity = getIt<DeviceIdentity>();
    Widget icon(String? name, String? client) =>
        Icon(deviceIconFor(name, client), size: 20, color: NfColors.text2);
    final chosen = await pickOption<String>(
      title: 'Play on',
      subtitle: 'Connect and Cast',
      selected: '',
      options: [
        NfOption(
          '',
          'This device',
          leading: icon(identity.name, identity.clientName),
        ),
        for (final device in connect.available.peek())
          NfOption(
            device.id,
            device.name,
            leading: icon(device.name, device.client),
          ),
      ],
    );
    if (chosen == null || chosen.isEmpty) return;
    final device = connect.available
        .peek()
        .where((each) => each.id == chosen)
        .firstOrNull;
    if (device != null) await connect.moveMusicTo(device);
  }

  @override
  Widget build(BuildContext context) {
    final count = getIt<ConnectService>().available.value.length;
    return _Tool(
      icon: PhosphorIconsRegular.speakerHifi,
      label: count == 0 ? 'This device' : 'Devices',
      onTap: () => unawaited(_choose()),
    );
  }
}
