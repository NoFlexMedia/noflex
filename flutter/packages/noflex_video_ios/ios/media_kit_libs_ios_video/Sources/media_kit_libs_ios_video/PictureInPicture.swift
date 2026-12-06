// SPDX-License-Identifier: AGPL-3.0-only

import AVKit
import Flutter
import MediaPlayer
import UIKit

/// What's playing, as PipService says: whether, what may be done to it, and
/// where it was when it said so.
@available(iOS 15.0, *)
struct PlaybackState {
  var playing = false
  var canPause = false
  var canSeek = false
  /// Seconds a skip moves by: the viewer's step.
  var step = 10
  var live = false
  var title: String?
  /// Seconds into the title, at `at` (CACurrentMediaTime).
  var position = 0.0
  var duration = 0.0
  var at = CACurrentMediaTime()

  init() {}

  init(_ args: [String: Any]) {
    playing = args["playing"] as? Bool ?? false
    canPause = args["canPause"] as? Bool ?? false
    canSeek = args["canSeek"] as? Bool ?? false
    step = args["step"] as? Int ?? 10
    live = args["live"] as? Bool ?? false
    title = args["title"] as? String
    position = ((args["position"] as? NSNumber)?.doubleValue ?? 0) / 1000
    duration = ((args["duration"] as? NSNumber)?.doubleValue ?? 0) / 1000
  }

  /// Where it is now, carried on from where it was said to be.
  var now: Double {
    guard playing else { return position }
    let moved = position + CACurrentMediaTime() - at
    return duration > 0 ? min(moved, duration) : moved
  }

  var seekable: Bool { canSeek && !live && duration > 0 }
}

/// The system's picture-in-picture for one surface, and the Now Playing it
/// shares its state with. Its buttons become the actions Android's window
/// sends (PipAction), so PlaybackService handles both alike.
@available(iOS 15.0, *)
final class PictureInPicture: NSObject {
  private weak var surface: VideoSurface?
  private let channel: FlutterMethodChannel
  private var controller: AVPictureInPictureController?
  private var state = PlaybackState()
  /// Opened back up into the app, rather than closed.
  private var restored = false
  /// Starting or up: video keeps decoding while the app is away.
  private(set) var showing = false
  private var ticker: Timer?
  private let nowPlaying = NowPlaying()

  init(surface: VideoSurface, channel: FlutterMethodChannel) {
    self.surface = surface
    self.channel = channel
  }

  func prepare() {
    guard controller == nil, let surface,
      AVPictureInPictureController.isPictureInPictureSupported()
    else { return }
    let source = AVPictureInPictureController.ContentSource(
      sampleBufferDisplayLayer: surface.layer, playbackDelegate: self)
    let controller = AVPictureInPictureController(contentSource: source)
    controller.delegate = self
    self.controller = controller
    inlineChanged()
    nowPlaying.attach { [weak self] action in self?.send(action) }
  }

  func tearDown() {
    ticker?.invalidate()
    ticker = nil
    if showing { controller?.stopPictureInPicture() }
    controller?.delegate = nil
    controller = nil
    nowPlaying.detach()
  }

  func update(_ next: PlaybackState) {
    state = next
    controller?.requiresLinearPlayback = !next.seekable
    inlineChanged()
    controller?.invalidatePlaybackState()
    nowPlaying.show(next)
  }

  /// Leaving the app starts picture-in-picture only while something plays and
  /// its picture is on screen.
  func inlineChanged() {
    controller?.canStartPictureInPictureAutomaticallyFromInline =
      state.playing && (surface?.inline ?? false)
  }

  func start() {
    guard let controller, controller.isPictureInPicturePossible else { return }
    controller.startPictureInPicture()
  }

  private func send(_ action: String) {
    channel.invokeMethod("action", arguments: action)
  }

  private func composite(_ on: Bool) {
    surface?.set("avfoundation-pip-composite-osd", on ? "yes" : "no")
  }
}

@available(iOS 15.0, *)
extension PictureInPicture: AVPictureInPictureControllerDelegate {
  func pictureInPictureControllerWillStartPictureInPicture(
    _ controller: AVPictureInPictureController
  ) {
    showing = true
    restored = false
    // The window shows the display layer alone, without the subtitle layer
    // beside it, so subtitles go into the frames meanwhile.
    composite(true)
    channel.invokeMethod("changed", arguments: true)
    // The layer's clock runs on while paused, so the window's time would run
    // on with it; anchoring it again every second holds it still enough.
    ticker = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
      guard let self, !self.state.playing else { return }
      self.controller?.invalidatePlaybackState()
    }
  }

  func pictureInPictureController(
    _ controller: AVPictureInPictureController,
    failedToStartPictureInPictureWithError error: Error
  ) {
    stopped(dismissed: false)
  }

  func pictureInPictureControllerDidStopPictureInPicture(
    _ controller: AVPictureInPictureController
  ) {
    stopped(dismissed: !restored)
  }

  func pictureInPictureController(
    _ controller: AVPictureInPictureController,
    restoreUserInterfaceForPictureInPictureStopWithCompletionHandler completion:
      @escaping (Bool) -> Void
  ) {
    restored = true
    completion(true)
  }

  private func stopped(dismissed: Bool) {
    guard showing else { return }
    showing = false
    restored = false
    ticker?.invalidate()
    ticker = nil
    composite(false)
    if dismissed { channel.invokeMethod("dismissed", arguments: nil) }
    channel.invokeMethod("changed", arguments: false)
  }
}

