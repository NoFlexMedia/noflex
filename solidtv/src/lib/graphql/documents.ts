// SPDX-License-Identifier: AGPL-3.0-only
//
// Every operation the TV sends, typed from the server's schema (`tada.ts`).
// `graphql.test.ts` also validates them against it, as Houdini and Ferry do for
// the other clients.

import { graphql } from "$lib/graphql/tada.js";

const WORK_CARD = graphql(`
fragment WorkCard on Work {
  id
  kind
  parentId
  seriesId
  libraryId
  title
  year
  communityRating
  indexNumber
  indexEnd
  parentIndex
  runtimeMs
  indexing
  images { kind url }
  userData { played positionMs favorite }
}`);

const EDITION = graphql(`
fragment EditionFull on Edition {
  id
  workId
  name
  runtimeMs
  segments { kind source startMs endMs }
  chapters { positionMs title }
  trickplay { intervalMs thumbWidth thumbHeight tileColumns tileRows sheets { index tileCount url } chapterCues { positionMs title } }
}`);

const MEDIA_FILE = graphql(`
fragment MediaFileFull on MediaFile {
  id
  editionId
  path
  partIndex
  sizeBytes
  container
  probe
  subtitleTracks { language codec default forced title srtCompatible }
}`);

const USER_DATA = graphql(`
fragment UserDataFields on UserData { played positionMs favorite }`);

const STREAM_FIELDS = graphql(`
fragment StreamFields on StreamSummary { container videoCodec videoProfile videoLevel bitDepth width height videoRange audioCodec audioChannels bitrateBps }`);

const SESSION_FIELDS = graphql(`
fragment SessionFields on PlaybackSession {
  sessionId
  route
  url
  jobId
  startPositionMs
  adaptive
  qualities { label width height bitrateBps }
  subtitles { index language title forced default url }
  decision {
    plan
    reasons { code description }
    source { ...StreamFields }
    target { ...StreamFields }
    encoder
    audioEncoder
    hardware
    tonemap
  }
}`, [STREAM_FIELDS]);

// ---- session ----------------------------------------------------------------

export const SERVER_INFO = graphql(`query ServerInfo { serverInfo { name version backend isConfigured } }`);

export const LIBRARIES = graphql(`query Libraries { libraries { id name kind } }`);

export const BOOTSTRAP = graphql(`
query Bootstrap {
  viewer { id name username avatarUrl isAdmin hasPin }
  libraries { id name kind }
  contentCategories { category workCount }
  preferences { key value }
  playbackPreferences { quality autoplayNext audioLanguages subtitles subtitleLanguages }
  serverInfo { id localUrls name version backend isConfigured }
}`);

// Who a session is for comes back with it, so it can be kept under their name
// before anything else is asked. Not their picture: its URL is signed for a caller.
const SIGNED_IN = graphql(`fragment SignedIn on LoginResult { token refreshToken user { id name hasPin } }`);

export const LOGIN = graphql(`
mutation Login($username: String!, $password: String!, $client: String!, $device: String!) {
  login(username: $username, password: $password, client: $client, device: $device) { ...SignedIn }
}`, [SIGNED_IN]);

export const LOGOUT = graphql(`mutation Logout { logout }`);

export const CREATE_DEVICE_CODE = graphql(`
mutation CreateDeviceCode($client: String!, $device: String!) {
  createDeviceCode(client: $client, device: $device) { code expiresAt }
}`);

export const POLL_DEVICE_CODE = graphql(`mutation PollDeviceCode($code: String!) { pollDeviceCode(code: $code) { ...SignedIn } }`, [SIGNED_IN]);

export const REMEMBERED_PROFILES = graphql(`query RememberedProfiles($tokens: [String!]!) { rememberedProfiles(refreshTokens: $tokens) { userId name hasPin avatarUrl } }`);

export const LOCK_SESSION = graphql(`mutation LockSession($token: String!) { lockSession(refreshToken: $token) }`);

export const UNLOCK_SESSION = graphql(`mutation UnlockSession($token: String!, $pin: String!) { unlockSession(refreshToken: $token, pin: $pin) { ...SignedIn } }`, [SIGNED_IN]);

export const SET_PREFERENCE = graphql(`mutation SetPreference($key: String!, $value: JSON!) { setPreference(key: $key, value: $value) { key } }`);

export const SET_PLAYBACK_PREFERENCES = graphql(`mutation SetPlaybackPreferences($input: PlaybackPreferencesInput!) { setPlaybackPreferences(input: $input) { quality autoplayNext audioLanguages subtitles subtitleLanguages } }`);

const DEVICE = graphql(`
fragment DeviceFields on Device { id name smartTranscode maxBitrateBps }`);

