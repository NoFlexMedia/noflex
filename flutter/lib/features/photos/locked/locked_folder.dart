// SPDX-License-Identifier: AGPL-3.0-only
//
// The viewer's Locked Folder, as this session sees it: whether it's set up,
// how long it stays unlocked, and what's in it while it is. It locks itself
// when the server's ten minutes run out, when the app goes to the
// background, and when its page is left; what was shown goes with it,
// pictures held in memory included.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/change_locked_folder_passphrase.req.gql.dart';
import '../../../graphql/queries/__generated__/lock_locked_folder.req.gql.dart';
import '../../../graphql/queries/__generated__/locked_photos.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_locked_folder.req.gql.dart';
import '../../../graphql/queries/__generated__/reset_locked_folder.req.gql.dart';
import '../../../graphql/queries/__generated__/set_up_locked_folder.req.gql.dart';
import '../../../graphql/queries/__generated__/unlock_locked_folder.req.gql.dart';
import '../../../services/graphql.dart';
import '../../player/playback_service.dart';
import '../photo_actions.dart' as act;
import '../photo_models.dart';
import '../photo_tile.dart';

/// Typed to delete everything in it, for a forgotten passphrase.
const lockedResetPhrase = 'delete my locked photos';
const lockedMinChars = 6;

typedef LockedState = ({bool setUp, DateTime? unlockedUntil});

/// The server, as the Locked Folder reads it; tests stand in for it.
abstract interface class LockedFolderApi {
  Future<LockedState> state();
  Future<LockedState> setUp(String passphrase);
  Future<LockedState> unlock(String passphrase);
  Future<LockedState> lock();
  Future<LockedState> change(String current, String next);

  /// Delete the folder; `password` is the account's, which an account
  /// that only signs in through a provider doesn't have.
  Future<LockedState> reset(String confirmation, String password);
  Future<List<RemotePhoto>> photos();
  Future<List<String>> moveIn(List<String> ids);
  Future<List<String>> moveOut(List<String> ids);
}

class GraphqlLockedFolderApi implements LockedFolderApi {
  GraphqlService get _graphql => getIt<GraphqlService>();

  @override
  Future<LockedState> state() async {
    final folder = (await _graphql.run(
      GPhotoLockedFolderReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
    )).photoLockedFolder;
    return (setUp: folder.setUp, unlockedUntil: folder.unlockedUntil);
  }

  @override
  Future<LockedState> setUp(String passphrase) async {
    final folder = (await _graphql.run(
      GSetUpLockedFolderReq((b) => b.vars.passphrase = passphrase),
    )).setUpLockedFolder;
    return (setUp: folder.setUp, unlockedUntil: folder.unlockedUntil);
  }

  @override
  Future<LockedState> unlock(String passphrase) async {
    final folder = (await _graphql.run(
      GUnlockLockedFolderReq((b) => b.vars.passphrase = passphrase),
    )).unlockLockedFolder;
    return (setUp: folder.setUp, unlockedUntil: folder.unlockedUntil);
  }

  @override
  Future<LockedState> lock() async {
    final folder = (await _graphql.run(GLockLockedFolderReq()))
        .lockLockedFolder;
    return (setUp: folder.setUp, unlockedUntil: folder.unlockedUntil);
  }

  @override
  Future<LockedState> change(String current, String next) async {
    final folder = (await _graphql.run(
      GChangeLockedFolderPassphraseReq(
        (b) => b.vars
          ..current = current
          ..next = next,
      ),
    )).changeLockedFolderPassphrase;
    return (setUp: folder.setUp, unlockedUntil: folder.unlockedUntil);
  }

  @override
  Future<LockedState> reset(String confirmation, String password) async {
    final folder = (await _graphql.run(
      GResetLockedFolderReq(
        (b) => b.vars
          ..confirmation = confirmation
          ..password = password,
      ),
    )).resetLockedFolder;
    return (setUp: folder.setUp, unlockedUntil: folder.unlockedUntil);
  }

  @override
  Future<List<RemotePhoto>> photos() async {
    final data = await _graphql.run(
      GLockedPhotosReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
    );
    return [for (final tile in data.lockedPhotos) RemotePhoto.fromTile(tile)];
  }

  @override
  Future<List<String>> moveIn(List<String> ids) => act.moveToLockedFolder(ids);

  @override
  Future<List<String>> moveOut(List<String> ids) =>
      act.moveOutOfLockedFolder(ids);
}

const _secure = MethodChannel('dev.noflex.app/secure');

/// Keep the window out of screenshots and the app switcher, on Android.
Future<void> setScreenSecure(bool secure) async {
  try {
    await _secure.invokeMethod<void>('setSecure', secure);
  } on MissingPluginException {
    // Elsewhere there's no such flag.
  } on PlatformException {
    // Nor here, then.
  }
}

/// Stop a Locked Folder video playing in the app's player, full window or
/// mini.
void _stopSealedPlayback() {
  if (getIt.isRegistered<PlaybackService>()) {
    unawaited(getIt<PlaybackService>().closeSealed());
  }
}

class LockedFolderService {
  LockedFolderService({
    LockedFolderApi? api,
    DateTime Function()? clock,
    void Function()? stopPlayback,
  }) : _api = api ?? GraphqlLockedFolderApi(),
       _clock = clock ?? DateTime.now,
       _stopPlayback = stopPlayback ?? _stopSealedPlayback;

