// SPDX-License-Identifier: AGPL-3.0-only

import { test } from "node:test";
import assert from "node:assert/strict";
import { albumsFilter, browseFilter, browseRadio, browseValues, editionGroups, labelHref } from "../../lib/ts/music/browse.ts";
import { MUSIC_SLEEP_FADE_MS, musicSleepVolume, SleepTimer } from "../../lib/ts/music/sleep.ts";
import { draftFromStored, draftInput, ruleSummary } from "../../lib/ts/music/smart.ts";

/** A sleep timer on a hand-moved clock, its host recording what it was told. */
function rig(track = { itemId: 7, leftMs: 120_000 }) {
  let now = 1_000_000;
  const seen = { fades: [], expired: 0, playing: true, track };
  const timer = new SleepTimer({
    playing: () => seen.playing,
    track: () => seen.track,
    fade: (gain) => seen.fades.push(gain),
    expire: () => { seen.expired++; },
    changed: () => {},
  }, () => now);
  return { timer, seen, advance: (ms) => { now += ms; timer.tick(); } };
}

test("a minutes timer fades over the last ten seconds, then pauses once", () => {
  const { timer, seen, advance } = rig();
  timer.set({ minutes: 15 });
  advance(15 * 60_000 - MUSIC_SLEEP_FADE_MS / 2);
  assert.equal(seen.fades.at(-1), 0.5, "halfway through the fade");
  assert.equal(seen.expired, 0);
  advance(MUSIC_SLEEP_FADE_MS);
  assert.equal(seen.expired, 1);
  assert.equal(seen.fades.at(-1), 1, "the volume comes back for the next play");
  assert.equal(timer.sleep, null);
  advance(1000);
  assert.equal(seen.expired, 1, "a spent timer doesn't pause again");
  timer.set(null);
});

test("a paused minutes timer stands still", () => {
  const { timer, seen, advance } = rig();
  timer.set({ minutes: 15 });
  seen.playing = false;
  advance(10 * 60_000);
  seen.playing = true;
  assert.equal(Math.round(timer.leftMs() / 60_000), 15, "ten paused minutes cost nothing");
  timer.set(null);
});

test("an end-of-track timer follows its track, and runs out once the queue moves past it", () => {
  const { timer, seen, advance } = rig({ itemId: 7, leftMs: 60_000 });
  timer.set("track");
  assert.deepEqual(timer.sleep, { kind: "track", itemId: 7 });
  seen.track = { itemId: 7, leftMs: 2_500 };
  advance(250);
  assert.equal(seen.fades.at(-1), musicSleepVolume(2_500));
  seen.track = { itemId: 8, leftMs: 200_000 };
  advance(250);
  assert.equal(seen.expired, 1, "the next track never plays out loud");
});

test("browse values read as the browse pages list them", () => {
  const facets = [
    { facet: "GENRE", values: [{ value: "rock", label: "Rock", workCount: 3 }, { value: "jazz", label: "Jazz", workCount: 9 }] },
    { facet: "YEARS", values: [{ value: "1990-1999", label: "1990–1999", workCount: 4 }, { value: "2010-2019", label: "2010–2019", workCount: 1 }] },
  ];
  assert.deepEqual(browseValues(facets, "genre").map((each) => each.value), ["jazz", "rock"], "most common first");
  assert.deepEqual(browseValues(facets, "decade").map((each) => each.label), ["2010s", "1990s"], "newest decade first");
  assert.deepEqual(browseValues(facets, "mood"), []);
  assert.deepEqual(browseFilter("decade", "1990-1999"), { kinds: ["ALBUM"], rules: { rules: [{ facet: "YEARS", values: ["1990-1999"] }] } });
  assert.deepEqual(browseRadio("decade", "1990-1999"), { kind: "DECADE", value: "1990" });
  assert.deepEqual(browseRadio("mood", "calm"), { kind: "MOOD", value: "calm" });
  assert.deepEqual(browseRadio("label", "Warp Records"), { kind: "LABEL", value: "Warp Records" });
  assert.deepEqual(browseFilter("label", "Warp Records"), { kinds: ["ALBUM"], rules: { rules: [{ facet: "LABEL", values: ["Warp Records"] }] } });
  assert.equal(labelHref("Warp / Bleep"), "/music/browse/label/Warp%20%2F%20Bleep", "a label is one path segment");
  assert.deepEqual(albumsFilter("ep,single").rules.rules[0].values, ["ep", "single"]);
  assert.deepEqual(albumsFilter(""), { kinds: ["ALBUM"] });
});

test("an artist's editions of one release list once, the earliest standing for them", () => {
  const album = (id, title, year, editionKeys) => ({ id, title, year, musicAlbum: { editionKeys } });
  const albums = [
    album("deluxe", "Rumours (Super Deluxe)", 2013, ["title:a:rumours"]),
    album("tusk", "Tusk", 1979, ["title:a:tusk"]),
    album("original", "Rumours", 1977, ["group:rg", "title:a:rumours"]),
    album("japan", "Rumours [Japanese pressing]", 1977, ["group:rg", "title:a:rumours [japanese pressing]"]),
    album("plain", "Mirage", null, []),
  ];
  const groups = editionGroups(albums);
  assert.deepEqual(groups.map((group) => [group.album.id, group.versions.map((each) => each.id)]), [
    ["tusk", ["tusk"]],
    ["original", ["original", "japan", "deluxe"]],
    ["plain", ["plain"]],
  ], "a release group and a title chain into one; the earliest, then the shorter title, stands for it");
});

test("a smart playlist's stored rules round-trip through the flat editor", () => {
  const stored = {
    rules: { mode: "All", rules: [{ facet: "Genre", mode: "Any", values: ["rock"] }, { facet: "Favorite", mode: "None", values: ["yes"] }], groups: [{ mode: "Any", rules: [{ facet: "Mood", mode: "Any", values: ["calm"] }], groups: [] }] },
    sort: "YearDesc",
    limit: 50,
  };
  const draft = draftFromStored(stored);
  assert.equal(draft.sort, "YEAR_DESC");
  assert.equal(draft.rules.length, 2);
  assert.equal(draft.groups.length, 1, "a nested group the TV can't show is kept");
  const input = draftInput(draft);
  assert.deepEqual(input.rules.rules, [{ facet: "GENRE", match: "ANY", values: ["rock"] }, { facet: "FAVORITE", match: "NONE", values: ["yes"] }]);
  assert.deepEqual(input.rules.groups[0], { match: "ANY", rules: [{ facet: "MOOD", match: "ANY", values: ["calm"] }], groups: [] });
  assert.equal(input.limit, 50);
  assert.equal(draftInput({ ...draftFromStored(null) }), null, "a genre with nothing picked matches nothing yet");
  assert.equal(ruleSummary({ facet: "PLAYED_WITHIN_DAYS", match: "NONE", values: ["30"] }), "Last played not in the last 30 days");
  assert.equal(ruleSummary({ facet: "ALBUM_TYPE", match: "ANY", values: ["ep"] }), "Release type is EP");
});
