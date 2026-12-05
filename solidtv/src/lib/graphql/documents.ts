// SPDX-License-Identifier: AGPL-3.0-only
//
// Every operation the TV sends. `graphql.test.ts` validates them against the
// server's committed SDL snapshot, as Houdini and Ferry do for the other clients.

import { gql } from "$lib/graphql.js";

const WORK_CARD = `
fragment WorkCard on Work {
  id
  kind
  parentId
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
}`;

const EDITION = `
fragment EditionFull on Edition {
  id
  workId
  name
  runtimeMs
  segments { kind source startMs endMs }
  chapters { positionMs title }
  trickplay { intervalMs thumbWidth thumbHeight tileColumns tileRows sheets { index tileCount url } chapterCues { positionMs title } }
}`;

const MEDIA_FILE = `
fragment MediaFileFull on MediaFile {
  id
  editionId
  path
  partIndex
  sizeBytes
  container
  probe
  subtitleTracks { language codec default forced title srtCompatible }
}`;

const USER_DATA = `
fragment UserDataFields on UserData { played positionMs favorite }`;

const SESSION_FIELDS = `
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
}
fragment StreamFields on StreamSummary { container videoCodec videoProfile videoLevel bitDepth width height videoRange audioCodec audioChannels bitrateBps }`;

// ---- session ----------------------------------------------------------------

export const SERVER_INFO = `query ServerInfo { serverInfo { name version backend isConfigured } }`;

export const LIBRARIES = `query Libraries { libraries { id name kind } }`;

export const BOOTSTRAP = `
query Bootstrap {
  viewer { id name username avatarUrl isAdmin hasPin }
  libraries { id name kind }
  contentCategories { category workCount }
  preferences { key value }
  playbackPreferences { quality autoplayNext audioLanguages subtitles subtitleLanguages }
  serverInfo { id localUrls name version backend isConfigured }
}`;

// Who a session is for comes back with it, so it can be kept under their name
// before anything else is asked. Not their picture: its URL is signed for a caller.
const SIGNED_IN = `token refreshToken user { id name hasPin }`;

export const LOGIN = `
mutation Login($username: String!, $password: String!, $client: String!, $device: String!) {
  login(username: $username, password: $password, client: $client, device: $device) { ${SIGNED_IN} }
}`;

export const LOGOUT = `mutation Logout { logout }`;

export const CREATE_DEVICE_CODE = `
mutation CreateDeviceCode($client: String!, $device: String!) {
  createDeviceCode(client: $client, device: $device) { code expiresAt }
}`;

export const POLL_DEVICE_CODE = `mutation PollDeviceCode($code: String!) { pollDeviceCode(code: $code) { ${SIGNED_IN} } }`;

export const REMEMBERED_PROFILES = `query RememberedProfiles($tokens: [String!]!) { rememberedProfiles(refreshTokens: $tokens) { userId name hasPin avatarUrl } }`;

export const LOCK_SESSION = `mutation LockSession($token: String!) { lockSession(refreshToken: $token) }`;

export const UNLOCK_SESSION = `mutation UnlockSession($token: String!, $pin: String!) { unlockSession(refreshToken: $token, pin: $pin) { ${SIGNED_IN} } }`;

export const SET_PREFERENCE = `mutation SetPreference($key: String!, $value: JSON!) { setPreference(key: $key, value: $value) { key } }`;

export const SET_PLAYBACK_PREFERENCES = `mutation SetPlaybackPreferences($input: PlaybackPreferencesInput!) { setPlaybackPreferences(input: $input) { quality autoplayNext audioLanguages subtitles subtitleLanguages } }`;

const DEVICE = `
fragment DeviceFields on Device { id name smartTranscode maxBitrateBps }`;

export const MY_DEVICES = gql(`query MyDevices { myDevices { ...DeviceFields } }`, DEVICE);

const SMART_MARK = `
fragment SmartMarkFields on SmartTranscodeMark {
  work { ...WorkCard }
  device { id name }
  markedAt
  state
  progress
}`;

export const WORKS_BY_ID = gql(`query WorksById($ids: [ID!]!) { worksById(ids: $ids) { ...WorkCard } }`, WORK_CARD);

