// SPDX-License-Identifier: AGPL-3.0-only

import { goto, invalidateAll } from "$app/navigation";
import {
  ApproveTabCodeStore,
  BootstrapStore,
  cache,
  CompleteExternalLoginStore,
  CompleteIdentityLinkStore,
  CreateTabCodeStore,
  LibrariesStore,
  LogoutStore,
  PhotoAccessStore,
  RedeemTabCodeStore,
  ServerInfoStore,
} from "$houdini";
import { deviceName, takeExternalCallback } from "$lib/api.js";
import { forgetDeviceOf, registerThisDevice, useDeviceOf } from "$lib/device.js";
import { offline } from "$lib/music/offline/offline.svelte.js";
import { keptAccounts, type KeptAccount } from "$lib/music/offline/store.js";
import { deactivateServer, setLinkedServers, type LinkedServer } from "$lib/servers.svelte.js";
import { syncWatchState } from "$lib/sync.js";
import { request } from "$lib/graphql.js";
import { onLiveRefused } from "$lib/live.js";
import { answerTabs, askApproval, findSignedInTab } from "$lib/tabs.js";
import { ApiError, isConnectionError } from "$refresh";
import { clearSession, hasSession, onSessionExpired, saveSession, SessionExpiredError, tabReady, type SessionResult } from "$lib/tokens.js";
import { DEFAULT_PLAYBACK_PREFERENCES, type PlaybackPreferences } from "$player";
import { toast } from "$lib/ui.svelte.js";

/** Preference key: list libraries in the navigation alongside content types. */
export const SHOW_LIBRARIES_KEY = "browse.showLibraries";

/** Preference key: the viewer's named browse filters. */
export const SAVED_FILTERS_KEY = "browse.savedFilters";

export interface SavedFilter { name: string; rules: string }

/** Preference key: the order a library's grid or a category's Browse All was last put in. */
export const sortKey = (scope: { library?: string; category?: string }) => (scope.library ? `browse.sort.library.${scope.library}` : `browse.sort.category.${scope.category}`);
const SORT_KEY_PREFIX = "browse.sort.";

/** Preference key: how far an administrator has come through the setup guide (`$lib/setup.svelte.ts`). */
export const SETUP_GUIDE_KEY = "admin.setupGuide";

/**
 * `resetting`: the server is erasing itself back to first-run setup. `gone`:
 * the viewer just deleted their own account.
 */
export type Phase = "boot" | "error" | "setup" | "auth" | "app" | "resetting" | "gone";

export const app = $state({
  phase: "boot" as Phase,
  server: null as any,
  viewer: null as any,
  playbackPrefs: DEFAULT_PLAYBACK_PREFERENCES as PlaybackPreferences,
  /** The viewer's own arrangement of the navigation (`$lib/navigation.svelte.ts`). */
  navigation: { order: [] as string[], hidden: [] as string[] },
  libraries: [] as any[],
  /** `contentCategories` rows: what the viewer has anything to browse in. */
  categories: [] as { category: string; workCount: number }[],
  showLibraries: false,
  savedFilters: [] as SavedFilter[],
  /** Each place's remembered `SortOrder`, by its `sortKey`. */
  sorts: {} as Record<string, string>,
  /**
   * The viewer's own Photos library, or null with whether they may create
   * one, and whether anyone shares photos with them; Photos shows in the
   * navigation when any holds.
   */
  photos: { libraryId: null as string | null, canCreate: false, shared: false },
  /** The setup guide's steps this viewer has seen, and whether they finished it. */
  setup: { seen: [] as string[], finished: false },
  error: "",
  authError: "",
  /**
   * The page opened while the server was away, for someone whose music is
   * kept here: only that music works until the server answers again.
   */
  offline: false,
  /** Accounts with music kept in this browser, offered when the server can't be reached and this tab has no session. */
  keptAccounts: [] as KeptAccount[],
});

/**
 * Who this tab is signed in as, kept with its session so a reload while the
 * server is away still knows whose music to open. Not a credential.
 */
const OFFLINE_KEY = "noflex.offlineIdentity";

interface SavedIdentity { identity: KeptAccount; viewer: any; server: any; navigation: { order: string[]; hidden: string[] } }

