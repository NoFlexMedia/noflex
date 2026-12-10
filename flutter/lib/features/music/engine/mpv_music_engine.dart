// SPDX-License-Identifier: AGPL-3.0-only
//
// MusicEngine on libmpv: two players without a picture ("decks"). One plays;
// the next track either joins its playlist, for a gapless join, or waits
// paused on the other deck, for a sweet fade. Each track carries its own
// audio filters as per-file options, so leveling switches exactly at a
// gapless boundary. media_kit's Player is only the handle here: its state
// streams expect it to own the playlist, so the decks drive mpv with commands
// and observe the properties they need themselves.

import 'dart:async';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:media_kit/media_kit.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../player/trusted_roots.dart';
import 'audio_chain.dart';
import 'music_engine.dart';

class MpvMusicEngine implements MusicEngine {
  MpvMusicEngine() {
    _decks = [_Deck(this), _Deck(this)];
  }

  late final List<_Deck> _decks;
  var _active = 0;
  _Deck get _now => _decks[_active];
  _Deck get _other => _decks[1 - _active];

  var _eq = const EqSettings();
  var _config = const OutputConfig();
  double _volume = 1;

  /// The sweet fade waiting for the outgoing track to reach its start, and
  /// how much earlier than planned the incoming track has to start.
  ({EngineTrack track, CrossfadeJoin join, int leadMs})? _armed;

  /// While fading: the deck going out, and where its track stops.
  _Deck? _outgoing;
  int _outgoingEndMs = 0;

  /// A next track given mid-fade, armed once the outgoing deck is free.
  ({EngineTrack? track, EngineJoin join})? _held;

  /// Whether the listener wants sound; the decks follow it.
  var _wanted = false;

  final _currentKey = signal<String?>(null);
  final _position = signal(0);
  final _playing = signal(false);
  final _buffering = signal(false);
  final _buffered = signal(0);
  final _fading = signal(false);
  final _ended = signal(false);
  final _output = signal<OutputParams?>(null);
  final _error = signal<String?>(null);

  @override
  ReadonlySignal<String?> get currentKey => _currentKey;
  @override
  ReadonlySignal<int> get positionMs => _position;
  @override
  ReadonlySignal<bool> get playing => _playing;
  @override
  ReadonlySignal<bool> get buffering => _buffering;
  @override
  ReadonlySignal<int> get bufferedMs => _buffered;
  @override
  ReadonlySignal<bool> get fading => _fading;
  @override
  ReadonlySignal<bool> get ended => _ended;
  @override
  ReadonlySignal<OutputParams?> get output => _output;
  @override
  ReadonlySignal<String?> get error => _error;

  /// The filters for [track] under the settings now: none at all when
  /// bit-perfect.
  String _chain(EngineTrack track, {FadeShape fade = FadeShape.none}) {
    if (_config.bitPerfect) return '';
    return filterChain(
      gainDb: track.gainDb,
      eq: _eq,
      fade: fade,
      fadeable: _config.crossfades,
      offsetSec: track.offsetSec,
    );
  }

  @override
  Future<void> start(
    EngineTrack track, {
    int positionMs = 0,
    bool play = true,
  }) async {
    _armed = null;
    _held = null;
    _wanted = play;
    final out = _outgoing;
    _outgoing = null;
    await out?.stop();
    await _other.stop();
    batch(() {
      _fading.value = false;
      _ended.value = false;
      _error.value = null;
      _currentKey.value = track.key;
      _position.value = positionMs;
    });
    await _now.replace(
      track,
      startSec: track.offsetSec + positionMs / 1000,
      chain: _chain(track),
      play: play,
    );
  }

  @override
  Future<void> setNext(EngineTrack? track, EngineJoin join) async {
    if (_outgoing != null) {
      _held = (track: track, join: join);
      return;
    }
    await _dropNext();
    if (track == null) return;
    final current = _now.current;
    if (join is CrossfadeJoin && _config.crossfades && current != null) {
      await _other.replace(
        track,
        startSec: track.offsetSec + join.incomingStartMs / 1000,
        chain: _chain(
          track,
          fade: FadeShape(
            inStartSec: join.incomingStartMs / 1000,
            inSec: join.fadeInMs / 1000,
          ),
        ),
        play: false,
      );
      await _now.fadeOut(
        current,
        startSec: current.track.offsetSec + join.fadeOutStartMs / 1000,
        // A cut still ramps over a few milliseconds, so it doesn't click; a
        // length of 0 would read as afade's default second.
        lengthSec: math.max(
          (join.outgoingEndMs - join.fadeOutStartMs) / 1000,
          minFadeSec,
        ),
      );
      _armed = (track: track, join: join, leadMs: 0);
      _check();
      return;
    }
    await _now.append(track, chain: _chain(track));
  }

