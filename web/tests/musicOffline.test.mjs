// SPDX-License-Identifier: AGPL-3.0-only

import { test } from "node:test";
import assert from "node:assert/strict";
import { servesQuality } from "../../lib/ts/music/delivery.ts";
import { appendToJournal, evictions, offlineLibrary, planRefresh, replayJournal, searchLibrary, stationInput, stationTracks, tracksOf } from "../src/lib/music/offline/plan.ts";

const source = (key, kind, trackIds) => ({ key, kind, id: key.split(":")[1], title: key, subtitle: "", input: {}, trackIds, addedAt: 0, refreshedAt: null, smart: false });

test("a refresh follows albums, artists and playlists, never a station", () => {
  const sources = [source("playlist:p", "playlist", ["a", "b"]), source("station:1", "station", ["s1", "s2"])];
  const plan = planRefresh(sources, new Map([["playlist:p", ["a", "c"]], ["station:1", ["x"]]]), new Set(["a", "b", "s1", "s2"]), new Set(), 5);
  assert.deepEqual(plan.fetch, ["c"], "a track new to the playlist is fetched");
  assert.deepEqual(plan.drop, ["b"], "one it lost goes");
  assert.deepEqual(plan.sources[1].trackIds, ["s1", "s2"], "the station stays as heard");
  assert.equal(plan.sources[0].refreshedAt, 5);
});

test("a source that couldn't be read keeps its tracks, and a failed download is fetched again", () => {
  const sources = [source("album:x", "album", ["a", "b"])];
  const plan = planRefresh(sources, new Map(), new Set(["a", "b"]), new Set(["b"]));
  assert.deepEqual(plan.fetch, ["b"]);
  assert.deepEqual(plan.drop, []);
  assert.deepEqual(plan.sources[0].trackIds, ["a", "b"]);
});

test("a track two sources hold stays while either does", () => {
  const plan = planRefresh([source("album:x", "album", ["a"]), source("playlist:p", "playlist", ["a"])], new Map([["album:x", []]]), new Set(["a"]));
  assert.deepEqual(plan.drop, []);
});

test("a station keeps tracks until they last as long as asked", () => {
  const tracks = [{ runtimeMs: 60_000 }, { runtimeMs: 60_000 }, { runtimeMs: null }, { runtimeMs: 60_000 }];
  assert.equal(stationTracks(tracks, 100_000).length, 2);
  assert.equal(stationTracks(tracks, 120_000).length, 2, "reaching the length exactly is enough");
  assert.equal(stationTracks(tracks, 300_000).length, 3, "an unknown length counts as a typical song’s");
});

test("a listen journals as its first report, the latest and its end", () => {
  let journal = [];
  const add = (entry) => (journal = appendToJournal(journal, { kind: "progress", workId: "t", at: 0, ...entry }));
  add({ state: "PLAYING", positionMs: 0 });
  add({ state: "PLAYING", positionMs: 10_000 });
  add({ state: "PLAYING", positionMs: 20_000 });
  add({ state: "STOPPED", positionMs: 30_000 });
  assert.deepEqual(journal.map((entry) => entry.positionMs), [0, 20_000, 30_000]);
  add({ state: "PLAYING", positionMs: 0 });
  assert.equal(journal.length, 4, "a second listen of the same track starts its own");
});

test("a favorite or rating replaces the last of the same work, not an earlier one", () => {
  let journal = [];
  const add = (entry) => (journal = appendToJournal(journal, { workId: "a", at: 0, ...entry }));
  add({ kind: "rating", rating: 4 });
  add({ kind: "rating", rating: 8 });
  assert.deepEqual(journal.map((entry) => entry.rating), [8]);
  add({ kind: "favorite", favorite: true });
  add({ kind: "rating", rating: null });
  assert.deepEqual(journal.map((entry) => entry.kind), ["rating", "favorite", "rating"]);
});

test("the journal replays in order, waits on what can't be sent, and leaves a gap after each listen", async () => {
  const journal = [
    { kind: "progress", workId: "a", at: 0, state: "PLAYING" },
    { kind: "progress", workId: "a", at: 1, state: "STOPPED" },
    { kind: "favorite", workId: "b", at: 2, favorite: true },
    { kind: "rating", workId: "c", at: 3, rating: 6 },
  ];
  const sent = [];
  const times = [];
  await replayJournal(() => journal[0] ?? null, async (entry) => {
    if (entry.kind === "rating") return false;
    sent.push(`${entry.workId}:${entry.state ?? entry.kind}`);
    times.push(Date.now());
    return true;
  }, (entry) => { journal.splice(journal.indexOf(entry), 1); }, 30);
  assert.deepEqual(sent, ["a:PLAYING", "a:STOPPED", "b:favorite"]);
  assert.equal(journal.length, 1, "the rating waits");
  assert.ok(times[2] - times[1] >= 25, "the next report waits out the gap after a STOPPED");
});

