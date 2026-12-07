// SPDX-License-Identifier: AGPL-3.0-only

export type InputKind = "text" | "url" | "password";

const ENDINGS = [".com", ".net", ".org", ".local"];

// Undefined means there's no row; an empty row still holds its place as a URL changes.
export function shortcutsFor(kind: InputKind, value: string): readonly string[] | undefined {
  if (kind !== "url") return;
  const scheme = /^[a-z][a-z\d+.-]*:\/\//i.exec(value)?.[0] ?? "";
  const host = value.slice(scheme.length);
  if (!host) return scheme ? ["192.168."] : ["https://", "http://", "192.168."];
  if (/^[\d.]+$/.test(host) || /[:/]/.test(host)) return [];
  return ENDINGS.some((ending) => host.toLowerCase().endsWith(ending)) ? [] : ENDINGS;
}

interface TextKeys {
  accepts: (key: string) => boolean;
  insert: (key: string) => void;
  erase: () => boolean;
  submit?: () => void;
  tab?: (back: boolean) => void;
}

// Enter belongs to OK until typing starts. D-pad movement gives it back to OK.
export function textKeys({ accepts, insert, erase, submit, tab }: TextKeys) {
  let typing = false;
  return (event: KeyboardEvent) => {
    if (event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return;
    const { key, code } = event;
    if (key === "Tab" && tab) { tab(event.shiftKey); return true; }
    if (key === "Enter") {
      if (!typing || !submit || (code !== "Enter" && code !== "NumpadEnter")) return false;
      if (!event.repeat) submit();
      return true;
    }
    // A code-less Backspace can be a remote Back key.
    if ((key === "Delete" || (key === "Backspace" && code === "Backspace")) && erase()) { typing = true; return true; }
    if (key?.length === 1 && accepts(key)) { typing = true; insert(key); return true; }
    if (key !== "Shift") typing = false;
  };
}
