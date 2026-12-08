// SPDX-License-Identifier: AGPL-3.0-only

const embedded = [
  "BackgroundRun", "BackgroundTask", "Chapter", "CollectionConnection", "ContentCategoryCount",
  "Credit", "DeviceCodeInfo", "DeviceCommand", "EpgProgramConnection", "Image", "IndexScanRun",
  "LiveTvChannelConnection", "LoginResult", "OptimizingActivity", "PageInfo", "PlaybackDecisionInfo",
  "PlaybackPreferences", "PlaybackReason", "PlaybackSession", "Rating", "RememberedProfile",
  "ScanActivity", "SearchHitConnection", "SearchHitEdge", "Segment", "SegmentFetch", "SegmentSkip", "ServerActivity", "ServerInfo",
  "SmartTranscodeMark", "StreamQuality", "StreamSummary", "SubtitleDelivery", "SubtitleTrack",
  "TrickplayAsset", "TrickplayChapterCue", "TrickplaySheet", "UserData", "WorkConnection",
];

/** @type {import("houdini").ConfigFile} */
export default {
  schemaPath: "../backend/crates/noflex-graphql/tests/snapshots/schema.graphql",
  watchSchema: false,
  runtimeDir: ".houdini",
  include: ["src/lib/graphql/*.gql"],
  defaultCachePolicy: "CacheAndNetwork",
  defaultFragmentMasking: "disable",
  scalars: { DateTime: { type: "string" }, JSON: { type: "any" } },
  types: {
    ...Object.fromEntries(embedded.map((type) => [type, { keys: [] }])),
    UserPreference: { keys: ["key"] },
  },
};
