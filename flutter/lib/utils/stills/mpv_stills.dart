// SPDX-License-Identifier: AGPL-3.0-only
//
// Still images Flutter can't read (HEIF, AVIF, JPEG XL, TIFF), decoded by the
// app's own libmpv through its public software render API: one headless mpv
// per image, in a worker isolate, rendering RGBA at the size asked for. The
// same libmpv and FFmpeg that play video, so nothing else ships to decode them.
//
// mpv's software renderer doesn't turn the picture, so the rotation the file
// asks for comes back beside the pixels for the caller to apply.

import 'dart:async';
import 'dart:collection';
import 'dart:ffi';
import 'dart:io';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

/// One decoded still: RGBA, unrotated, and how far clockwise to turn it.
class DecodedStill {
  const DecodedStill(this.width, this.height, this.rotate, this.pixels);
  final int width;
  final int height;

  /// Degrees clockwise, a multiple of 90.
  final int rotate;

  /// `width * height * 4` bytes of RGBA, rows packed.
  final Uint8List pixels;
}

class StillDecodeError implements Exception {
  const StillDecodeError(this.message);
  final String message;
  @override
  String toString() => 'StillDecodeError: $message';
}

/// Where libmpv is, as `main` gives it to media_kit (a Linux bundle's own
/// copy), else the name each platform loads it by.
String? stillsLibmpv;

List<String> _libmpvNames() => [
  ?stillsLibmpv,
  ...switch (Platform.operatingSystem) {
    'windows' => const ['libmpv-2.dll'],
    'linux' => const ['libmpv.so.2', 'libmpv.so'],
    'macos' || 'ios' => const ['Mpv.framework/Mpv'],
    'android' => const ['libmpv.so'],
    _ => const <String>[],
  },
];

/// Decodes stills through libmpv on a few worker isolates, so neither the UI
/// nor each other waits on one.
class MpvStills {
  MpvStills._();
  static final instance = MpvStills._();

  /// FFmpeg already decodes each image on several threads.
  static const _workers = 2;

  final _idle = <_Worker>[];
  final _queue = Queue<_Job>();
  var _spawned = 0;

  /// Why no worker could start (no libmpv), so later stills fail at once.
  StillDecodeError? _unavailable;

  /// Decode the image at [path], or in [bytes], to fit [maxSide] pixels on
  /// its longer side (never enlarged). Throws [StillDecodeError].
  Future<DecodedStill> decode({
    String? path,
    Uint8List? bytes,
    required int maxSide,
  }) {
    assert((path == null) != (bytes == null));
    if (_unavailable case final error?) return Future.error(error);
    final job = _Job(path, bytes, maxSide);
    _queue.add(job);
    _pump();
    return job.done.future;
  }

  void _pump() {
    while (_queue.isNotEmpty) {
      if (_idle.isNotEmpty) {
        _run(_idle.removeLast(), _queue.removeFirst());
      } else if (_spawned < _workers) {
        _spawned++;
        unawaited(
          _Worker.spawn(_libmpvNames()).then(
            (worker) {
              _idle.add(worker);
              _pump();
            },
            onError: (Object error) {
              _spawned--;
              final failure = _unavailable = error is StillDecodeError
                  ? error
                  : StillDecodeError('$error');
              for (final job in _queue) {
                job.done.completeError(failure);
              }
              _queue.clear();
            },
          ),
        );
        return;
      } else {
        return;
      }
    }
  }

  Future<void> _run(_Worker worker, _Job job) async {
    try {
      job.done.complete(await worker.decode(job));
    } catch (error) {
      job.done.completeError(
        error is StillDecodeError ? error : StillDecodeError('$error'),
      );
    }
    _idle.add(worker);
    _pump();
  }
}

class _Job {
  _Job(this.path, this.bytes, this.maxSide);
  final String? path;
  final Uint8List? bytes;
  final int maxSide;
  final done = Completer<DecodedStill>();
}

class _Worker {
  _Worker(this._send, this._replies);
  final SendPort _send;
  final Stream<Object?> _replies;

