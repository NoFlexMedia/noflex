// SPDX-License-Identifier: AGPL-3.0-only

import { useSearchParams } from "@solidjs/router";
import { Row } from "@solidtv/solid/primitives";
import { createEffect, createSignal, on, Show } from "solid-js";
import type { ElementNode } from "@solidtv/solid";
import { handFocusOn } from "$lib/focus.js";
import { SEARCH } from "$lib/graphql/documents.js";
import { host } from "$lib/host.js";
import { isConnectionError, request } from "$lib/graphql.js";
import type { Work } from "$lib/types.js";
import { color, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "../theme.js";
import Button from "$components/Button.js";
import Keyboard, { KEYBOARD_WIDTH } from "$components/Keyboard.js";
import State from "$components/State.js";
import TextField from "$components/TextField.js";
import { POSTER } from "$components/WorkCard.js";
import WorkGrid from "$components/WorkGrid.js";

const DEBOUNCE_MS = 300;
const RESULTS_X = KEYBOARD_WIDTH + 48;
const RESULTS_WIDTH = PAGE_WIDTH - RESULTS_X;
const FIELD_Y = 56;
const FIELD_HEIGHT = 88;
// Button's own size="lg" square.
const MIC = 76;
const MIC_GAP = 16;

export default function Search() {
  // Cast & Crew arrives with a name, for that person's filmography.
  const [params, setParams] = useSearchParams();
  // What was typed rides in the URL, so Back from a result finds it again. Not as `q`,
  // which asks for exact words.
  const [text, setText] = createSignal(String(params.text ?? params.q ?? ""));
  const [caret, setCaret] = createSignal<number>();
  const [results, setResults] = createSignal<Work[]>([]);
  const [error, setError] = createSignal("");
  const [searched, setSearched] = createSignal(false);
  const [retries, setRetries] = createSignal(0);
  const connectionError = () => isConnectionError(error());
  let ticket = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  createEffect(on([text, retries], ([value]) => {
    clearTimeout(timer);
    const run = ++ticket;
    if (!value.trim()) {
      setResults([]);
      setSearched(false);
      if (params.text) setParams({ text: undefined }, { replace: true });
      return;
    }
    timer = setTimeout(async () => {
      setParams({ text: value === params.q ? undefined : value }, { replace: true });
      try {
        // A name from Cast & Crew wants exact words: a filmography, not its nearest neighbours.
        const data = await request(SEARCH, { text: value, mode: value === params.q ? "LEXICAL" : "HYBRID" });
        if (run !== ticket) return;
        setResults(data.search.edges.flatMap((edge) => (edge.node.work ? [edge.node.work] : [])));
        setError("");
      } catch (cause) {
        if (run === ticket) setError(cause instanceof Error ? cause.message : String(cause));
      }
      if (run === ticket) setSearched(true);
    }, DEBOUNCE_MS);
  }));

  const listen = host.listen && (async () => {
    const words = await host.listen!("Search NoFlex");
    if (words) setText(words);
  });
  let keys: ElementNode | undefined;
  let mic: ElementNode | undefined;

  return (
    <view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0} onUp={() => (mic ? (mic.setFocus(), true) : false)}>
      <Row ref={(node: ElementNode) => { keys = node; }} autofocus y={180} width={PAGE_WIDTH} height={SCREEN.height - 180} scroll="none" gap={48}>
        <Keyboard autofocus value={text()} onChange={setText} onCaret={setCaret} />
        <Show when={results().length}>
          <WorkGrid y={-124} items={results()} columns={Math.floor(RESULTS_WIDTH / (POSTER.width + 36))} />
        </Show>
        <Show when={text() && searched() && !results().length && connectionError()}>
          <view y={-180} width={RESULTS_WIDTH} height={SCREEN.height} forwardFocus={0} onDestroy={handFocusOn}>
            <State areaWidth={RESULTS_WIDTH} kind="error" icon="magnifying-glass" title="Search is out of reach" message={error()} action={() => setRetries((count) => count + 1)} />
          </view>
        </Show>
      </Row>
      <TextField y={FIELD_Y} width={listen ? KEYBOARD_WIDTH - MIC - MIC_GAP : KEYBOARD_WIDTH} height={FIELD_HEIGHT} fontSize={type.lead} icon="magnifying-glass" value={text()} caret={caret()} placeholder="Search titles, people, moods" active skipFocus />
      <Show when={listen}>
        <Button ref={(node: ElementNode) => { mic = node; }} x={KEYBOARD_WIDTH - MIC} y={FIELD_Y + (FIELD_HEIGHT - MIC) / 2} size="lg" icon="microphone" onEnter={() => { listen!(); return true; }} onDown={() => { keys?.setFocus(); return true; }} />
      </Show>
      <Show when={text() && searched() && !results().length && !connectionError()}>
        <view x={RESULTS_X} width={RESULTS_WIDTH} height={SCREEN.height} skipFocus>
          <State areaWidth={RESULTS_WIDTH} kind={error() ? "error" : "empty"} icon="magnifying-glass" title={error() ? "Search is out of reach" : "Nothing matched"} message={error() || `No titles match “${text()}”.`} />
        </view>
      </Show>
      <Show when={!text()}>
        <text x={RESULTS_X} y={80} fontSize={type.lead} fontWeight={weight.semibold} color={color.text3}>{listen ? "Results show up here as you type or speak." : "Results show up here as you type."}</text>
      </Show>
    </view>
  );
}