  Future<void> _dropNext() async {
    if (_armed != null) {
      _armed = null;
      await _other.stop();
      final current = _now.current;
      if (current != null) await _now.parkFade(current);
    }
    await _now.dropAfterCurrent();
  }

  /// Called whenever a deck says something new.
  void _changed(_Deck deck) {
    if (deck == _now) {
      final entry = deck.current;
      batch(() {
        if (entry != null) {
          if (_currentKey.peek() != entry.track.key && _outgoing == null) {
            _currentKey.value = entry.track.key;
            _error.value = null;
          }
          _position.value = ((deck.timeSec - entry.track.offsetSec) * 1000)
              .round()
              .clamp(0, 1 << 31);
        }
        _playing.value = !deck.paused && deck.loaded;
        _buffering.value = deck.cachePaused;
        _buffered.value = entry == null || deck.cacheSec == null
            ? 0
            : ((deck.cacheSec! - entry.track.offsetSec) * 1000).round().clamp(
                0,
                entry.track.durationMs,
              );
        _ended.value =
            deck.eof &&
            deck.playingIndex >= deck.entries.length - 1 &&
            _armed == null;
        final params = deck.params;
        if (params != null) _output.value = params;
      });
      _check();
    }
    if (deck == _outgoing) {
      final entry = deck.current;
      final at = entry == null
          ? 0
          : ((deck.timeSec - entry.track.offsetSec) * 1000).round();
      if (deck.eof || !deck.loaded || at >= _outgoingEndMs) {
        unawaited(_endFade());
      }
    }
  }

  /// Starts an armed sweet fade once the outgoing track reaches its point.
  void _check() {
    final armed = _armed;
    if (armed == null || _outgoing != null) return;
    final reached = _position.peek() >= armed.join.startAtMs - armed.leadMs;
    final ran = _now.eof;
    if (reached || ran) unawaited(_beginFade(armed));
  }

  Future<void> _beginFade(
    ({EngineTrack track, CrossfadeJoin join, int leadMs}) armed,
  ) async {
    if (_armed != armed) return;
    _armed = null;
    final outgoing = _now;
    _outgoing = outgoing;
    _outgoingEndMs = armed.join.outgoingEndMs;
    _active = 1 - _active;
    // The sound starts first: everything the switch sets off follows it.
    final starting = _wanted ? _now.resume() : null;
    batch(() {
      _fading.value = true;
      _currentKey.value = armed.track.key;
      _position.value = math.max(0, armed.join.incomingStartMs - armed.leadMs);
      _error.value = null;
    });
    await starting;
    // An outgoing track that already ran out has nothing left to fade.
    if (outgoing.eof) await _endFade();
  }

  /// [deck] opened [entry] at [atSec], in file time. One that opened short
  /// of where it was asked to start can't be moved there, so the incoming
  /// track of a sweet fade starts that much earlier: its fade-in keeps the
  /// stretch before its planned start silent, and its sound lands where the
  /// plan put it. Already sounding, it fades in from where it is rather than
  /// waiting in silence.
  void _opened(_Deck deck, _Entry entry, double atSec) {
    final short = startShortfallSec(askedSec: entry.startSec, atSec: atSec);
    if (short == null) return;
    final armed = _armed;
    if (deck == _other && armed != null && armed.track.key == entry.track.key) {
      _armed = (
        track: armed.track,
        join: armed.join,
        leadMs: (short * 1000).round(),
      );
      _check();
    } else if (deck == _now && _outgoing != null && deck.current == entry) {
      unawaited(deck.moveFadeIn(atSec));
    }
  }

  Future<void> _endFade() async {
    final out = _outgoing;
    if (out == null) return;
    _outgoing = null;
    _fading.value = false;
    await out.stop();
    final held = _held;
    _held = null;
    if (held != null) await setNext(held.track, held.join);
  }

  @override
  Future<void> play() async {
    _wanted = true;
    if (_ended.peek()) return;
    await Future.wait([_now.resume(), ?_outgoing?.resume()]);
  }