function identityOf(viewer: any, server: any): KeptAccount {
  return { account: `${server?.id || location.origin}:${viewer.id}`, server: { id: server?.id ?? "", name: server?.name ?? "", version: server?.version ?? "", backend: server?.backend ?? "" }, viewer: { id: viewer.id, username: viewer.username, name: viewer.name ?? null } };
}

function saveIdentity(saved: SavedIdentity): void {
  try { sessionStorage.setItem(OFFLINE_KEY, JSON.stringify(saved)); } catch { /* a reload while away shows the error instead */ }
}

function savedIdentity(): SavedIdentity | null {
  try { return JSON.parse(sessionStorage.getItem(OFFLINE_KEY) ?? "null"); } catch { return null; }
}

/** Open the app with only `saved`'s kept music, the server being away. */
function enterOffline(saved: SavedIdentity): void {
  app.viewer = saved.viewer;
  app.server = saved.server;
  app.navigation = saved.navigation ?? app.navigation;
  // Music is all there is until the server's back.
  app.categories = [{ category: "MUSIC", workCount: 1 }];
  app.offline = true;
  app.authError = "";
  app.phase = "app";
  void offline.attach(saved.identity, { booted: true });
  const path = location.pathname;
  if (!path.startsWith("/music") && !path.startsWith("/works/")) void goto("/music", { replaceState: true });
}

/** Listen to what `account` kept here, from a tab with no session of its own while the server is away. */
export function listenOffline(account: KeptAccount): void {
  enterOffline({ identity: account, viewer: { id: account.viewer.id, username: account.viewer.username, name: account.viewer.name, isAdmin: false, avatarUrl: null }, server: { ...account.server }, navigation: app.navigation });
}

// The server answering again after the page opened without it: start properly.
// Set once every module has run: `offline` reaches this module back through
// `media` and `playback`, and whichever of the two loads first sees the
// other half made.
queueMicrotask(() => { offline.whenBack = () => { if (app.offline) void start(); }; });

// Mirrors the cached library list; library mutations write through the
// cache, so every view reading `app.libraries` follows along.
let unwatchLibraries = () => {};
async function watchLibraries(): Promise<void> {
  unwatchLibraries();
  const store = new LibrariesStore();
  unwatchLibraries = store.subscribe((result) => { if (result.data) app.libraries = [...result.data.libraries]; });
  await store.fetch();
}

function signedOut(authError: string): void {
  unwatchLibraries();
  offline.detach();
  app.offline = false;
  try { sessionStorage.removeItem(OFFLINE_KEY); } catch { /* gone with the tab */ }
  cache.reset();
  app.viewer = null;
  useDeviceOf(null);
  app.libraries = [];
  app.categories = [];
  app.photos = { libraryId: null, canCreate: false, shared: false };
  app.showLibraries = false;
  app.savedFilters = [];
  app.sorts = {};
  deactivateServer();
  setLinkedServers([]);
  app.authError = authError;
  app.phase = "auth";
}

onSessionExpired((error) => {
  // A server being set up has no accounts, so whatever session just ended
  // was left from before, and the setup screen stands.
  if (app.phase === "setup") return;
  signedOut(error.reason === "reused"
    ? `${error.message} Sign in again, and change your password if that wasn’t you.`
    : "Your session expired. Sign in again to continue.");
  void followReset();
});

onLiveRefused(() => {
  clearSession();
  signedOut("Your session expired. Sign in again to continue.");
  void followReset();
});

answerTabs(
  () => app.phase === "app" && hasSession(),
  async (code) => (await request(new ApproveTabCodeStore(), { code }, { metadata: { ownServer: true } })).authorizeDeviceCode,
);

/** Sign in as the person in `tab`, with a session of this tab's own. */
async function adoptTab(tab: string | null): Promise<boolean> {
  if (!tab) return false;
  try {
    const options = { metadata: { noRefresh: true, ownServer: true } };
    const { code } = (await request(new CreateTabCodeStore(), { device: deviceName() }, options)).createDeviceCode;
    if (!(await askApproval(tab, code))) return false;
    const session = (await request(new RedeemTabCodeStore(), { code }, options)).pollDeviceCode;
    if (!session) return false;
    saveSession(session);
    return true;
  } catch {
    return false;
  }
}

const RESET_POLL_MS = 2000;
let awaitingReset = false;

