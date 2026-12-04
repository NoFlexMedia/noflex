// swift-tools-version: 5.9
// SPDX-License-Identifier: AGPL-3.0-only
//
// Mpv.xcframework: libmpv, FFmpeg and their libraries in one dynamic
// framework, built LGPL by packaging/darwin. It isn't committed:
// packaging/darwin/fetch-mpv-framework.sh puts this tree's build here, the
// libmpv-ios release CI publishes for it or a local build.

import PackageDescription

let package = Package(
  name: "media_kit_libs_ios_video",
  platforms: [.iOS("15.0")],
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