  @override
  Future<void> pause() async {
    _wanted = false;
    await Future.wait([_now.hold(), ?_outgoing?.hold()]);
  }

  @override
  Future<void> seek(int ms) async {
    // A seek mid-fade lands in the incoming track alone.
    if (_outgoing != null) await _endFade();
    final entry = _now.current;
    if (entry == null) return;
    _position.value = ms;
    _ended.value = false;
    await _now.seek(entry.track.offsetSec + ms / 1000);
  }

  @override
  Future<void> setVolume(double volume) async {
    _volume = volume.clamp(0, 1);
    await Future.wait([for (final deck in _decks) deck.setVolume(_volume)]);
  }

  @override
  Future<void> setEqualizer(EqSettings eq) async {
    final was = _eq;
    _eq = eq;
    if (_config.bitPerfect) return;
    // Bands move live on the chains already built; switching the equalizer
    // on or off changes the chain, which only a track starting can take.
    if (was.enabled && eq.enabled) {
      await Future.wait([for (final deck in _decks) deck.applyEq(eq)]);
    }
    await _now.rebuildUpcoming(_chain);
  }

  @override
  Future<void> setOutput(OutputConfig config) async {
    if (config == _config) return;
    _config = config;
    await Future.wait([for (final deck in _decks) deck.configure(config)]);
  }

  @override
  Future<List<AudioOutput>> outputs() => _now.outputs();

  @override
  Future<void> stop() async {
    _armed = null;
    _held = null;
    _wanted = false;
    _outgoing = null;
    await Future.wait([for (final deck in _decks) deck.stop()]);
    batch(() {
      _currentKey.value = null;
      _position.value = 0;
      _playing.value = false;
      _buffering.value = false;
      _buffered.value = 0;
      _fading.value = false;
      _ended.value = false;
      _output.value = null;
    });
  }

  @override
  Future<void> dispose() async {
    await Future.wait([for (final deck in _decks) deck.dispose()]);
  }
}

/// One track in a deck's playlist, in mpv's order.
class _Entry {
  _Entry(this.track, {required this.startSec});
  final EngineTrack track;

  /// Where in the file it starts playing.
  final double startSec;

  /// Its fade-out, once the next track's plan is known.
  final fade = LiveFadeOut();

  /// It has reported where it opened.
  var opened = false;
}

/// One libmpv player.
class _Deck {
  _Deck(this._engine);

  final MpvMusicEngine _engine;
  Player? _player;
  NativePlayer get _native => _player!.platform as NativePlayer;
  Future<void>? _ready;
  OutputConfig? _configured;

  final entries = <_Entry>[];
  var playingIndex = -1;
  var timeSec = 0.0;
  var paused = true;
  var eof = false;
  var cachePaused = false;

  /// Where the read-ahead reaches in the file, in seconds.
  double? cacheSec;
  var loaded = false;
  int? _inRate;
  String? _inFormat;
  int? _outRate;
  String? _outFormat;
  StreamSubscription<String>? _errors;

  _Entry? get current => playingIndex >= 0 && playingIndex < entries.length
      ? entries[playingIndex]
      : null;

  OutputParams? get params {
    final inRate = _inRate;
    final outRate = _outRate;
    final inFormat = _inFormat;
    final outFormat = _outFormat;
    if (inRate == null ||
        outRate == null ||
        inFormat == null ||
        outFormat == null) {
      return null;
    }
    return OutputParams(
      sourceRate: inRate,
      sourceFormat: inFormat,
      outRate: outRate,
      outFormat: outFormat,
    );
  }

  Future<void> _ensure() => _ready ??= _create();