async function serverInfo() {
  return (await request(new ServerInfoStore(), {}, { metadata: { noRefresh: true, ownServer: true } })).serverInfo;
}

/**
 * Wait out the server erasing itself, then start over, which lands on setup.
 * It restarts on the way, so not answering is part of it.
 */
async function awaitReset(): Promise<void> {
  app.phase = "resetting";
  if (awaitingReset) return;
  awaitingReset = true;
  try {
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, RESET_POLL_MS));
      try { if (!(await serverInfo()).resetting) break; } catch { /* restarting */ }
    }
  } finally {
    awaitingReset = false;
  }
  await start();
}

/** Everyone's session ends when the server is erased: say that's why. */
async function followReset(): Promise<void> {
  try { if ((await serverInfo()).resetting) await awaitReset(); } catch { /* the sign-in screen stands */ }
}

/**
 * The viewer's account is gone: sign out and forget what this browser kept for
 * them. When it was the last administrator's, the server is erasing every
 * account it held, this browser's other ones included.
 */
export function accountDeleted(serverErased: boolean): void {
  forgetDeviceOf(serverErased ? "everyone" : app.viewer.id);
  void offline.forget();
  clearSession();
  signedOut("");
  if (serverErased) void awaitReset();
  else app.phase = "gone";
}

interface PhotoAccessData {
  viewer: { isAdmin: boolean };
  photoLibrary: { libraryId: string } | null;
  photoPolicy: { canCreateLibrary: boolean };
  sharedPhotoAlbums: readonly { access: string }[];
  photoPartners: { incoming: readonly unknown[] };
}

const photoAccess = (data: PhotoAccessData) => ({
  libraryId: data.photoLibrary?.libraryId ?? null,
  canCreate: data.viewer.isAdmin || data.photoPolicy.canCreateLibrary,
  shared: data.sharedPhotoAlbums.some((album) => album.access !== "OWNER") || data.photoPartners.incoming.length > 0,
});

const PHOTO_ACCESS_EVERY_MS = 30_000;
let photoAccessAt = 0;

/**
 * Nothing announces a first album or library shared with the viewer, a
 * library they made in another tab, or an administrator letting them keep
 * one, and Photos shows in the navigation only for those. So it's read again
 * whenever the tab comes back into view, at most every half a minute.
 */
async function refreshPhotoAccess(): Promise<void> {
  if (app.phase !== "app" || document.hidden || Date.now() - photoAccessAt < PHOTO_ACCESS_EVERY_MS) return;
  photoAccessAt = Date.now();
  try {
    const data = await request(new PhotoAccessStore(), {}, { metadata: { ownServer: true } });
    if (app.phase === "app") app.photos = photoAccess(data);
  } catch { /* what showed stands */ }
}

if (typeof document !== "undefined") {
  document.addEventListener("visibilitychange", () => void refreshPhotoAccess());
  window.addEventListener("focus", () => void refreshPhotoAccess());
}

