// SPDX-License-Identifier: AGPL-3.0-only
//
// `graphql()`, typed from the server's committed SDL snapshot by gql.tada:
// `npm run gql:generate` writes `graphql-env.d.ts` from it, as `npm run check` does.

import { initGraphQLTada } from "gql.tada";
import type { introspection } from "$lib/graphql/graphql-env.js";

export type { ResultOf, VariablesOf } from "gql.tada";

// Fragments are spread unmasked: a card takes a work as the query returned it.
// `JSON` is whatever the server put there, such as a file's probe or a preference's value.
export const graphql = initGraphQLTada<{
  introspection: introspection;
  scalars: { DateTime: string; JSON: any };
  disableMasking: true;
}>();