export const MY_SMART_MARKS = gql(`query MySmartMarks { mySmartTranscodeMarks { ...SmartMarkFields } }`, SMART_MARK, WORK_CARD);

export const PREPARED_VERSIONS = `query PreparedVersions { preparedVersions { id description sizeBytes lastUsedAt work { id title } } }`;

export const SMART_MARKS_FOR_WORK = `query SmartMarksForWork($work: ID!) { mySmartTranscodeMarks(workId: $work) { device { id } state progress } myDevices { smartTranscode } }`;

export const MARK_FOR_SMART_TRANSCODING = `mutation MarkForSmartTranscoding($work: ID!, $device: ID) { markForSmartTranscoding(workId: $work, deviceId: $device) { state } }`;

export const UNMARK_FOR_SMART_TRANSCODING = `mutation UnmarkForSmartTranscoding($work: ID!, $device: ID) { unmarkForSmartTranscoding(workId: $work, deviceId: $device) { markedAt } }`;

export const UPDATE_DEVICE = gql(`
mutation UpdateDevice($id: ID!, $smartTranscode: Boolean, $maxBitrateBps: Int, $clearMaxBitrate: Boolean) {
  updateDevice(id: $id, smartTranscode: $smartTranscode, maxBitrateBps: $maxBitrateBps, clearMaxBitrate: $clearMaxBitrate) { ...DeviceFields }
}`, DEVICE);

export const REGISTER_DEVICE = `
mutation RegisterDevice($id: ID!, $name: String!, $client: String, $capabilities: ClientCapabilities!) {
  registerDevice(id: $id, name: $name, client: $client, capabilities: $capabilities) { id }
}`;

// ---- browse -----------------------------------------------------------------

export const HOME = gql(`
query Home {
  contentCategories { category workCount }
  continueWatching(first: 16) { nodes { ...WorkCard seriesTitle } }
  recentlyAdded(first: 24) { nodes { ...WorkCard overview tagline } }
  recentlyPlayed(first: 16) { nodes { ...WorkCard seriesTitle } }
  recommendations(first: 16) { nodes { ...WorkCard } }
}`, WORK_CARD);

export const CATEGORY_SHELVES = gql(`
query CategoryShelves($category: ContentCategory!) {
  recommendations(category: $category, first: 24) { nodes { ...WorkCard } }
  newlyReleased: works(category: $category, sort: DATE_RELEASED_DESC, first: 24) { nodes { ...WorkCard } }
  recentlyAdded: works(category: $category, sort: DATE_ADDED_DESC, first: 24) { nodes { ...WorkCard } }
}`, WORK_CARD);

export const CATEGORY_WORKS = gql(`
query CategoryWorks($category: ContentCategory!, $after: String) {
  works(category: $category, sort: TITLE_ASC, first: 48, after: $after) {
    nodes { ...WorkCard }
    pageInfo { hasNextPage endCursor }
  }
}`, WORK_CARD);

export const LIBRARY_WORKS = gql(`
query LibraryWorks($library: ID!, $after: String) {
  works(libraryId: $library, sort: TITLE_ASC, first: 48, after: $after) {
    nodes { ...WorkCard }
    pageInfo { hasNextPage endCursor }
  }
}`, WORK_CARD);

export const WORK_DETAIL = gql(`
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
}`, WORK_CARD, EDITION);

export const WORK_CRUMB = gql(`query WorkCrumb($id: ID!) { work(id: $id) { ...WorkCard } }`, WORK_CARD);

// With bestFor, each part's versions come best for that device first.
export const MEDIA_FILES = gql(`query MediaFiles($edition: ID!, $bestFor: ClientCapabilities) { mediaFiles(editionId: $edition, bestFor: $bestFor) { ...MediaFileFull } }`, MEDIA_FILE);

export const CHILD_PAGE = gql(`
query ChildPage($library: ID!, $parent: ID!, $after: String) {
  works(libraryId: $library, filter: { parentId: $parent, recursive: false }, sort: TITLE_ASC, first: 60, after: $after) {
    nodes { ...WorkCard overview }
    pageInfo { hasNextPage endCursor }
  }
}`, WORK_CARD);