// A page opened directly on a linked server's title or library has already
// activated it by now, so everything about the session says which server it means.
export async function bootstrap(): Promise<void> {
  try {
    const data = await request(new BootstrapStore(), {}, { metadata: { ownServer: true } });
    app.viewer = data.viewer;
    useDeviceOf(data.viewer.id);
    app.server = data.serverInfo;
    app.categories = [...data.contentCategories];
    app.photos = photoAccess(data);
    photoAccessAt = Date.now();
    setLinkedServers(data.linkedServers as LinkedServer[]);
    app.showLibraries = data.preferences.some((item: { key: string; value: unknown }) => item.key === SHOW_LIBRARIES_KEY && item.value === true);
    const saved = data.preferences.find((item: { key: string; value: unknown }) => item.key === SAVED_FILTERS_KEY)?.value;
    const seenFilters = new Set<string>();
    app.savedFilters = Array.isArray(saved)
      ? saved.filter((item): item is SavedFilter => {
          if (typeof item?.name !== "string" || typeof item?.rules !== "string") return false;
          if (seenFilters.has(item.name)) return false;
          seenFilters.add(item.name);
          return true;
        })
      : [];
    app.sorts = Object.fromEntries(data.preferences.flatMap((item: { key: string; value: unknown }) => (item.key.startsWith(SORT_KEY_PREFIX) && typeof item.value === "string" ? [[item.key, item.value]] : [])));
    const setup = data.preferences.find((item: { key: string; value: unknown }) => item.key === SETUP_GUIDE_KEY)?.value as { seen?: unknown; finished?: unknown } | undefined;
    app.setup = { seen: Array.isArray(setup?.seen) ? setup.seen.filter((key): key is string => typeof key === "string") : [], finished: setup?.finished === true };
    app.playbackPrefs = data.playbackPreferences;
    app.navigation = { order: [...data.navigationPreferences.order], hidden: [...data.navigationPreferences.hidden] };
    await watchLibraries();
    app.authError = "";
    app.offline = false;
    app.phase = "app";
    const identity = identityOf(data.viewer, data.serverInfo);
    saveIdentity({ identity, viewer: data.viewer, server: data.serverInfo, navigation: app.navigation });
    void offline.attach(identity);
    void registerThisDevice();
    void syncWatchState();
  } catch (cause) {
    // An unreachable server is not a sign-out; `start` shows a retry.
    if (!(cause instanceof ApiError) && !(cause instanceof SessionExpiredError)) throw cause;
    if (cause instanceof SessionExpiredError) return;
    clearSession();
    app.viewer = null;
    app.authError = cause.message;
    app.phase = "auth";
  }
}

/**
 * Adopt a freshly issued session. Route loads that ran without one left
 * their queries idle, so they run again now.
 */
export async function signIn(result: SessionResult): Promise<void> {
  saveSession(result);
  await bootstrap();
  if (app.phase === "app") await invalidateAll();
}

export async function start(): Promise<void> {
  app.phase = "boot";
  app.error = "";
  try {
    await tabReady();
    // Asked alongside the server, so a tab with nobody to ask doesn't wait longer.
    const signedInTab = hasSession() ? null : findSignedInTab();
    app.server = await serverInfo();
    if (app.server.resetting) { await awaitReset(); return; }
    if (!app.server.isConfigured) {
      // Nobody can be signed in to a server with no accounts: a session this
      // tab kept predates a reset, and a route loading with it would end it
      // and turn setup into sign-in.
      clearSession();
      app.phase = "setup";
      return;
    }
    const callback = takeExternalCallback();
    if (callback?.kind === "login") {
      try {
        const data = await request(new CompleteExternalLoginStore(), { code: callback.code, nonce: callback.nonce, device: deviceName() }, { metadata: { noRefresh: true, ownServer: true } });
        await signIn(data.completeExternalLogin);
      } catch (cause) {
        app.authError = cause instanceof Error ? cause.message : String(cause);
        app.phase = "auth";
      }
      return;
    }
    const adopted = !hasSession() && await adoptTab(await signedInTab);
    if (!hasSession()) { app.phase = "auth"; return; }
    await bootstrap();
    // Route loads ran before there was a session, and left their queries idle.
    if (adopted && (app.phase as Phase) === "app") await invalidateAll();
    if (callback?.kind === "link" && (app.phase as Phase) === "app") {
      try {
        const linked = (await request(new CompleteIdentityLinkStore(), { code: callback.code, nonce: callback.nonce }, { metadata: { ownServer: true } })).completeExternalIdentityLink;
        toast(`${linked.displayName || linked.pluginId} is now linked to your account.`, "success");
      } catch (cause) {
        toast(cause instanceof Error ? cause.message : String(cause), "error");
      }
    }
  } catch (cause) {
    const message = cause instanceof Error ? cause.message : String(cause);
    // Away, someone whose music is kept here can still listen to it.
    const saved = isConnectionError(message) && hasSession() ? savedIdentity() : null;
    if (saved && keptAccounts().some((entry) => entry.account === saved.identity.account)) { enterOffline(saved); return; }
    app.keptAccounts = isConnectionError(message) && !hasSession() ? keptAccounts() : [];
    app.error = message;
    app.phase = "error";
  }
}

export async function logout(): Promise<void> {
  // Music kept here is theirs: it goes with them, once what waited for the server is told.
  await offline.forget();
  try { await request(new LogoutStore(), {}, { metadata: { noRefresh: true, ownServer: true } }); } catch { /* signing out locally regardless */ }
  clearSession();
  signedOut("");
}
