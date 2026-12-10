// SPDX-License-Identifier: AGPL-3.0-only
//
// Dictation (DESIGN.md Voice input) is drawn only by VoiceButton, over
// $lib/speech.svelte.ts, which alone talks to the host's recognizer. This
// fails on recognition reached anywhere else, and on a free-text field
// without the button.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { expect, it } from "vitest";

const root = new URL("../..", import.meta.url).pathname;
/** Fields that aren't for words a viewer would say, and why. */
const NO_VOICE: Record<string, string> = {
  "pages/Login.svelte": "a username and password",
  "pages/Connect.svelte": "a server's address",
};

function* files(dir: string): Generator<string> {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) yield* files(path);
    else if (/\.(svelte|ts)$/.test(name) && !name.endsWith(".test.ts")) yield path;
  }
}

const sources = [...files(root)].map((path) => ({ path: relative(root, path), source: readFileSync(path, "utf8") }));

it("reaches the recognizer only through the speech service and VoiceButton", () => {
  const offenders = sources.filter(({ path, source }) =>
    (/\bhost\.dictation\b|SpeechRecognition\b/.test(source) && !["lib/speech.svelte.ts", "lib/host.ts"].includes(path))
    || (/\blisten\(\s*me\b|import\s*{[^}]*\blisten\b[^}]*}\s*from\s*"\$lib\/speech/.test(source) && path !== "components/keyboard/VoiceButton.svelte"));
  expect(offenders.map(({ path }) => path)).toEqual([]);
});

it("gives every free-text field a microphone", () => {
  const missing = sources.filter(({ path, source }) => /<TextField\b/.test(source) && !/<VoiceButton\b/.test(source)
    && !NO_VOICE[path] && path !== "components/keyboard/TextField.svelte");
  expect(missing.map(({ path }) => path)).toEqual([]);
  // The sheet every other text is typed into carries its own.
  expect(sources.find(({ path }) => path === "components/keyboard/KeyboardSheet.svelte")?.source).toMatch(/<VoiceButton\b/);
});