export const SEARCH = gql(`
query Search($text: String!, $mode: SearchMode!) {
  search(text: $text, mode: $mode, first: 48) {
    edges { node { id work { ...WorkCard seriesTitle } } }
  }
}`, WORK_CARD);

export const COLLECTIONS = gql(`
query Collections($library: ID!, $after: String) {
  collections(libraryId: $library, first: 16, after: $after) {
    nodes { id title items(first: 12) { nodes { ...WorkCard } } }
    pageInfo { hasNextPage endCursor }
  }
}`, WORK_CARD);

// ---- playback ---------------------------------------------------------------

export const START_PLAYBACK = gql(`
mutation StartPlayback($media: ID!, $capabilities: ClientCapabilities!, $subtitle: Int, $start: Int, $audio: Int, $adaptive: Boolean! = false) {
  startPlaybackSession(mediaFileId: $media, capabilities: $capabilities, burnSubtitle: $subtitle, startPositionMs: $start, audioStream: $audio, adaptive: $adaptive) { ...SessionFields }
}`, SESSION_FIELDS);

export const STOP_PLAYBACK = `mutation StopPlayback($session: ID!) { stopPlaybackSession(sessionId: $session) }`;

export const REPORT_PROGRESS = gql(`
mutation ReportProgress($id: ID!, $position: Int!, $state: PlaybackState!) {
  reportProgress(target: { kind: WORK, id: $id }, positionMs: $position, state: $state) { ...UserDataFields }
}`, USER_DATA);

export const SET_FAVORITE = gql(`
mutation SetFavorite($id: ID!, $favorite: Boolean!) {
  setFavorite(target: { kind: WORK, id: $id }, favorite: $favorite) { ...UserDataFields }
}`, USER_DATA);

export const MARK_PLAYED = gql(`mutation MarkPlayed($id: ID!) { markPlayed(target: { kind: WORK, id: $id }) { ...UserDataFields } }`, USER_DATA);
export const MARK_UNPLAYED = gql(`mutation MarkUnplayed($id: ID!) { markUnplayed(target: { kind: WORK, id: $id }) { ...UserDataFields } }`, USER_DATA);

// ---- live TV ----------------------------------------------------------------

export const LIVE_CHANNELS = `
query LiveChannels {
  liveTvChannels(first: 100) { nodes { id name number logoUrl group enabled } }
}`;

export const LIVE_GUIDE = `
query LiveGuide($channelIds: [ID!]!, $start: DateTime!, $end: DateTime!) {
  liveTvGuide(channelIds: $channelIds, start: $start, end: $end, first: 400) {
    nodes { id channelId title startAt endAt }
  }
}`;

export const START_LIVE = gql(`
mutation StartLiveChannel($id: ID!) { startLiveTvChannel(channelId: $id) { ...SessionFields } }`, SESSION_FIELDS);

// ---- server status, for administrators --------------------------------------

const SERVER_ACTIVITY_FIELDS = `
fragment ServerActivityFields on ServerActivity {
  databaseHealthy
  pluginsPaused
  scans { libraryId run { added } }
  streams { id transcoding }
  optimizing { running }
  tasks { run { done stepTotal waitingSince work { id } } }
}`;

// The subscription is the source; the query fills in while the socket is down.
export const SERVER_ACTIVITY = gql(`query ServerActivity { serverActivity { ...ServerActivityFields } }`, SERVER_ACTIVITY_FIELDS);

export const SERVER_ACTIVITY_UPDATES = gql(`subscription ServerActivityUpdates { serverActivity { ...ServerActivityFields } }`, SERVER_ACTIVITY_FIELDS);

// ---- NoFlex Connect -----------------------------------------------------------

export const DEVICE_COMMANDS = `subscription DeviceCommands($device: ID!) { deviceCommands(deviceId: $device) { kind workId editionId mediaFileId positionMs } }`;

export const REPORT_DEVICE_STATE = `mutation ReportDeviceState($device: ID!, $playback: DevicePlaybackInput) { reportDeviceState(deviceId: $device, playback: $playback) }`;