  static Future<_Worker> spawn(List<String> names) async {
    final port = ReceivePort();
    final replies = port.asBroadcastStream();
    await Isolate.spawn(_serve, (port.sendPort, names), debugName: 'stills');
    final first = await replies.first;
    if (first is String) throw StillDecodeError(first);
    return _Worker(first! as SendPort, replies);
  }

  Future<DecodedStill> decode(_Job job) async {
    final reply = replies.first;
    _send.send((
      job.path,
      job.bytes == null ? null : TransferableTypedData.fromList([job.bytes!]),
      job.maxSide,
    ));
    final answer = await reply;
    if (answer is String) throw StillDecodeError(answer);
    final (width, height, rotate, pixels) =
        answer! as (int, int, int, TransferableTypedData);
    return DecodedStill(
      width,
      height,
      rotate,
      pixels.materialize().asUint8List(),
    );
  }

  Stream<Object?> get replies => _replies;
}

/// The worker: opens libmpv, then answers each request with
/// `(width, height, rotate, pixels)` or an error's text.
void _serve((SendPort, List<String>) start) {
  final (reply, names) = start;
  final _Libmpv mpv;
  try {
    mpv = _Libmpv.open(names);
  } catch (error) {
    reply.send('libmpv: $error');
    return;
  }
  final requests = ReceivePort();
  reply.send(requests.sendPort);
  requests.listen((message) {
    final (path, bytes, maxSide) =
        message as (String?, TransferableTypedData?, int);
    try {
      final source = path ?? _hexUrl(bytes!.materialize().asUint8List());
      final still = mpv.decode(source, maxSide);
      reply.send((
        still.width,
        still.height,
        still.rotate,
        TransferableTypedData.fromList([still.pixels]),
      ));
    } catch (error) {
      reply.send(error is StillDecodeError ? error.message : '$error');
    }
  });
}

/// mpv reads bytes in memory as a `hex://` URL, which is binary-safe where
/// `memory://` isn't. Nothing reaches the disk.
String _hexUrl(Uint8List bytes) {
  const digits = '0123456789abcdef';
  final out = Uint8List(6 + bytes.length * 2)..setAll(0, 'hex://'.codeUnits);
  var at = 6;
  for (final byte in bytes) {
    out[at++] = digits.codeUnitAt(byte >> 4);
    out[at++] = digits.codeUnitAt(byte & 15);
  }
  return String.fromCharCodes(out);
}

// --- libmpv ------------------------------------------------------------------

final class _RenderParam extends Struct {
  @Int32()
  external int type;
  external Pointer<Void> data;
}

final class _Event extends Struct {
  @Int32()
  external int eventId;
  @Int32()
  external int error;
  @Uint64()
  external int replyUserdata;
  external Pointer<Void> data;
}

final class _EndFile extends Struct {
  @Int32()
  external int reason;
  @Int32()
  external int error;
}

// client.h and render.h.
const _eventShutdown = 1;
const _eventEndFile = 7;
const _eventPlaybackRestart = 21;
const _paramApiType = 1;
const _paramSwSize = 17;
const _paramSwFormat = 18;
const _paramSwStride = 19;
const _paramSwPointer = 20;
const _updateFrame = 1;

/// How long one image may take, from opening to its frame.
const _deadline = Duration(seconds: 30);

/// Options for a player that only ever shows one still: no audio, subtitles,
/// scripts or config, decoded in software, held on screen once shown.
const _options = {
  'config': 'no',
  'load-scripts': 'no',
  'ytdl': 'no',
  'terminal': 'no',
  'msg-level': 'all=no',
  'idle': 'yes',
  'vo': 'libmpv',
  'ao': 'null',
  'audio': 'no',
  'sub': 'no',
  'hwdec': 'no',
  'image-display-duration': 'inf',
  'keep-open': 'yes',
  'vd-lavc-threads': '0',
};

