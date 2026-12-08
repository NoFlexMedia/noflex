// SPDX-License-Identifier: AGPL-3.0-only
//
// The options an acquisition connection describes for itself
// (`AcquisitionOptionField`), and what a route, a request or an
// administrator chose of them. Every connection's options are drawn and
// checked by these rules alone, so a service needs nothing of its own here.

export interface OptionChoice {
  value: string;
  label: string;
  detail?: string | null;
  kinds: readonly string[];
  quality4K?: boolean | null;
  parent?: string | null;
  isDefault: boolean;
}

export interface OptionField {
  key: string;
  label: string;
  description?: string | null;
  kind: "CHOICE" | "MULTI_CHOICE" | "SWITCH" | "TEXT" | string;
  kinds: readonly string[];
  dependsOn?: string | null;
  choices: readonly OptionChoice[];
}

/** What the options are for: the kinds a route or request covers (none for any) and its quality (null for either). */
export interface OptionScope {
  kinds: readonly string[];
  quality: string | null;
}

/** Chosen values by option key; a key left out is the connection's default. */
export type OptionValues = Record<string, string[]>;

const overlaps = (own: readonly string[], wanted: readonly string[]) => !own.length || !wanted.length || own.some((kind) => wanted.includes(kind));

/** Whether a field is asked at all for what `scope` covers. */
export const applies = (field: OptionField, scope: OptionScope): boolean => overlaps(field.kinds, scope.kinds);

const fits = (choice: OptionChoice, scope: OptionScope) =>
  overlaps(choice.kinds, scope.kinds) && (choice.quality4K == null || scope.quality == null || choice.quality4K === (scope.quality === "UHD"));

/**
 * The value the field named `key` holds: what was chosen, else its default
 * among the choices that fit. Null when neither can be told, which shows a
 * dependent field every choice rather than none.
 */
function effective(fields: readonly OptionField[], key: string, values: OptionValues, scope: OptionScope, seen: Set<string>): string | null {
  const chosen = values[key];
  if (chosen?.length) return chosen[0]!;
  const field = fields.find((other) => other.key === key);
  // A cycle in what the plugin declared would never settle; treat it as unknown.
  if (!field || seen.has(key)) return null;
  seen.add(key);
  return choicesIn(fields, field, values, scope, seen).find((choice) => choice.isDefault)?.value ?? null;
}

function choicesIn(fields: readonly OptionField[], field: OptionField, values: OptionValues, scope: OptionScope, seen: Set<string>): OptionChoice[] {
  const fitting = field.choices.filter((choice) => fits(choice, scope));
  if (!field.dependsOn) return fitting;
  const parent = effective(fields, field.dependsOn, values, scope, new Set([...seen, field.key]));
  return parent == null ? fitting : fitting.filter((choice) => choice.parent === parent);
}

/** The choices `field` offers now, given the scope and what its parent holds. */
export const choicesFor = (fields: readonly OptionField[], field: OptionField, values: OptionValues, scope: OptionScope): OptionChoice[] =>
  choicesIn(fields, field, values, scope, new Set());

/**
 * `values` without what no longer fits: a choice its parent's new value or
 * the scope rules out. Runs to a fixed point, as clearing one value can move
 * the default of a field another depends on. Values for keys the connection
 * doesn't describe, and free text, stay as they are.
 */
export function settle(fields: readonly OptionField[], values: OptionValues, scope: OptionScope): OptionValues {
  let current = values;
  for (let pass = 0; pass <= fields.length; pass++) {
    let changed = false;
    const next: OptionValues = { ...current };
    for (const field of fields) {
      const chosen = next[field.key];
      if (!chosen?.length || (field.kind !== "CHOICE" && field.kind !== "MULTI_CHOICE")) continue;
      const offered = new Set(choicesFor(fields, field, next, scope).map((choice) => choice.value));
      const kept = chosen.filter((value) => offered.has(value));
      if (kept.length === chosen.length) continue;
      changed = true;
      if (kept.length) next[field.key] = kept;
      else delete next[field.key];
    }
    if (!changed) return current;
    current = sorted(next);
  }
  return current;
}

/** Keys in one order, so two maps holding the same choices compare equal as JSON. */
export const sorted = (values: OptionValues): OptionValues =>
  Object.fromEntries(Object.entries(values).filter(([, list]) => list.length).sort(([a], [b]) => a.localeCompare(b)));

/** `values` with `key` set to `list`, empty clearing it back to the default. */
export const withValue = (values: OptionValues, key: string, list: readonly string[]): OptionValues => sorted({ ...values, [key]: [...list] });

/** From GraphQL's `[{ key, values }]`. */
export const fromList = (list: readonly { key: string; values: readonly string[] }[] | null | undefined): OptionValues =>
  sorted(Object.fromEntries((list ?? []).map(({ key, values }) => [key, [...values]])));

/**
 * As `AcquisitionOptionValueInput`s. With the connection's `fields` known,
 * only what's asked for `scope` goes, so a value hidden by a change of kind
 * isn't sent; without them (it can't be reached), everything stays.
 */
export function toInputs(values: OptionValues, fields?: readonly OptionField[] | null, scope?: OptionScope): { key: string; values: string[] }[] {
  const asked = fields && scope ? new Set(fields.filter((field) => applies(field, scope)).map((field) => field.key)) : null;
  return Object.entries(values)
    .filter(([key, list]) => list.length && (!asked || asked.has(key)))
    .map(([key, list]) => ({ key, values: [...list] }));
}
