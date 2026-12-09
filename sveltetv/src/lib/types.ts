// SPDX-License-Identifier: AGPL-3.0-only
//
// What the client reads from the API. The shapes the documents fetch come from
// them, typed from the schema by Houdini; the rest are what the app builds from
// answers, or narrower views of them that hand-built values fill in.

import type { BOOTSTRAP, CATEGORY_WORKS, MEDIA_FILES, WORK_CRUMB, WORK_DETAIL } from "$lib/graphql/documents.js";
import type { ResultOf, VariablesOf } from "$lib/graphql/document.js";
import type { StreamQuality } from "$quality";

type DetailWork = NonNullable<ResultOf<typeof WORK_DETAIL>["work"]>;
/** A work as a card shows it, with whatever else the page it came from asked for. */
export type Work = NonNullable<ResultOf<typeof WORK_CRUMB>["work"]> & Partial<Pick<DetailWork, "overview" | "tagline" | "tags" | "credits" | "ratings" | "externalIds">> & { seriesTitle?: string | null; musicAlbum?: { artistCredit: string; albumType?: string | null; compilation?: boolean; originalYear?: number | null } | null; musicTrack?: { artistCredit: string; hasLyrics?: boolean; artists?: readonly { role: string; artist: { id: string; title: string } }[] } | null };
export type Image = Work["images"][number];
export type UserData = NonNullable<Work["userData"]>;
export type IndexingStage = NonNullable<Work["indexing"]>;
export type Edition = ResultOf<typeof WORK_DETAIL>["editions"][number];
export type Segment = Edition["segments"][number];
export type SegmentKind = Segment["kind"];
export type Trickplay = NonNullable<Edition["trickplay"]>;
export type MediaFile = ResultOf<typeof MEDIA_FILES>["mediaFiles"][number];
export type SubtitleTrack = MediaFile["subtitleTracks"][number];
export type ContentCategory = VariablesOf<typeof CATEGORY_WORKS>["category"];
export type Library = ResultOf<typeof BOOTSTRAP>["libraries"][number];
export type Viewer = ResultOf<typeof BOOTSTRAP>["viewer"];
/** Someone signed in on this TV, as "Who's watching?" draws them. */
export interface Profile {
  id: string;
  name: string;
  hasPin: boolean;
  avatarUrl: string | null;
  /** The server no longer knows their session here: choosing them means signing in again. */
  signedOut: boolean;
}
export interface ServerInfo { id?: string; localUrls?: string[]; name: string; version: string; backend: string; isConfigured: boolean }
export interface Connection<T> { nodes: readonly T[]; pageInfo?: { hasNextPage: boolean; endCursor?: string | null } }
/** `offsetMs`: how far the viewer shifts the track, later when positive. */
export interface SubtitleDelivery { index: number; language?: string | null; title?: string | null; forced: boolean; default: boolean; url: string; offsetMs: number }
export interface PlaybackSession {
  sessionId: string;
  route: string;
  url: string;
  jobId?: string | null;
  startPositionMs?: number;
  subtitles?: SubtitleDelivery[];
  decision?: PlaybackDecision | null;
  /** The ladder this file is offered at, best first, for the quality picker. */
  qualities?: StreamQuality[];
  /** `url` is a ladder the player adapts along. */
  adaptive?: boolean;
}
export interface StreamSummary {
  container?: string | null;
  videoCodec?: string | null;
  videoProfile?: string | null;
  videoLevel?: number | null;
  bitDepth?: number | null;
  width?: number | null;
  height?: number | null;
  videoRange?: string | null;
  audioCodec?: string | null;
  audioChannels?: number | null;
  bitrateBps?: number | null;
}
export interface PlaybackDecision {
  plan: string;
  reasons: { code: string; description: string }[];
  source: StreamSummary;
  target: StreamSummary;
  encoder?: string | null;
  audioEncoder?: string | null;
  hardware: boolean;
  tonemap: boolean;
}
export interface Device {
  id: string;
  name: string;
  smartTranscode: boolean;
  maxBitrateBps?: number | null;
}
export type SmartMarkState = "WAITING" | "PREPARING" | "READY" | "NOT_NEEDED" | "TOO_LARGE" | "NO_DEVICES" | "NO_SPACE" | "FAILED" | "DISABLED";
export interface SmartMark {
  work: Work;
  device?: { id: string; name: string } | null;
  markedAt: string;
  state: SmartMarkState;
  progress: number;
}

export interface PreparedVersion {
  id: string;
  description: string;
  sizeBytes?: number | null;
  lastUsedAt?: string | null;
  work?: { id: string; title: string } | null;
}

import type { DISCOVER_HOME, DISCOVER_TITLE, MY_REQUESTS, NOTIFICATIONS, WATCHLIST } from "$lib/graphql/documents.js";
/** A title from a discovery provider, in the library or not. */
export type DiscoverItem = ResultOf<typeof DISCOVER_HOME>["movies"]["items"][number];
export type DiscoverTitle = ResultOf<typeof DISCOVER_TITLE>["discoverTitle"];
export type DiscoverSeason = DiscoverTitle["seasons"][number];
/** Where a request is, as a card or a title page shows it. */
export type RequestChip = NonNullable<DiscoverItem["request"]>;
export type MediaRequest = ResultOf<typeof MY_REQUESTS>["myRequests"]["edges"][number]["node"];
export type WatchlistItem = ResultOf<typeof WATCHLIST>["watchlist"][number];
export type Notification = ResultOf<typeof NOTIFICATIONS>["notifications"]["nodes"][number];