@available(iOS 15.0, *)
extension PictureInPicture: AVPictureInPictureSampleBufferPlaybackDelegate {
  func pictureInPictureController(
    _ controller: AVPictureInPictureController, setPlaying playing: Bool
  ) {
    guard state.canPause, playing != state.playing else {
      return controller.invalidatePlaybackState()
    }
    send("toggle")
  }

  /// In the layer's own time: vo_avfoundation stamps frames against the host
  /// clock (avfoundation-presentation=host), so the title started that far
  /// before the layer's now.
  func pictureInPictureControllerTimeRangeForPlayback(
    _ controller: AVPictureInPictureController
  ) -> CMTimeRange {
    guard state.seekable, let timebase = surface?.layer.controlTimebase else {
      return CMTimeRange(start: .negativeInfinity, duration: .positiveInfinity)
    }
    let now = CMTimebaseGetTime(timebase)
    let start = CMTimeSubtract(now, CMTime(seconds: state.now, preferredTimescale: 1000))
    return CMTimeRange(start: start, duration: CMTime(seconds: state.duration, preferredTimescale: 1000))
  }

  func pictureInPictureControllerIsPlaybackPaused(
    _ controller: AVPictureInPictureController
  ) -> Bool {
    !state.playing
  }

  func pictureInPictureController(
    _ controller: AVPictureInPictureController,
    didTransitionToRenderSize newRenderSize: CMVideoDimensions
  ) {}

  /// iOS picks the window's skip interval and the number on its buttons, and
  /// has no API to set them. Only the direction is used: PlaybackService
  /// skips by the viewer's step, the number Now Playing shows.
  func pictureInPictureController(
    _ controller: AVPictureInPictureController,
    skipByInterval skipInterval: CMTime,
    completion completionHandler: @escaping () -> Void
  ) {
    if state.seekable { send(skipInterval.seconds < 0 ? "back" : "forward") }
    completionHandler()
  }
}

/// The lock screen's and Control Center's view of what's playing, and their
/// buttons.
@available(iOS 15.0, *)
private final class NowPlaying {
  private var targets: [(MPRemoteCommand, Any)] = []
  /// Whose info is up, so a player going away doesn't clear the next one's.
  private static weak var owner: NowPlaying?

  func attach(_ act: @escaping (String) -> Void) {
    let center = MPRemoteCommandCenter.shared()
    let commands: [(MPRemoteCommand, String)] = [
      (center.togglePlayPauseCommand, "toggle"),
      (center.skipBackwardCommand, "back"),
      (center.skipForwardCommand, "forward"),
    ]
    for (command, action) in commands {
      targets.append(
        (
          command,
          command.addTarget { _ in
            act(action)
            return .success
          }
        ))
    }
    // Play and pause only when they'd change something.
    targets.append(
      (
        center.playCommand,
        center.playCommand.addTarget { [weak self] _ in
          if self?.playing == false { act("toggle") }
          return .success
        }
      ))
    targets.append(
      (
        center.pauseCommand,
        center.pauseCommand.addTarget { [weak self] _ in
          if self?.playing == true { act("toggle") }
          return .success
        }
      ))
    center.changePlaybackPositionCommand.isEnabled = false
    Self.owner = self
  }

  private var playing = false

  func show(_ state: PlaybackState) {
    playing = state.playing
    let center = MPRemoteCommandCenter.shared()
    for command in [center.togglePlayPauseCommand, center.playCommand, center.pauseCommand] {
      command.isEnabled = state.canPause
    }
    center.skipBackwardCommand.isEnabled = state.seekable
    center.skipForwardCommand.isEnabled = state.seekable
    // Now Playing draws the number it's given; a skip sends only its
    // direction, which PlaybackService moves by the same step.
    let step = [NSNumber(value: state.step)]
    if center.skipForwardCommand.preferredIntervals != step {
      center.skipBackwardCommand.preferredIntervals = step
      center.skipForwardCommand.preferredIntervals = step
    }
    var info: [String: Any] = [
      MPNowPlayingInfoPropertyPlaybackRate: state.playing ? 1.0 : 0.0,
      MPNowPlayingInfoPropertyDefaultPlaybackRate: 1.0,
      MPNowPlayingInfoPropertyIsLiveStream: state.live,
      MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.video.rawValue,
    ]
    if let title = state.title { info[MPMediaItemPropertyTitle] = title }
    if !state.live {
      info[MPMediaItemPropertyPlaybackDuration] = state.duration
      info[MPNowPlayingInfoPropertyElapsedPlaybackTime] = state.now
    }
    Self.owner = self
    MPNowPlayingInfoCenter.default().nowPlayingInfo = info
  }

  func detach() {
    for (command, target) in targets { command.removeTarget(target) }
    targets = []
    if Self.owner === self {
      MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
    }
  }
}