export const MY_DEVICES = graphql(`query MyDevices { myDevices { ...DeviceFields } }`, [DEVICE]);

const SMART_MARK = graphql(`
fragment SmartMarkFields on SmartTranscodeMark {
  work { ...WorkCard seriesTitle }
  device { id name }
  markedAt
  state
  progress
}`, [WORK_CARD]);

export const WORKS_BY_ID = graphql(`query WorksById($ids: [ID!]!) { worksById(ids: $ids) { ...WorkCard } }`, [WORK_CARD]);

export const MY_SMART_MARKS = graphql(`query MySmartMarks { mySmartTranscodeMarks { ...SmartMarkFields } }`, [SMART_MARK, WORK_CARD]);

export const PREPARED_VERSIONS = graphql(`query PreparedVersions { preparedVersions { id description sizeBytes lastUsedAt work { id title } } }`);

export const SMART_MARKS_FOR_WORK = graphql(`query SmartMarksForWork($work: ID!) { mySmartTranscodeMarks(workId: $work) { device { id } state progress } myDevices { id smartTranscode } }`);

export const MARK_FOR_SMART_TRANSCODING = graphql(`mutation MarkForSmartTranscoding($work: ID!, $device: ID) { markForSmartTranscoding(workId: $work, deviceId: $device) { state } }`);

export const UNMARK_FOR_SMART_TRANSCODING = graphql(`mutation UnmarkForSmartTranscoding($work: ID!, $device: ID) { unmarkForSmartTranscoding(workId: $work, deviceId: $device) { markedAt } }`);

export const UPDATE_DEVICE = graphql(`
mutation UpdateDevice($id: ID!, $smartTranscode: Boolean, $maxBitrateBps: Int, $clearMaxBitrate: Boolean) {
  updateDevice(id: $id, smartTranscode: $smartTranscode, maxBitrateBps: $maxBitrateBps, clearMaxBitrate: $clearMaxBitrate) { ...DeviceFields }
}`, [DEVICE]);

export const REGISTER_DEVICE = graphql(`
mutation RegisterDevice($id: ID!, $name: String!, $client: String, $capabilities: ClientCapabilities!) {
  registerDevice(id: $id, name: $name, client: $client, capabilities: $capabilities) { id }
}`);

// ---- browse -----------------------------------------------------------------

export const HOME = graphql(`
query Home {
  contentCategories { category workCount }
  continueWatching(first: 16) { nodes { ...WorkCard seriesTitle } }
  recentlyAdded(first: 24) { nodes { ...WorkCard overview tagline } }
  recentlyPlayed(first: 16) { nodes { ...WorkCard seriesTitle } }
  recommendations(first: 16) { nodes { ...WorkCard } }
}`, [WORK_CARD]);

export const CATEGORY_SHELVES = graphql(`
query CategoryShelves($category: ContentCategory!) {
  recommendations(category: $category, first: 24) { nodes { ...WorkCard } }
  newlyReleased: works(category: $category, sort: DATE_RELEASED_DESC, first: 24) { nodes { ...WorkCard } }
  recentlyAdded: works(category: $category, sort: DATE_ADDED_DESC, first: 24) { nodes { ...WorkCard } }
}`, [WORK_CARD]);

export const CATEGORY_WORKS = graphql(`
query CategoryWorks($category: ContentCategory!, $after: String) {
  works(category: $category, sort: TITLE_ASC, first: 48, after: $after) {
    nodes { ...WorkCard }
    pageInfo { hasNextPage endCursor }
  }
}`, [WORK_CARD]);

export const LIBRARY_WORKS = graphql(`
query LibraryWorks($library: ID!, $after: String) {
  works(libraryId: $library, sort: TITLE_ASC, first: 48, after: $after) {
    nodes { ...WorkCard }
    pageInfo { hasNextPage endCursor }
  }
}`, [WORK_CARD]);

export const WORK_DETAIL = graphql(`
query WorkDetail($id: ID!) {
  work(id: $id) {
    ...WorkCard
    overview
    tagline
    credits { personId name role character photo { url } }
    tags(namespaces: ["parental", "genre"]) { id namespace display }
    ratings { source name display outOf }
  }
  editions(workId: $id) { ...EditionFull }
}`, [WORK_CARD, EDITION]);

export const WORK_CRUMB = graphql(`query WorkCrumb($id: ID!) { work(id: $id) { ...WorkCard } }`, [WORK_CARD]);

// With bestFor, each part's versions come best for that device first.
export const MEDIA_FILES = graphql(`query MediaFiles($edition: ID!, $bestFor: ClientCapabilities) { mediaFiles(editionId: $edition, bestFor: $bestFor) { ...MediaFileFull } }`, [MEDIA_FILE]);

