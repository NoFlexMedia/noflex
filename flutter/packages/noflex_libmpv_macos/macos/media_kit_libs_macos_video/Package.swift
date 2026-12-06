// swift-tools-version: 5.9
// SPDX-License-Identifier: AGPL-3.0-only
//
// Mpv.xcframework: libmpv with FFmpeg and its libraries linked in, one
// universal dynamic framework from libmpv-builds. It isn't committed:
// packaging/libmpv/fetch.sh puts the release packaging/libmpv/prebuilt.lock
// pins here, or a local build.
//
// It needs macOS 11, as the framework does (the app needs 12), but says 10.9:
// media_kit_video declares 10.9 and links this package's Mpv product, and Xcode
// refuses a product whose package asks more than the target linking it, as with
// packages/noflex_video_ios.

import PackageDescription

let package = Package(
  name: "media_kit_libs_macos_video",
  platforms: [.macOS("10.9")],
  products: [
    .library(name: "media-kit-libs-macos-video", targets: ["media_kit_libs_macos_video"]),
    .library(name: "Mpv", targets: ["Mpv"]),
  ],
  targets: [
    .binaryTarget(name: "Mpv", path: "Mpv.xcframework"),
    .target(
      name: "media_kit_libs_macos_video",
      dependencies: ["Mpv"],
      resources: [.process("PrivacyInfo.xcprivacy")]
    ),
  ]
)