test("the cache lets the least recently played go first, never what's kept", () => {
  const entries = [{ id: "old", bytes: 40, usedAt: 1 }, { id: "playing", bytes: 40, usedAt: 2 }, { id: "new", bytes: 40, usedAt: 3 }];
  assert.deepEqual(evictions(entries, 100), ["old"]);
  assert.deepEqual(evictions(entries, 80, new Set(["old"])), ["playing"]);
  assert.deepEqual(evictions(entries, 500), []);
});

test("a cached copy serves its own tier and worse", () => {
  assert.ok(servesQuality("ORIGINAL", "OVERKILL"));
  assert.ok(servesQuality("OVERKILL", "HIGH"));
  assert.ok(!servesQuality("OVERKILL", "ORIGINAL"));
  assert.ok(!servesQuality("HIGH", "OVERKILL"));
  assert.ok(!servesQuality("unknown", "MINIMUM"));
  assert.ok(!servesQuality("ORIGINAL", "unknown"));
  assert.ok(servesQuality("HIGH", "HIGH"));
  assert.ok(!servesQuality("LOW", "HIGH"));
});

const track = (id, title, album, extra = {}) => ({
  id,
  state: "done",
  track: { id, title, parentIndex: extra.disc ?? 1, indexNumber: extra.number ?? 1, musicTrack: { artistCredit: album.artist, artists: [{ role: "MAIN", artist: { id: album.artistId, title: album.artist } }] } },
  album,
  ...extra,
});

test("what's kept lays out by album and artist, whole tracks only, and searches by title, artist and album", () => {
  const blue = { id: "al1", title: "Blue", artist: "Lila Moon", artistId: "ar1", year: 2020, images: [] };
  const grey = { id: "al2", title: "Grey", artist: "Lila Moon", artistId: "ar1", year: 2023, images: [] };
  const stored = [
    track("t2", "Second", blue, { number: 2 }),
    track("t1", "First", blue, { number: 1 }),
    track("t3", "Other", grey),
    { ...track("t4", "Not yet", grey), state: "queued" },
  ];
  const playlist = source("playlist:p", "playlist", ["t3", "t4", "t1"]);
  const library = offlineLibrary(stored, [source("album:al1", "album", ["t1", "t2"]), playlist]);
  assert.deepEqual(library.albums.map((album) => [album.title, album.tracks.map((each) => each.id)]), [["Blue", ["t1", "t2"]], ["Grey", ["t3"]]]);
  assert.deepEqual(library.artists.map((artist) => [artist.name, artist.albums.map((album) => album.title)]), [["Lila Moon", ["Grey", "Blue"]]]);
  assert.deepEqual(library.lists.map((list) => list.key), ["playlist:p"]);
  assert.deepEqual(tracksOf(library, playlist).map((each) => each.id), ["t3", "t1"], "in the playlist's order, without what isn't here");
  assert.deepEqual(searchLibrary(library, "grey").tracks.map((each) => each.id), ["t3"], "by album");
  assert.equal(searchLibrary(library, "lila").albums.length, 2, "by artist");
  assert.deepEqual(searchLibrary(library, "FIRST").tracks.map((each) => each.id), ["t1"], "by title, ignoring case");
});

test("a playing station is kept from its stored source, made an input again", () => {
  assert.deepEqual(stationInput({ progress: {}, radio: { kind: "time_travel", seed: null, value: "1990" } }), { radio: { kind: "TIME_TRAVEL", value: "1990" } });
  assert.deepEqual(stationInput(JSON.stringify({ radio: { kind: "artist", seed: "a1", seeds: [] } })), { radio: { kind: "ARTIST", seed: "a1" } });
  assert.deepEqual(stationInput({ adventure: { from: "x", to: "y" } }), { adventure: { from: "x", to: "y" } });
  assert.deepEqual(stationInput({ sage: "rainy jazz" }), { sage: "rainy jazz" });
  assert.equal(stationInput({ album: "a" }), null);
});
