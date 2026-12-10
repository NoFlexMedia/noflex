// SPDX-License-Identifier: AGPL-3.0-only
//
// A smart playlist as a flat list of conditions, for an editor driven by a
// remote: each condition one field, one way of matching and its values. The
// web edits the same rules through its filter builder, which nests groups;
// what's stored in groups here is kept as it is, so an edit on the TV never
// loses a condition it can't show. Values and matches are the server's, so a
// playlist reads the same in both editors.

// `TitleAsc` → `TITLE_ASC`, as `screaming` in `browse.ts`; node's test runner
// can't follow an extensionless import, so this file imports nothing.
const screaming = (name: string): string => name.replace(/([a-z0-9])([A-Z])/g, "$1_$2").toUpperCase();

export type Match = "ANY" | "ALL" | "NONE";

/** A condition's field: what's picked or typed for it, and the ways it can match. */
export interface SmartField {
  facet: string;
  label: string;
  /** `pick`: values from the library (or `fixed`); `number`/`days`: one number; `text`: typed; `flag`: nothing to enter. */
  input: "pick" | "number" | "days" | "text" | "flag";
  /** Each way this field matches, as the condition reads: "Genre is any of …". */
  operators: readonly { match: Match; label: string }[];
  fixed?: readonly { value: string; label: string }[];
  /** A number's choices, for a remote that shouldn't type one. */
  steps?: readonly number[];
}

const MANY = [{ match: "ANY", label: "is any of" }, { match: "ALL", label: "has all of" }, { match: "NONE", label: "is none of" }] as const;
const ONE = [{ match: "ANY", label: "is" }, { match: "NONE", label: "isn’t" }] as const;
const DAYS = [{ match: "ANY", label: "in the last" }, { match: "NONE", label: "not in the last" }] as const;

export const SMART_FIELDS: readonly SmartField[] = [
  { facet: "GENRE", label: "Genre", input: "pick", operators: MANY },
  { facet: "MOOD", label: "Mood", input: "pick", operators: MANY },
  { facet: "STYLE", label: "Style", input: "pick", operators: MANY },
  { facet: "ARTIST", label: "Artist", input: "text", operators: ONE },
  { facet: "YEARS", label: "Decade", input: "pick", operators: [{ match: "ANY", label: "is in" }, { match: "NONE", label: "isn’t in" }] },
  {
    facet: "ALBUM_TYPE", label: "Release type", input: "pick", operators: ONE,
    fixed: [
      { value: "album", label: "Album" }, { value: "ep", label: "EP" }, { value: "single", label: "Single" }, { value: "compilation", label: "Compilation" },
      { value: "live", label: "Live" }, { value: "soundtrack", label: "Soundtrack" }, { value: "remix", label: "Remix" }, { value: "other", label: "Other" },
    ],
  },
  { facet: "AUDIO_QUALITY", label: "Audio quality", input: "pick", operators: ONE, fixed: [{ value: "lossy", label: "Lossy" }, { value: "lossless", label: "Lossless" }, { value: "hires", label: "Hi-res" }] },
  { facet: "FAVORITE", label: "Favorite", input: "flag", operators: [{ match: "ANY", label: "is a favorite" }, { match: "NONE", label: "isn’t a favorite" }] },
  { facet: "MIN_USER_RATING", label: "Your rating", input: "number", operators: [{ match: "ANY", label: "is at least" }, { match: "NONE", label: "is below" }], steps: [2, 4, 6, 8, 10] },
  { facet: "MIN_PLAYS", label: "Plays", input: "number", operators: [{ match: "ANY", label: "at least" }, { match: "NONE", label: "fewer than" }], steps: [1, 2, 5, 10, 25, 50, 100] },
  { facet: "PLAYED_WITHIN_DAYS", label: "Last played", input: "days", operators: DAYS, steps: [7, 14, 30, 90, 180, 365] },
  { facet: "ADDED_WITHIN_DAYS", label: "Date added", input: "days", operators: DAYS, steps: [7, 14, 30, 90, 180, 365] },
];

export const smartField = (facet: string): SmartField | undefined => SMART_FIELDS.find((field) => field.facet === facet);

/** How a smart playlist can be ordered. */
export const SMART_SORTS: readonly { value: string; label: string }[] = [
  { value: "DATE_ADDED_DESC", label: "Newest added" },
  { value: "TITLE_ASC", label: "Title A–Z" },
  { value: "YEAR_DESC", label: "Newest release" },
  { value: "YEAR_ASC", label: "Oldest release" },
  { value: "RANDOM", label: "Shuffled each time" },
];

