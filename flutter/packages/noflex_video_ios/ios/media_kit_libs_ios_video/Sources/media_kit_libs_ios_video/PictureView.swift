// SPDX-License-Identifier: AGPL-3.0-only

import Flutter
import UIKit

/// The platform view a PlayerPicture draws: a frame the surface's picture moves
/// into while it's the newest one on screen. Corners are rounded here rather
/// than by a Flutter clip, which platform views clip and hit-test badly.
@available(iOS 15.0, *)
final class PictureView: UIView {
  private weak var surface: VideoSurface?

  init(surface: VideoSurface?, radius: CGFloat) {
    self.surface = surface
    super.init(frame: .zero)
    isUserInteractionEnabled = false
    backgroundColor = .black
    clipsToBounds = true
    layer.cornerCurve = .continuous
    layer.cornerRadius = radius
  }

  required init?(coder: NSCoder) { fatalError("not from a coder") }

  override func didMoveToWindow() {
    super.didMoveToWindow()
    if window != nil {
      surface?.claim(self)
    } else {
      surface?.release(self)
    }
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    for view in subviews { view.frame = bounds }
    CATransaction.commit()
  }

  func setRadius(_ radius: CGFloat) {
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    layer.cornerRadius = radius
    CATransaction.commit()
  }
}

@available(iOS 15.0, *)
final class PictureFactory: NSObject, FlutterPlatformViewFactory {
  private weak var plugin: NoflexVideoPlugin?
  private let messenger: FlutterBinaryMessenger

  init(plugin: NoflexVideoPlugin, messenger: FlutterBinaryMessenger) {
    self.plugin = plugin
    self.messenger = messenger
  }

  func createArgsCodec() -> FlutterMessageCodec & NSObjectProtocol {
    FlutterStandardMessageCodec.sharedInstance()
  }

  func create(
    withFrame frame: CGRect, viewIdentifier viewId: Int64, arguments args: Any?
  ) -> FlutterPlatformView {
    let args = args as? [String: Any] ?? [:]
    let handle = (args["handle"] as? NSNumber)?.int64Value ?? 0
    let radius = (args["radius"] as? NSNumber)?.doubleValue ?? 0
    return Picture(
      view: PictureView(surface: plugin?.surface(handle), radius: radius),
      id: viewId, messenger: messenger)
  }
}

/// A picture's own channel carries its corner radius, which the flight between
/// the full player and the mini one animates.
@available(iOS 15.0, *)
private final class Picture: NSObject, FlutterPlatformView {
  private let picture: PictureView
  private let channel: FlutterMethodChannel

  init(view: PictureView, id: Int64, messenger: FlutterBinaryMessenger) {
    picture = view
    channel = FlutterMethodChannel(
      name: "dev.noflex.app/picture/\(id)", binaryMessenger: messenger)
    super.init()
    channel.setMethodCallHandler { [weak view] call, result in
      if call.method == "radius", let radius = call.arguments as? NSNumber {
        view?.setRadius(radius.doubleValue)
      }
      result(nil)
    }
  }

  deinit {
    channel.setMethodCallHandler(nil)
  }

  func view() -> UIView { picture }
}
