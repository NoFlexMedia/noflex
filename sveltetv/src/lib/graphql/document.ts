// SPDX-License-Identifier: AGPL-3.0-only

import type { DocumentArtifact, GraphQLObject, GraphQLVariables } from "houdini/runtime";

type Signature = { readonly result?: GraphQLObject; readonly input?: GraphQLVariables };
declare const types: unique symbol;
export type Document<Shape = Signature> = DocumentArtifact & { readonly [types]: Shape };

// The TV reads unmasked selections as plain data, without carrying fragment references.
type Plain<T> = 0 extends (1 & T) ? T
  : T extends readonly unknown[] ? { [K in keyof T]: Plain<T[K]> }
  : T extends object ? { [K in keyof T as K extends " $fragments" ? never : K]: Plain<T[K]> }
  : T;

export type ResultOf<D extends Document> = Plain<NonNullable<D[typeof types]["result"]>>;
export type VariablesOf<D extends Document> = NonNullable<D[typeof types]["input"]>;
export type Args<D extends Document, Rest extends unknown[] = []> = [VariablesOf<D>] extends [never]
  ? [variables?: Record<string, never>, ...Rest]
  : {} extends VariablesOf<D> ? [variables?: VariablesOf<D>, ...Rest] : [variables: VariablesOf<D>, ...Rest];

export const document = <Shape extends Signature>(artifact: DocumentArtifact): Document<Shape> =>
  artifact as Document<Shape>;
