// SPDX-License-Identifier: AGPL-3.0-only

import AVFoundation
import Flutter
import Mpv
import UIKit

/// Where mpv draws for one player, for the player's whole life: the display
/// layer handed to vo_avfoundation as `wid`, the view holding it, and its
/// picture-in-picture. Screens only borrow the view (PictureView), so
/// minimizing, expanding and the flight between them never touch the output.
@available(iOS 15.0, *)
final class VideoSurface {
  let handle: OpaquePointer
  let host = HostView()
  private(set) lazy var pictureInPicture = PictureInPicture(surface: self, channel: pip)
  private let pip: FlutterMethodChannel
  /// libmpv is only called from here, never from the main thread: the output
  /// waits for the main thread to set up and on every resize.
  let queue: DispatchQueue
  /// The views that want the picture, newest last; it's shown in the newest
  /// one that's in a window.
  private var claims: [WeakPicture] = []
  private var observers: [NSObjectProtocol] = []
  private var videoHidden = false

  init(handle: Int64, pip: FlutterMethodChannel) {
    self.handle = OpaquePointer(bitPattern: Int(handle))!
    self.pip = pip
    queue = DispatchQueue(label: "dev.noflex.mpv.\(handle)", qos: .userInitiated)
  }

  var layer: AVSampleBufferDisplayLayer { host.display }

  /// Gives mpv the layer and the options its AVFoundation output wants.
  func attach(done: @escaping () -> Void) {
    let wid = Int64(Int(bitPattern: Unmanaged.passUnretained(layer).toOpaque()))
    var audio = "avfoundation,audiounit"
    if #available(iOS 26, *) {
      // TrueHD Atmos and DTS:X as spatial audio; it falls back to the rest.
      audio = "spatial," + audio
    }
    #if targetEnvironment(simulator)
      let hwdec = "no"
    #else
      let hwdec = "videotoolbox"
    #endif
    queue.async { [self] in
      var value = wid
      mpv_set_property(handle, "wid", MPV_FORMAT_INT64, &value)
      for (name, value) in [
        ("vo", "avfoundation"),
        // Frames stamped against the host clock, which seeks and stops never
        // move: stamped in media time, a frame after a seek can wait for a
        // timebase that never reaches it.
        ("avfoundation-presentation", "host"),
        // Subtitles in a layer over the video, rather than redrawn into each
        // frame through Core Image, which costs HDR its metadata. PiP shows
        // the display layer alone, so they're composited only there.
        ("avfoundation-composite-osd", "no"),
        ("ao", audio),
        ("hwdec", hwdec),
        ("hwdec-codecs", "all"),
        ("hwdec-software-fallback", "yes"),
        ("target-colorspace-hint", "auto"),
        // media_kit leaves video off until a VideoController attaches.
        ("vid", "auto"),
      ] {
        mpv_set_property_string(handle, name, value)
      }
      DispatchQueue.main.async {
        self.watchApp()
        self.pictureInPicture.prepare()
        done()
      }
    }
  }

  /// The player is going away. mpv still holds the layer until media_kit
  /// destroys it, and lets go of it then.
  func detach() {
    pictureInPicture.tearDown()
    observers.forEach(NotificationCenter.default.removeObserver)
    observers = []
    claims = []
    host.removeFromSuperview()
  }

  /// On only while the version playing is HDR, so an SDR picture isn't dimmed.
  var hdr = false {
    didSet {
      if #available(iOS 17, *) {
        layer.wantsExtendedDynamicRangeContent = hdr
      }
    }
  }

  // MARK: Where the picture is

  func claim(_ view: PictureView) {
    claims.removeAll { $0.view == nil || $0.view === view }
    claims.append(WeakPicture(view: view))
    place()
  }

  func release(_ view: PictureView) {
    claims.removeAll { $0.view == nil || $0.view === view }
    place()
  }

  /// On screen, inline: what PiP needs to start by itself.
  var inline: Bool { host.window != nil }

  private func place() {
    let target = claims.last { $0.view?.window != nil }?.view
    if host.superview !== target {
      CATransaction.begin()
      CATransaction.setDisableActions(true)
      if let target {
        target.insertSubview(host, at: 0)
        host.frame = target.bounds
      } else {
        host.removeFromSuperview()
      }
      CATransaction.commit()
    }
    pictureInPicture.inlineChanged()
  }

  // MARK: The app leaving the screen

  /// VideoToolbox can't decode in the background, and a decoder that tries
  /// fails (-12903) rather than resuming. Unless the picture went to PiP,
  /// video stops while the app is away and the sound plays on.
  private func watchApp() {
    let center = NotificationCenter.default
    observers = [
      center.addObserver(
        forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main
      ) { [weak self] _ in
        guard let self, !self.pictureInPicture.showing else { return }
        self.videoHidden = true
        self.set("vid", "no")
      },
      center.addObserver(
        forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main
      ) { [weak self] _ in
        guard let self, self.videoHidden else { return }
        self.videoHidden = false
        self.set("vid", "auto")
      },
    ]
  }

  func set(_ name: String, _ value: String) {
    queue.async { [handle] in
      mpv_set_property_string(handle, name, value)
    }
  }
}

/// Holds the display layer, and the subtitle layer vo_avfoundation puts beside
/// it, so both move together between screens.
@available(iOS 15.0, *)
final class HostView: UIView {
  let display = AVSampleBufferDisplayLayer()

  init() {
    super.init(frame: .zero)
    isUserInteractionEnabled = false
    backgroundColor = .black
    display.videoGravity = .resizeAspect
    display.backgroundColor = UIColor.black.cgColor
    display.isOpaque = true
    layer.addSublayer(display)
  }

  required init?(coder: NSCoder) { fatalError("not from a coder") }

  override func layoutSubviews() {
    super.layoutSubviews()
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    display.frame = bounds
    CATransaction.commit()
  }
}

@available(iOS 15.0, *)
private struct WeakPicture {
  weak var view: PictureView?
}
