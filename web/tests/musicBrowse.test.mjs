// SPDX-License-Identifier: AGPL-3.0-only

import { test } from "node:test";
import assert from "node:assert/strict";
import { albumTypeLabel, discs, featured, radioChoices, radioChoicesFromFacets, recentAlbumIds, releaseSections, screaming, treeFromStored } from "../../lib/ts/music/browse.ts";

test("an album's tracks split by disc, in order", () => {
  const tracks = [{ id: "a", parentIndex: 1 }, { id: "b", parentIndex: 1 }, { id: "c", parentIndex: 2 }, { id: "d" }];
  assert.deepEqual(discs(tracks).map((disc) => [disc.disc, disc.tracks.map((track) => track.id)]), [[1, ["a", "b"]], [2, ["c"]], [1, ["d"]]]);
  assert.equal(discs([{ id: "x" }, { id: "y" }]).length, 1, "untagged tracks are one disc");
});

test("only featured artists are named beside a track", () => {
  const track = { id: "t", musicTrack: { artists: [{ role: "MAIN", artist: { id: "1", title: "Main" } }, { role: "FEATURED", artist: { id: "2", title: "Guest" } }] } };
  assert.deepEqual(featured(track).map((artist) => artist.title), ["Guest"]);
  assert.deepEqual(featured({ id: "u" }), []);
});

test("an artist's releases group by type, as the artist page lists them", () => {
  const albums = [
    { id: "1", musicAlbum: { albumType: "ALBUM" } },
    { id: "2", musicAlbum: { albumType: "SINGLE" } },
    { id: "3", musicAlbum: { albumType: "EP" } },
    { id: "4", musicAlbum: { albumType: "COMPILATION" } },
    { id: "5" },
    { id: "6", musicAlbum: { albumType: "SOUNDTRACK" } },
  ];
  assert.deepEqual(releaseSections(albums).map((section) => [section.title, section.albums.map((album) => album.id)]), [
    ["Albums", ["1", "5"]],
    ["EPs and singles", ["2", "3"]],
    ["Compilations", ["4"]],
    ["More releases", ["6"]],
  ]);
  assert.equal(albumTypeLabel("ALBUM"), null);
  assert.equal(albumTypeLabel("EP"), "EP");
  assert.equal(albumTypeLabel("LIVE"), "Live");
});

test("recently played tracks stand for their albums, once each", () => {
  const played = [{ id: "t1", kind: "TRACK", parentId: "a1" }, { id: "m", kind: "MOVIE" }, { id: "t2", kind: "TRACK", parentId: "a1" }, { id: "a2", kind: "ALBUM" }, { id: "t3", kind: "TRACK", parentId: "a3" }];
  assert.deepEqual(recentAlbumIds(played), ["a1", "a2", "a3"]);
  assert.deepEqual(recentAlbumIds(played, 2), ["a1", "a2"]);
});

test("radio launchers offer the commonest tags first and the decades albums span", () => {
  const tag = (namespace, slug) => ({ namespace, slug, display: slug[0].toUpperCase() + slug.slice(1) });
  const choices = radioChoices([
    { year: 1994, tags: [tag("genre", "rock"), tag("mood", "calm")] },
    { year: 2003, tags: [tag("genre", "pop"), tag("genre", "rock"), tag("style", "shoegaze")] },
    { year: 1999, tags: [tag("parental", "pg")] },
    { tags: [] },
  ]);
  assert.deepEqual(choices.genre.map((choice) => [choice.value, choice.count]), [["rock", 2], ["pop", 1]]);
  assert.deepEqual(choices.mood.map((choice) => choice.label), ["Calm"]);
  assert.deepEqual(choices.style.map((choice) => choice.value), ["shoegaze"]);
  assert.deepEqual(choices.decades, [2000, 1990]);
  assert.equal(choices.earliest, 1994);
});

test("a smart playlist's stored rules read back as the editor's conditions", () => {
  assert.equal(screaming("TitleAsc"), "TITLE_ASC");
  assert.equal(screaming("MinUserRating"), "MIN_USER_RATING");
  assert.equal(screaming("Genre"), "GENRE");
  const OPS = {
    GENRE: [{ id: "any", match: "ANY", input: "pick" }, { id: "none", match: "NONE", input: "pick" }],
    YEARS: [
      { id: "any", match: "ANY", input: "pick" },
      { id: "from", match: "ANY", input: "year", encode: (inputs) => (inputs[0] ? [`${inputs[0]}-`] : []) },
      { id: "until", match: "ANY", input: "year", encode: (inputs) => (inputs[0] ? [`-${inputs[0]}`] : []) },
    ],
    FAVORITE: [{ id: "yes", match: "ANY", input: "none", encode: () => ["yes"] }],
  };
  const stored = {
    mode: "All",
    rules: [
      { facet: "Genre", values: ["ambient", "pop"], mode: "None" },
      { facet: "Years", values: ["2015-"], mode: "Any" },
      { facet: "Years", values: ["-1990"], mode: "Any" },
      { facet: "Favorite", values: ["yes"], mode: "Any" },
      { facet: "Unknown", values: ["x"], mode: "Any" },
    ],
    groups: [{ mode: "Any", rules: [{ facet: "Genre", values: ["rock"], mode: "Any" }], groups: [] }],
  };
  const tree = treeFromStored(stored, (facet) => OPS[facet] ?? null);
  assert.equal(tree.match, "ALL");
  assert.deepEqual(tree.items.slice(0, 4), [
    { facet: "GENRE", op: "none", inputs: ["ambient", "pop"] },
    { facet: "YEARS", op: "from", inputs: ["2015"] },
    { facet: "YEARS", op: "until", inputs: ["1990"] },
    { facet: "FAVORITE", op: "yes", inputs: [] },
  ]);
  assert.equal(tree.items.length, 5, "the unknown facet is left out");
  assert.deepEqual(tree.items[4], { match: "ANY", items: [{ facet: "GENRE", op: "any", inputs: ["rock"] }] });
});

test("radio launchers read what tracks carry from the server's facets, and its decades", () => {
  const choices = radioChoicesFromFacets([
    { facet: "GENRE", values: [{ value: "rock", label: "Rock", workCount: 3 }, { value: "jazz", label: "Jazz", workCount: 9 }] },
    { facet: "MOOD", values: [{ value: "calm", label: "Calm", workCount: 2 }] },
    { facet: "YEARS", values: [{ value: "1990-1999", label: "1990s", workCount: 4 }, { value: "2010-2019", label: "2010s", workCount: 1 }] },
  ]);
  assert.deepEqual(choices.genre.map((choice) => choice.value), ["jazz", "rock"]);
  assert.deepEqual(choices.mood.map((choice) => choice.label), ["Calm"]);
  assert.deepEqual(choices.style, []);
  assert.deepEqual(choices.decades, [2010, 1990]);
  assert.equal(choices.earliest, 1990);
});
