// SPDX-License-Identifier: AGPL-3.0-only

/** @type {import("houdini").ConfigFile} */
export default {
  // The server's committed SDL snapshot, so every document is validated
  // against the real API at build time.
  schemaPath: "../backend/crates/noflex-graphql/tests/snapshots/schema.graphql",
  url: "/graphql",
  watchSchema: false,
  runtimeDir: ".houdini",
  // Paint whatever the cache holds, then refresh it: instant back/forward
  // navigation without serving stale data for long.
  defaultCachePolicy: "CacheAndNetwork",
  // Fragments are shared selections; components read plain data.
  defaultFragmentMasking: "disable",
  scalars: {
    DateTime: { type: "string" },
    JSON: { type: "any" },
  },
  // Types without an `id`. Ones keyed here are normalised across queries;
  // the rest (UserData, …) are embedded in their parent, which is the only
  // place they're addressable. A connection's nodes need a field named
  // `id` whatever their keys: Infinite paging drops every existing edge whose
  // node's `id` matches a new one's, and missing ones match.
  types: {
    UserPreference: { keys: ["userId", "key"] },
    UserRestrictions: { keys: ["userId"] },
    ExternalIdentity: { keys: ["pluginId", "subject"] },
    PluginLink: { keys: ["pluginId"] },
    PhotoAnalysisModel: { keys: ["name"] },
    PluginOverrideEntry: { keys: ["pluginId", "hook", "workKind"] },
    PhotoAsset: { keys: ["workId"] },
    PhotoLibrary: { keys: ["libraryId"] },
    PhotoPolicy: { keys: ["userId"] },
    AlbumMember: { keys: ["albumId", "userId"] },
    PartnerShare: { keys: ["ownerId", "partnerId"] },
    PhotoPlace: { keys: ["tagId"] },
    WatchlistItem: { keys: ["key"] },
  },
  plugins: {
    "houdini-svelte": { static: true, forceRunesMode: true },
  },
};