/** The most tracks a smart playlist can be held to. */
export const SMART_LIMIT_MAX = 500;

export interface SmartRule { facet: string; match: Match; values: string[] }
/** The server's `WorkRuleGroupInput`. */
export interface RuleGroupInput { match: Match; rules: SmartRule[]; groups: RuleGroupInput[] }

export interface SmartDraft {
  match: "ALL" | "ANY";
  rules: SmartRule[];
  /** Nested groups the web made, kept untouched. */
  groups: RuleGroupInput[];
  sort: string;
  limit: number | null;
}

const asMatch = (value: unknown, fallback: Match): Match => {
  const match = screaming(String(value ?? fallback));
  return match === "ANY" || match === "ALL" || match === "NONE" ? match : fallback;
};

/** A stored group (`smartRules.rules`, the server's own names) as an input. */
function groupInput(stored: any): RuleGroupInput {
  return {
    match: asMatch(stored?.mode ?? stored?.match, "ALL"),
    rules: (stored?.rules ?? []).map((rule: any) => ({ facet: screaming(String(rule.facet ?? "")), match: asMatch(rule.mode ?? rule.match, "ANY"), values: (rule.values ?? []).map(String) })),
    groups: (stored?.groups ?? []).map(groupInput),
  };
}

/** A smart playlist's stored rules as a draft; a new one starts from a genre. */
export function draftFromStored(stored: any): SmartDraft {
  if (!stored?.rules) return { match: "ALL", rules: [{ facet: "GENRE", match: "ANY", values: [] }], groups: [], sort: "DATE_ADDED_DESC", limit: null };
  const group = groupInput(stored.rules);
  return {
    // A NONE group reads as conditions none of which hold; flat, it's kept as its own group.
    match: group.match === "ANY" ? "ANY" : "ALL",
    rules: group.match === "NONE" ? [] : group.rules,
    groups: group.match === "NONE" ? [group] : group.groups,
    sort: stored.sort ? screaming(String(stored.sort)) : "DATE_ADDED_DESC",
    limit: typeof stored.limit === "number" ? stored.limit : null,
  };
}

/** Whether a condition says something: a pick or a number with a value, or a flag. */
export function complete(rule: SmartRule): boolean {
  const field = smartField(rule.facet);
  if (!field) return false;
  if (field.input === "flag") return true;
  return rule.values.some((value) => value.trim() !== "");
}

/** What's sent to `createSmartPlaylist`/`updateSmartPlaylist`; null when nothing would match on anything. */
export function draftInput(draft: SmartDraft): { rules: RuleGroupInput; sort: string; limit: number | null } | null {
  const rules = draft.rules.filter(complete).map((rule) => {
    const field = smartField(rule.facet)!;
    const values = field.input === "flag" ? ["yes"] : field.input === "pick" ? rule.values : [rule.values[0]!.trim()];
    return { facet: rule.facet, match: rule.match, values };
  });
  if (!rules.length && !draft.groups.length) return null;
  const limit = draft.limit == null ? null : Math.max(1, Math.min(SMART_LIMIT_MAX, Math.round(draft.limit)));
  return { rules: { match: draft.match, rules, groups: draft.groups }, sort: draft.sort, limit };
}

/** A condition in words: "Genre is any of Rock, Jazz", "Last played in the last 30 days". */
export function ruleSummary(rule: SmartRule, labelOf: (facet: string, value: string) => string = (_facet, value) => value): string {
  const field = smartField(rule.facet);
  if (!field) return rule.facet;
  const operator = field.operators.find((each) => each.match === rule.match)?.label ?? field.operators[0]!.label;
  if (field.input === "flag") return `${field.label === "Favorite" ? "It" : field.label} ${operator}`;
  const values = rule.values.filter((value) => value.trim());
  if (!values.length) return `${field.label} ${operator} …`;
  const shown = field.input === "pick" ? values.map((value) => field.fixed?.find((each) => each.value === value)?.label ?? labelOf(rule.facet, value)) : values;
  const tail = field.input === "days" ? ` ${values[0] === "1" ? "day" : "days"}` : "";
  return `${field.label} ${operator} ${shown.join(", ")}${tail}`;
}