  Future<void> _create() async {
    final player = Player(
      configuration: const PlayerConfiguration(
        title: 'NoFlex',
        vo: 'null',
        // A whole track read ahead, even 24-bit 192 kHz, so a dropped
        // connection doesn't stop the music.
        bufferSize: 256 * 1024 * 1024,
      ),
    );
    _player = player;
    final native = _native;
    final roots = await trustedRoots();
    if (roots != null) await native.setProperty('tls-ca-file', roots);
    // As in MediaKitEngine: our libmpv on Android has AudioTrack and AAudio.
    if (Platform.isAndroid) await native.setProperty('ao', 'audiotrack,aaudio');
    for (final (name, value) in const [
      ('vid', 'no'),
      ('audio-display', 'no'),
      ('prefetch-playlist', 'yes'),
      ('demuxer-readahead-secs', '3600'),
      ('replaygain', 'no'),
      ('volume-max', '100'),
      ('network-timeout', '20'),
    ]) {
      await native.setProperty(name, value);
    }
    await configure(_engine._config);
    await setVolume(_engine._volume);
    await native.observeProperty('time-pos', (value) async {
      final at = double.tryParse(value);
      if (at == null) return;
      timeSec = at;
      _positioned(at);
      _engine._changed(this);
    });
    await native.observeProperty('pause', (value) async {
      paused = value == 'yes';
      _engine._changed(this);
    });
    await native.observeProperty('playlist-playing-pos', (value) async {
      final index = int.tryParse(value) ?? -1;
      if (index == playingIndex) return;
      playingIndex = index;
      loaded = index >= 0;
      eof = false;
      // time-pos and the read-ahead still hold the last file's, and media_kit
      // says nothing of a property while it's unavailable, as both are until
      // the new file opens: left alone, they'd place the new track where the
      // last one was.
      timeSec = current?.startSec ?? 0;
      cacheSec = null;
      _engine._changed(this);
      // A position read before this event was handled is this file's, and a
      // paused file reports no other: it's read again rather than missed.
      final entry = current;
      if (entry != null) unawaited(_readPosition(entry));
    });
    await native.observeProperty('eof-reached', (value) async {
      eof = value == 'yes';
      _engine._changed(this);
    });
    await native.observeProperty('demuxer-cache-time', (value) async {
      cacheSec = double.tryParse(value);
      _engine._changed(this);
    });
    await native.observeProperty('paused-for-cache', (value) async {
      cachePaused = value == 'yes';
      _engine._changed(this);
    });
    // A seek resets libmpv's filters to the chain as written, dropping the
    // live changes made since. Never awaited here: media_kit completes a
    // command from the event loop that's running this callback, so waiting
    // on one stalls every event this player sends.
    await native.observeProperty('seeking', (value) async {
      if (value != 'no') return;
      final fade = current?.fade.seeked() ?? const [];
      unawaited(() async {
        await applyEq(_engine._eq);
        await _commands(fade);
      }());
    });
    for (final property in const [
      'audio-params/samplerate',
      'audio-params/format',
      'audio-out-params/samplerate',
      'audio-out-params/format',
    ]) {
      await native.observeProperty(property, (value) async {
        switch (property) {
          case 'audio-params/samplerate':
            _inRate = int.tryParse(value);
          case 'audio-params/format':
            _inFormat = value;
          case 'audio-out-params/samplerate':
            _outRate = int.tryParse(value);
          case 'audio-out-params/format':
            _outFormat = value;
        }
        _engine._changed(this);
      });
    }
    _errors = player.stream.error.listen((message) {
      if (message.isEmpty) return;
      _engine._error.value = message;
    });
  }

  /// The file playing reported [atSec]: its filters exist now, and it's
  /// clear where it opened.
  void _positioned(double atSec) {
    final entry = current;
    if (entry == null) return;
    final pending = entry.fade.positioned();
    if (pending.isNotEmpty) unawaited(_commands(pending));
    if (!entry.opened) {
      entry.opened = true;
      _engine._opened(this, entry, atSec);
    }
  }

  Future<void> _readPosition(_Entry entry) async {
    final value = await _native.getProperty('time-pos');
    final at = double.tryParse(value);
    if (at == null || current != entry || entry.opened) return;
    timeSec = at;
    _positioned(at);
    _engine._changed(this);
  }

  Future<void> configure(OutputConfig config) async {
    if (_ready == null || _configured == config) return;
    final native = _native;
    _configured = config;
    // `yes` converts every track to the first one's format, so a change of
    // rate never gaps; `weak` reopens the device at each, as matching the
    // source's rate needs.
    await native.setProperty(
      'gapless-audio',
      config.bitPerfect || config.matchRate ? 'weak' : 'yes',
    );
    await native.setProperty(
      'audio-exclusive',
      config.exclusive ? 'yes' : 'no',
    );
    await native.setProperty('audio-device', config.device);
  }

  Future<void> setVolume(double volume) async {
    if (_ready == null) return;
    await _native.setProperty('volume', (volume * 100).toStringAsFixed(1));
  }

  Future<void> _commands(List<List<String>> commands) async {
    // A deck that never played has no filters to steer.
    if (_player == null) return;
    for (final command in commands) {
      try {
        await _native.command(command);
      } on Object catch (error) {
        debugPrint('music engine: $command: $error');
      }
    }
  }

