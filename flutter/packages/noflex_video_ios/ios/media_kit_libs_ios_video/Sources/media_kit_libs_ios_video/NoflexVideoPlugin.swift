// SPDX-License-Identifier: AGPL-3.0-only
//
// The iOS player's picture: mpv's AVFoundation video output drawing into a
// display layer this plugin owns, shown by Flutter platform views and by the
// system's picture-in-picture. Dart's side is PipService and VideoSurface
// (lib/features/player/video_surface.dart).

import AVFoundation
import Flutter
import UIKit

@available(iOS 15.0, *)
public class NoflexVideoPlugin: NSObject, FlutterPlugin {
  private let pip: FlutterMethodChannel
  /// One per player, by its mpv handle.
  private var surfaces: [Int64: VideoSurface] = [:]
  /// The player PiP and Now Playing follow: the one attached last.
  private weak var current: VideoSurface?
  private let audio = DispatchQueue(label: "dev.noflex.audio-session")

  init(pip: FlutterMethodChannel) {
    self.pip = pip
  }

  public static func register(with registrar: FlutterPluginRegistrar) {
    let video = FlutterMethodChannel(
      name: "dev.noflex.app/video", binaryMessenger: registrar.messenger())
    let pip = FlutterMethodChannel(
      name: "dev.noflex.app/pip", binaryMessenger: registrar.messenger())
    let plugin = NoflexVideoPlugin(pip: pip)
    registrar.addMethodCallDelegate(plugin, channel: video)
    registrar.addMethodCallDelegate(plugin, channel: pip)
    registrar.register(
      PictureFactory(plugin: plugin, messenger: registrar.messenger()),
      withId: "dev.noflex.app/picture")
  }

  func surface(_ handle: Int64) -> VideoSurface? { surfaces[handle] }

  public func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    let handle = (args["handle"] as? NSNumber)?.int64Value
    switch call.method {
    case "attach":
      guard let handle, handle != 0 else { return result(badArgs(call)) }
      let surface = surfaces[handle] ?? VideoSurface(handle: handle, pip: pip)
      surfaces[handle] = surface
      current = surface
      surface.attach { result(nil) }
    case "detach":
      guard let handle else { return result(badArgs(call)) }
      surfaces.removeValue(forKey: handle)?.detach()
      result(nil)
    case "hdr":
      guard let handle else { return result(badArgs(call)) }
      surfaces[handle]?.hdr = args["on"] as? Bool ?? false
      result(nil)
    case "activateAudio":
      // Blocks on the audio server, and libmpv's own activation would cost the
      // start of playback its time; see mpv-build's docs/apple.md.
      audio.async {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .moviePlayback)
        try? session.setActive(true)
        DispatchQueue.main.async { result(nil) }
      }
    case "update":
      current?.pictureInPicture.update(PlaybackState(args))
      result(nil)
    case "enter":
      current?.pictureInPicture.start()
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func badArgs(_ call: FlutterMethodCall) -> FlutterError {
    FlutterError(code: "bad-args", message: "\(call.method): \(String(describing: call.arguments))", details: nil)
  }
}