class _Libmpv {
  _Libmpv(DynamicLibrary lib)
    : _create = lib
          .lookupFunction<Pointer<Void> Function(), Pointer<Void> Function()>(
            'mpv_create',
          ),
      _setOption = lib
          .lookupFunction<
            Int32 Function(Pointer<Void>, Pointer<Utf8>, Pointer<Utf8>),
            int Function(Pointer<Void>, Pointer<Utf8>, Pointer<Utf8>)
          >('mpv_set_option_string'),
      _initialize = lib
          .lookupFunction<
            Int32 Function(Pointer<Void>),
            int Function(Pointer<Void>)
          >('mpv_initialize'),
      _command = lib
          .lookupFunction<
            Int32 Function(Pointer<Void>, Pointer<Pointer<Utf8>>),
            int Function(Pointer<Void>, Pointer<Pointer<Utf8>>)
          >('mpv_command'),
      _waitEvent = lib
          .lookupFunction<
            Pointer<_Event> Function(Pointer<Void>, Double),
            Pointer<_Event> Function(Pointer<Void>, double)
          >('mpv_wait_event'),
      _getString = lib
          .lookupFunction<
            Pointer<Utf8> Function(Pointer<Void>, Pointer<Utf8>),
            Pointer<Utf8> Function(Pointer<Void>, Pointer<Utf8>)
          >('mpv_get_property_string'),
      _free = lib
          .lookupFunction<
            Void Function(Pointer<Void>),
            void Function(Pointer<Void>)
          >('mpv_free'),
      _errorString = lib
          .lookupFunction<
            Pointer<Utf8> Function(Int32),
            Pointer<Utf8> Function(int)
          >('mpv_error_string'),
      _destroy = lib
          .lookupFunction<
            Void Function(Pointer<Void>),
            void Function(Pointer<Void>)
          >('mpv_terminate_destroy'),
      _renderCreate = lib
          .lookupFunction<
            Int32 Function(
              Pointer<Pointer<Void>>,
              Pointer<Void>,
              Pointer<_RenderParam>,
            ),
            int Function(
              Pointer<Pointer<Void>>,
              Pointer<Void>,
              Pointer<_RenderParam>,
            )
          >('mpv_render_context_create'),
      _renderUpdate = lib
          .lookupFunction<
            Uint64 Function(Pointer<Void>),
            int Function(Pointer<Void>)
          >('mpv_render_context_update'),
      _render = lib
          .lookupFunction<
            Int32 Function(Pointer<Void>, Pointer<_RenderParam>),
            int Function(Pointer<Void>, Pointer<_RenderParam>)
          >('mpv_render_context_render'),
      _renderFree = lib
          .lookupFunction<
            Void Function(Pointer<Void>),
            void Function(Pointer<Void>)
          >('mpv_render_context_free');

  factory _Libmpv.open(List<String> names) {
    Object? failure;
    for (final name in names) {
      try {
        return _Libmpv(DynamicLibrary.open(name));
      } catch (error) {
        failure = error;
      }
    }
    throw StillDecodeError('no libmpv (${failure ?? 'none to try'})');
  }

  final Pointer<Void> Function() _create;
  final int Function(Pointer<Void>, Pointer<Utf8>, Pointer<Utf8>) _setOption;
  final int Function(Pointer<Void>) _initialize;
  final int Function(Pointer<Void>, Pointer<Pointer<Utf8>>) _command;
  final Pointer<_Event> Function(Pointer<Void>, double) _waitEvent;
  final Pointer<Utf8> Function(Pointer<Void>, Pointer<Utf8>) _getString;
  final void Function(Pointer<Void>) _free;
  final Pointer<Utf8> Function(int) _errorString;
  final void Function(Pointer<Void>) _destroy;
  final int Function(
    Pointer<Pointer<Void>>,
    Pointer<Void>,
    Pointer<_RenderParam>,
  )
  _renderCreate;
  final int Function(Pointer<Void>) _renderUpdate;
  final int Function(Pointer<Void>, Pointer<_RenderParam>) _render;
  final void Function(Pointer<Void>) _renderFree;