  static String _options({
    double? startSec,
    double? endSec,
    String chain = '',
  }) {
    final options = [
      if (startSec != null && startSec > 0) 'start=${secs(startSec)}',
      if (endSec != null) 'end=${secs(endSec)}',
      // A filter chain is full of commas, so its length quotes it.
      'af=%${chain.length}%$chain',
    ];
    return options.join(',');
  }

  /// Opens [track] alone, from [startSec] in file time.
  Future<void> replace(
    EngineTrack track, {
    required double startSec,
    required String chain,
    required bool play,
  }) async {
    // Before any wait, so the last file's events no longer count as this
    // track's.
    entries
      ..clear()
      ..add(_Entry(track, startSec: startSec));
    playingIndex = -1;
    eof = false;
    loaded = false;
    timeSec = startSec;
    cacheSec = null;
    await _ensure();
    await _native.setProperty('pause', play ? 'no' : 'yes');
    await _native.command([
      'loadfile',
      track.url,
      'replace',
      '-1',
      _options(startSec: startSec, endSec: track.endSec, chain: chain),
    ]);
  }

  /// Queues [track] after the last, to follow it without a gap.
  Future<void> append(EngineTrack track, {required String chain}) async {
    await _ensure();
    entries.add(_Entry(track, startSec: track.offsetSec));
    // A deck left at the end of its last track takes the new one up at once.
    final resume = eof;
    await _native.command([
      'loadfile',
      track.url,
      'append',
      '-1',
      _options(startSec: track.offsetSec, endSec: track.endSec, chain: chain),
    ]);
    // keep-open paused it at the end, so it's told to play again.
    if (resume && _engine._wanted) {
      await _native.setProperty('playlist-pos', '${entries.length - 1}');
      await _native.setProperty('pause', 'no');
    }
  }

  /// Drops every track queued after the one playing.
  Future<void> dropAfterCurrent() async {
    if (_ready == null) return;
    final keep = playingIndex < 0 ? entries.length : playingIndex + 1;
    for (var i = entries.length - 1; i >= keep; i--) {
      await _commands([
        ['playlist-remove', '$i'],
      ]);
    }
    if (keep < entries.length) entries.removeRange(keep, entries.length);
  }

  /// Queues the upcoming tracks again with chains built now, so a change of
  /// settings reaches them.
  Future<void> rebuildUpcoming(
    String Function(EngineTrack track, {FadeShape fade}) chainFor,
  ) async {
    if (_ready == null || playingIndex < 0) return;
    final upcoming = entries.sublist(playingIndex + 1);
    if (upcoming.isEmpty) return;
    await dropAfterCurrent();
    for (final entry in upcoming) {
      await append(entry.track, chain: chainFor(entry.track));
    }
  }

  Future<void> fadeOut(
    _Entry entry, {
    required double startSec,
    required double lengthSec,
  }) => _commands(entry.fade.move(startSec, lengthSec));

  Future<void> parkFade(_Entry entry) => _commands(entry.fade.park());

  Future<void> moveFadeIn(double startSec) =>
      _commands(fadeInCommands(startSec));

  Future<void> applyEq(EqSettings eq) async {
    if (!eq.enabled) return;
    await _commands(eqCommands(eq));
  }

  Future<void> resume() async {
    if (_ready == null) return;
    await _native.setProperty('pause', 'no');
  }

  Future<void> hold() async {
    if (_ready == null) return;
    await _native.setProperty('pause', 'yes');
  }

  Future<void> seek(double sec) async {
    if (_ready == null) return;
    eof = false;
    await _commands([
      ['seek', secs(sec), 'absolute+exact'],
    ]);
  }

  Future<List<AudioOutput>> outputs() async {
    await _ensure();
    await _player!.stream.audioDevices.first.timeout(
      const Duration(seconds: 2),
      onTimeout: () => const [],
    );
    return [
      for (final device in _player!.state.audioDevices)
        AudioOutput(device.name, device.description),
    ];
  }

  Future<void> stop() async {
    entries.clear();
    playingIndex = -1;
    eof = false;
    loaded = false;
    timeSec = 0;
    cacheSec = null;
    if (_ready == null) return;
    await _native.setProperty('pause', 'yes');
    await _commands([
      ['stop'],
    ]);
  }

  Future<void> dispose() async {
    await _errors?.cancel();
    await _player?.dispose();
  }
}
