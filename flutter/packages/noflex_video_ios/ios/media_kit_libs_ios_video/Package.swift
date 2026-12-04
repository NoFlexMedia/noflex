// swift-tools-version: 5.9
// SPDX-License-Identifier: AGPL-3.0-only
//
// Mpv.xcframework: libmpv, FFmpeg and their libraries in one dynamic
// framework, built LGPL by packaging/darwin. A local build next to this file
// (`just release libmpv-ios` puts one here) takes the place of the release.

import Foundation
import PackageDescription

let release = "https://github.com/NoFlexMedia/noflex/releases/download/libmpv-ios-77703aa89847/Mpv.xcframework.zip"
let checksum = "4de4ceb5911877a547564f38d8f251ec7cfc42b59ed04a2cb7844e5f33678486"

let here = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let local = FileManager.default.fileExists(
  atPath: here.appendingPathComponent("Mpv.xcframework").path)

let package = Package(
  name: "media_kit_libs_ios_video",
  platforms: [.iOS("15.0")],
  products: [
    .library(name: "media-kit-libs-ios-video", targets: ["media_kit_libs_ios_video"]),
    .library(name: "Mpv", targets: ["Mpv"]),
  ],
  targets: [
    local
      ? .binaryTarget(name: "Mpv", path: "Mpv.xcframework")
      : .binaryTarget(name: "Mpv", url: release, checksum: checksum),
    .target(
      name: "media_kit_libs_ios_video",
      dependencies: ["Mpv"],
      resources: [.process("PrivacyInfo.xcprivacy")]
    ),
  ]
)