  DecodedStill decode(String source, int maxSide) {
    final handle = _create();
    if (handle == nullptr) throw const StillDecodeError("libmpv didn't start");
    var context = nullptr.cast<Void>();
    try {
      using((arena) {
        for (final MapEntry(:key, :value) in _options.entries) {
          _setOption(
            handle,
            key.toNativeUtf8(allocator: arena),
            value.toNativeUtf8(allocator: arena),
          );
        }
      });
      _check(_initialize(handle), 'initialize');
      context = using((arena) {
        final params = arena<_RenderParam>(2);
        params[0]
          ..type = _paramApiType
          ..data = 'sw'.toNativeUtf8(allocator: arena).cast();
        params[1]
          ..type = 0
          ..data = nullptr;
        final out = arena<Pointer<Void>>();
        _check(_renderCreate(out, handle, params), 'render context');
        return out.value;
      });
      return _load(handle, context, source, maxSide);
    } finally {
      if (context != nullptr) _renderFree(context);
      _destroy(handle);
    }
  }

  DecodedStill _load(
    Pointer<Void> handle,
    Pointer<Void> context,
    String source,
    int maxSide,
  ) {
    using((arena) {
      final args = arena<Pointer<Utf8>>(3);
      args[0] = 'loadfile'.toNativeUtf8(allocator: arena);
      args[1] = source.toNativeUtf8(allocator: arena);
      args[2] = nullptr;
      _check(_command(handle, args), 'loadfile');
    });
    final deadline = DateTime.now().add(_deadline);
    while (true) {
      final left = deadline.difference(DateTime.now());
      if (left.isNegative) throw const StillDecodeError('timed out');
      final event = _waitEvent(handle, left.inMilliseconds / 1000).ref;
      if (event.eventId == _eventPlaybackRestart) break;
      if (event.eventId == _eventEndFile) {
        final error = event.data.cast<_EndFile>().ref.error;
        throw StillDecodeError(
          error < 0
              ? "can't open: ${_errorString(error).toDartString()}"
              : "can't open",
        );
      }
      if (event.eventId == _eventShutdown) {
        throw const StillDecodeError('libmpv shut down');
      }
    }
    final width = _intProperty(handle, 'dwidth');
    final height = _intProperty(handle, 'dheight');
    final rotate = _intProperty(handle, 'video-params/rotate') % 360;
    if (width <= 0 || height <= 0) throw const StillDecodeError('no picture');
    final scale = maxSide / (width > height ? width : height);
    final w = scale < 1 ? (width * scale).round().clamp(1, maxSide) : width;
    final h = scale < 1 ? (height * scale).round().clamp(1, maxSide) : height;

    while (_renderUpdate(context) & _updateFrame == 0) {
      if (DateTime.now().isAfter(deadline)) {
        throw const StillDecodeError('timed out');
      }
      final id = _waitEvent(handle, 0.01).ref.eventId;
      if (id == _eventEndFile || id == _eventShutdown) {
        throw const StillDecodeError('ended before its picture');
      }
    }
    return using((arena) {
      final size = arena<Int32>(2)
        ..[0] = w
        ..[1] = h;
      final stride = arena<Size>()..value = w * 4;
      final pixels = malloc<Uint8>(w * h * 4);
      try {
        final params = arena<_RenderParam>(5);
        params[0]
          ..type = _paramSwSize
          ..data = size.cast();
        params[1]
          ..type = _paramSwFormat
          ..data = 'rgba'.toNativeUtf8(allocator: arena).cast();
        params[2]
          ..type = _paramSwStride
          ..data = stride.cast();
        params[3]
          ..type = _paramSwPointer
          ..data = pixels.cast();
        params[4]
          ..type = 0
          ..data = nullptr;
        _check(_render(context, params), 'render');
      } catch (_) {
        malloc.free(pixels);
        rethrow;
      }
      // Freed with the list, once it's been copied out to the caller.
      return DecodedStill(
        w,
        h,
        rotate,
        pixels.asTypedList(w * h * 4, finalizer: malloc.nativeFree),
      );
    });
  }

  int _intProperty(Pointer<Void> handle, String name) => using((arena) {
    final value = _getString(handle, name.toNativeUtf8(allocator: arena));
    if (value == nullptr) return 0;
    final text = value.toDartString();
    _free(value.cast());
    return int.tryParse(text) ?? 0;
  });

  void _check(int status, String what) {
    if (status < 0) {
      throw StillDecodeError('$what: ${_errorString(status).toDartString()}');
    }
  }
}