export const CHILD_PAGE = graphql(`
query ChildPage($library: ID!, $parent: ID!, $after: String) {
  works(libraryId: $library, filter: { parentId: $parent, recursive: false }, sort: TITLE_ASC, first: 60, after: $after) {
    nodes { ...WorkCard overview }
    pageInfo { hasNextPage endCursor }
  }
}`, [WORK_CARD]);

export const SEARCH = graphql(`
query Search($text: String!, $mode: SearchMode!) {
  search(text: $text, mode: $mode, first: 48) {
    edges { node { id work { ...WorkCard seriesTitle } } }
  }
}`, [WORK_CARD]);

export const COLLECTIONS = graphql(`
query Collections($library: ID!, $after: String) {
  collections(libraryId: $library, first: 16, after: $after) {
    nodes { id title items(first: 12) { nodes { ...WorkCard } } }
    pageInfo { hasNextPage endCursor }
  }
}`, [WORK_CARD]);

// ---- playback ---------------------------------------------------------------

export const START_PLAYBACK = graphql(`
mutation StartPlayback($media: ID!, $capabilities: ClientCapabilities!, $subtitle: Int, $start: Int, $audio: Int, $adaptive: Boolean! = false) {
  startPlaybackSession(mediaFileId: $media, capabilities: $capabilities, burnSubtitle: $subtitle, startPositionMs: $start, audioStream: $audio, adaptive: $adaptive) { ...SessionFields }
}`, [SESSION_FIELDS]);

export const STOP_PLAYBACK = graphql(`mutation StopPlayback($session: ID!) { stopPlaybackSession(sessionId: $session) }`);

export const REPORT_PROGRESS = graphql(`
mutation ReportProgress($id: ID!, $position: Int!, $state: PlaybackState!) {
  reportProgress(target: { kind: WORK, id: $id }, positionMs: $position, state: $state) { ...UserDataFields }
}`, [USER_DATA]);

export const SET_FAVORITE = graphql(`
mutation SetFavorite($id: ID!, $favorite: Boolean!) {
  setFavorite(target: { kind: WORK, id: $id }, favorite: $favorite) { ...UserDataFields }
}`, [USER_DATA]);

export const MARK_PLAYED = graphql(`mutation MarkPlayed($id: ID!) { markPlayed(target: { kind: WORK, id: $id }) { ...UserDataFields } }`, [USER_DATA]);
export const MARK_UNPLAYED = graphql(`mutation MarkUnplayed($id: ID!) { markUnplayed(target: { kind: WORK, id: $id }) { ...UserDataFields } }`, [USER_DATA]);

// ---- live TV ----------------------------------------------------------------

export const LIVE_CHANNELS = graphql(`
query LiveChannels {
  liveTvChannels(first: 100) { nodes { id name number logoUrl group enabled } }
}`);

export const LIVE_GUIDE = graphql(`
query LiveGuide($channelIds: [ID!]!, $start: DateTime!, $end: DateTime!) {
  liveTvGuide(channelIds: $channelIds, start: $start, end: $end, first: 400) {
    nodes { id channelId title startAt endAt }
  }
}`);

export const START_LIVE = graphql(`
mutation StartLiveChannel($id: ID!) { startLiveTvChannel(channelId: $id) { ...SessionFields } }`, [SESSION_FIELDS]);

// ---- server status, for administrators --------------------------------------

const SERVER_ACTIVITY_FIELDS = graphql(`
fragment ServerActivityFields on ServerActivity {
  databaseHealthy
  pluginsPaused
  scans { libraryId run { added } }
  streams { id transcoding }
  optimizing { running }
  tasks { run { done stepTotal waitingSince work { id } } }
}`);

// The subscription is the source; the query fills in while the socket is down.
export const SERVER_ACTIVITY = graphql(`query ServerActivity { serverActivity { ...ServerActivityFields } }`, [SERVER_ACTIVITY_FIELDS]);

export const SERVER_ACTIVITY_UPDATES = graphql(`subscription ServerActivityUpdates { serverActivity { ...ServerActivityFields } }`, [SERVER_ACTIVITY_FIELDS]);

// ---- NoFlex Connect -----------------------------------------------------------

export const DEVICE_COMMANDS = graphql(`subscription DeviceCommands($device: ID!) { deviceCommands(deviceId: $device) { kind workId editionId mediaFileId positionMs } }`);

export const REPORT_DEVICE_STATE = graphql(`mutation ReportDeviceState($device: ID!, $playback: DevicePlaybackInput) { reportDeviceState(deviceId: $device, playback: $playback) }`);
