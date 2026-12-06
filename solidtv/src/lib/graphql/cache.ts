// SPDX-License-Identifier: AGPL-3.0-only
//
// How graphcache normalizes the TV's answers: which types are entities, and what a
// mutation's result changes. Entities are keyed by `id` unless listed here.

import { cacheExchange, type KeyingConfig, type UpdateResolver } from "@urql/exchange-graphcache";
import { graphql, type ResultOf } from "$lib/graphql/tada.js";

// Values with no identity of their own, stored inside whatever holds them.
const embedded = () => null;

const keys: KeyingConfig = {
  BackgroundRun: embedded,
  BackgroundTask: embedded,
  Chapter: embedded,
  CollectionConnection: embedded,
  ContentCategoryCount: embedded,
  // One person can be credited twice on a title, as director and writer.
  Credit: embedded,
  DeviceCodeInfo: embedded,
  DeviceCommand: embedded,
  EpgProgramConnection: embedded,
  Image: embedded,
  IndexScanRun: embedded,
  LiveTvChannelConnection: embedded,
  LoginResult: embedded,
  OptimizingActivity: embedded,
  PageInfo: embedded,
  PlaybackDecisionInfo: embedded,
  PlaybackPreferences: embedded,
  PlaybackReason: embedded,
  PlaybackSession: embedded,
  Rating: embedded,
  RememberedProfile: embedded,
  ScanActivity: embedded,
  SearchHitConnection: embedded,
  SearchHitEdge: embedded,
  Segment: embedded,
  ServerActivity: embedded,
  // Has an id, but `ServerInfo` is asked for before sign-in without it.
  ServerInfo: embedded,
  SmartTranscodeMark: embedded,
  StreamQuality: embedded,
  StreamSummary: embedded,
  SubtitleDelivery: embedded,
  SubtitleTrack: embedded,
  TrickplayAsset: embedded,
  TrickplayChapterCue: embedded,
  TrickplaySheet: embedded,
  UserData: embedded,
  UserPreference: (data) => (typeof data.key === "string" ? data.key : null),
  WorkConnection: embedded,
};

const WORK_USER_DATA = graphql(`fragment WorkUserData on Work { id userData { played positionMs favorite } }`);

// A play-state mutation answers with the `UserData` alone, which has no id: put it
// on the work it targeted, so every list and page showing that work redraws.
const writeUserData: UpdateResolver = (result, args, cache, info) => {
  const target = args.target as { kind?: string; id?: string } | undefined;
  const userData = result[info.fieldName] as ResultOf<typeof WORK_USER_DATA>["userData"] | undefined;
  if (target?.kind !== "WORK" || !target.id || !userData) return;
  cache.writeFragment(WORK_USER_DATA, { id: target.id, userData });
};

// Marking a series or season marks what's in it, on the server. Its lists of seasons and
// episodes, and what each of those has played, are read again rather than shown as before.
const writeMark: UpdateResolver = (result, args, cache, info) => {
  writeUserData(result, args, cache, info);
  const target = (args.target as { id?: string } | undefined)?.id;
  if (!target) return;
  for (const field of cache.inspectFields("Query")) {
    const parent = (field.arguments?.filter as { parentId?: unknown } | undefined)?.parentId;
    if (field.fieldName !== "works" || typeof parent !== "string") continue;
    if (parent !== target && cache.resolve({ __typename: "Work", id: parent }, "parentId") !== target) continue;
    const list = cache.resolve("Query", field.fieldName, field.arguments ?? undefined);
    const nodes = typeof list === "string" ? cache.resolve(list, "nodes") : null;
    if (Array.isArray(nodes)) for (const node of nodes) if (typeof node === "string") cache.invalidate(node, "userData");
    cache.invalidate("Query", field.fieldName, field.arguments ?? undefined);
  }
};

export const normalizedCache = () => cacheExchange({
  keys,
  updates: {
    Mutation: {
      markPlayed: writeMark,
      markUnplayed: writeMark,
      setFavorite: writeUserData,
      reportProgress: writeUserData,
    },
  },
});