  final LockedFolderApi _api;
  final DateTime Function() _clock;
  final void Function() _stopPlayback;

  final folder = signal<LockedState?>(null);

  /// What's in it, while it's unlocked and has been read.
  final photos = signal<List<RemotePhoto>?>(null);
  final error = signal<String?>(null);
  late final now = signal(_clock());

  late final unlocked = computed(() {
    final until = folder.value?.unlockedUntil;
    return until != null && until.isAfter(now.value);
  });

  /// "9:41" until it locks itself.
  late final remaining = computed(() {
    final until = folder.value?.unlockedUntil;
    if (until == null) return '0:00';
    final seconds = until.difference(now.value).inSeconds.clamp(0, 1 << 30);
    return '${seconds ~/ 60}:${(seconds % 60).toString().padLeft(2, '0')}';
  });

  Timer? _ticker;
  AppLifecycleListener? _lifecycle;
  var _holding = 0;

  /// Moves on with every lock. An unlock or a read that started before one
  /// is stale when it answers: what it brings must not open the folder
  /// again, here or on the server.
  var _lifetime = 0;

  /// Lock whenever the app leaves the screen, unless it's [holdOpen] for a
  /// picker of the system's own.
  void start() {
    _lifecycle ??= AppLifecycleListener(onHide: onBackgrounded);
  }

  /// The app went to the background.
  void onBackgrounded() {
    if (_holding > 0) return;
    if (folder.value?.unlockedUntil != null || photos.value != null) {
      unawaited(lockNow().catchError((Object _) {}));
    }
  }

  /// Run [task] (a system picker, say) without locking when the app hides
  /// for it.
  Future<T> holdOpen<T>(Future<T> Function() task) async {
    _holding++;
    try {
      return await task();
    } finally {
      _holding--;
    }
  }

  void _set(LockedState state) {
    batch(() {
      now.value = _clock();
      folder.value = state;
      error.value = null;
    });
    if (unlocked.value) {
      _ticker ??= Timer.periodic(const Duration(seconds: 1), (_) => _tick());
    } else {
      _forget();
    }
  }

  void _tick() {
    now.value = _clock();
    if (!unlocked.value) _forget();
  }

  /// Drop what was shown: its list, its pictures from memory, and a video
  /// of it still playing.
  void _forget() {
    _ticker?.cancel();
    _ticker = null;
    photos.value = null;
    forgetSealedImages();
    _stopPlayback();
  }

  /// [state], unless a lock came since [lifetime] began: then the server
  /// is told to lock again, as an unlock it answered after the lock would
  /// have opened it once more.
  void _settle(int lifetime, LockedState state) {
    if (lifetime == _lifetime) {
      _set(state);
    } else if (state.unlockedUntil != null) {
      unawaited(_api.lock().then<void>((_) {}, onError: (Object _) {}));
    }
  }

  Future<void> load() async {
    final lifetime = _lifetime;
    try {
      _settle(lifetime, await _api.state());
      if (lifetime == _lifetime && unlocked.value) await loadPhotos();
    } on Exception catch (cause) {
      if (lifetime == _lifetime) error.value = cause.toString();
    }
  }

  Future<void> loadPhotos() async {
    final lifetime = _lifetime;
    try {
      final list = await _api.photos();
      if (lifetime == _lifetime && unlocked.value) photos.value = list;
    } on Exception {
      if (lifetime != _lifetime) return;
      // Locked meanwhile: the clock says so on its next tick.
      folder.value = (setUp: folder.value?.setUp ?? true, unlockedUntil: null);
      _forget();
    }
  }

  Future<void> setUp(String passphrase) async {
    final lifetime = _lifetime;
    _settle(lifetime, await _api.setUp(passphrase));
    if (lifetime == _lifetime) photos.value = const [];
  }

  Future<void> unlock(String passphrase) async {
    final lifetime = _lifetime;
    _settle(lifetime, await _api.unlock(passphrase));
    if (lifetime == _lifetime) await loadPhotos();
  }

  Future<void> lockNow() async {
    // Forget at once, whatever the server says and however long it takes.
    _lifetime++;
    _forget();
    final setUp = folder.value?.setUp ?? true;
    folder.value = (setUp: setUp, unlockedUntil: null);
    final lifetime = _lifetime;
    _settle(lifetime, await _api.lock());
  }

  Future<void> change(String current, String next) async =>
      _set(await _api.change(current, next));

  Future<void> reset(String confirmation, String password) async =>
      _set(await _api.reset(confirmation, password));

  /// Move photos of the viewer's own in; it must be unlocked.
  Future<List<String>> moveIn(List<String> ids) async {
    final moved = await _api.moveIn(ids);
    if (photos.value != null) unawaited(loadPhotos());
    return moved;
  }

  Future<List<String>> moveOut(List<String> ids) async {
    final moved = await _api.moveOut(ids);
    final gone = moved.toSet();
    photos.value = [
      for (final photo in photos.value ?? const <RemotePhoto>[])
        if (!gone.contains(photo.workId)) photo,
    ];
    return moved;
  }

  void dispose() {
    _lifecycle?.dispose();
    _lifecycle = null;
    _forget();
  }
}
