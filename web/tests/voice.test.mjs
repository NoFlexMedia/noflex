// SPDX-License-Identifier: AGPL-3.0-only
//
// Dictation (DESIGN.md Voice input) goes through one button,
// components/ui/VoiceButton.svelte, over one recogniser, lib/speech.svelte.ts.
// This fails on speech recognition used anywhere else, and on a free-text
// field in Music's or search's components that has no VoiceButton beside it.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";

const root = new URL("../src/", import.meta.url).pathname;
const OWNERS = new Set(["lib/speech.svelte.ts", "components/ui/VoiceButton.svelte"]);

function* files(dir) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) yield* files(path);
    else if (/\.(svelte|ts|js)$/.test(name)) yield path;
  }
}

test("only the shared button and recogniser touch speech recognition", () => {
  const offenders = [];
  for (const path of files(root)) {
    const file = relative(root, path);
    if (OWNERS.has(file)) continue;
    if (/SpeechRecognition|webkitSpeechRecognition/.test(readFileSync(path, "utf8"))) offenders.push(file);
  }
  assert.deepEqual(offenders, []);
});

test("free-text fields in Music and search take dictation", () => {
  const where = [/^components\/music\//, /^routes\/music\//, /^routes\/search\//, /^components\/CommandPalette\.svelte$/, /^components\/filters\/(FacetPicker|RuleRow)\.svelte$/];
  const missing = [];
  for (const path of files(root)) {
    const file = relative(root, path);
    if (!file.endsWith(".svelte") || !where.some((pattern) => pattern.test(file))) continue;
    const source = readFileSync(path, "utf8");
    // Text inputs: no type, or text or search. Numbers (by type or input mode), ranges and toggles aren’t dictated.
    const fields = [...source.matchAll(/<input\b[^>]*>/g)].filter((match) => !/type="(?!text"|search")[^"]*"/.test(match[0]) && !/type=\{/.test(match[0]) && !/inputmode="(numeric|decimal|url|email)"/.test(match[0]));
    const voices = (source.match(/<VoiceButton\b/g) ?? []).length;
    if (fields.length > voices) missing.push(`${file}: ${fields.length} text fields, ${voices} VoiceButton`);
  }
  assert.deepEqual(missing, []);
});

test("a dictating field's microphone is placed by the button, whatever order the styles load in", () => {
  // A rule in app.css ties with the button's own `.voice` and loses or wins by load order, which differs between
  // the dev server and a build; the button's `:global(.with-voice) > .voice` outranks it everywhere.
  const app = readFileSync(join(root, "app.css"), "utf8");
  assert.doesNotMatch(app, /\.voice\b[^{]*\{[^}]*position/);
  const button = readFileSync(join(root, "components/ui/VoiceButton.svelte"), "utf8");
  assert.match(button, /:global\(\.with-voice\) > \.voice \{[^}]*position: absolute/);
});
