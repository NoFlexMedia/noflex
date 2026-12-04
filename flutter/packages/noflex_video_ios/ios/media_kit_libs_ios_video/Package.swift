// swift-tools-version: 5.9
// SPDX-License-Identifier: AGPL-3.0-only
//
// Mpv.xcframework: libmpv, FFmpeg and their libraries in one dynamic
// framework, built LGPL by packaging/darwin. It isn't committed:
// packaging/darwin/fetch-mpv-framework.sh puts this tree's build here, the
// libmpv-ios release CI publishes for it or a local build.
//
// It needs iOS 15, as the app and the framework do, but says 12.0:
// media_kit_video declares iOS 9 and links this package's Mpv product, and
// Xcode 26 refuses a product whose package asks more than the target linking
// it ("requires minimum platform version 15.0 ... but this target supports
// 12.0"). The sources mark the rest with @available(iOS 15.0, *) instead.

import PackageDescription

let package = Package(
  name: "media_kit_libs_ios_video",
  platforms: [.iOS("12.0")],
  products: [
    .library(name: "media-kit-libs-ios-video", targets: ["media_kit_libs_ios_video"]),
    .library(name: "Mpv", targets: ["Mpv"]),
  ],
  targets: [
    .binaryTarget(name: "Mpv", path: "Mpv.xcframework"),
    .target(
      name: "media_kit_libs_ios_video",
      dependencies: ["Mpv"],
      resources: [.process("PrivacyInfo.xcprivacy")]
    ),
  ]
)
