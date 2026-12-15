// SPDX-License-Identifier: AGPL-3.0-only
//
// A library's or category's grid in an order with sections (titles by letter,
// years by decade): every section with its count up front, so the grid holds
// each title's place from the start, and each section's titles paged in from
// its own cursor as it nears the screen.

import { SectionWorksStore, WorkSectionsStore } from "$houdini";
import { request } from "$lib/graphql.js";

/** The orders `workSections` divides; the rest are plain lists. */
export const SECTIONED_SORTS = new Set(["TITLE_ASC", "TITLE_DESC", "YEAR_ASC", "YEAR_DESC", "DATE_RELEASED_DESC"]);

const PAGE = 100;
/** How long a section that failed to load waits before it's asked for again. */
const RETRY_MS = 5000;

export interface Section {
  key: string;
  label: string;
  count: number;
  after: string | null;
  /** Its titles in order, as far as they're known; never more than `count`. */
  items: any[];
  /** How many of `items` came from paging this section's own cursor, which `cursor` goes on from. */
  paged: number;
  cursor: string | null;
  /** How many titles from its start the screen wants. */
  wanted: number;
  loading: boolean;
  done: boolean;
  failedAt: number;
}

/** A grid's `works` arguments: `library` or `category`, `filter` and `sort`. */
type Variables = Record<string, unknown>;

export class SectionedListing {
  readonly variables: Variables;
  sections = $state<Section[]>([]);

  constructor(variables: Variables) {
    this.variables = variables;
  }

  /**
   * Read the sections. False when the order has none or the server can't say
   * (a linked server from before sections), so the grid stays a plain list.
   */
  async read(): Promise<boolean> {
    try {
      const data = await request(new WorkSectionsStore(), this.variables);
      this.sections = data.workSections.map((section: { key: string; label: string; count: number; after: string | null }) => ({
        ...section, items: [], paged: 0, cursor: null, wanted: 0, loading: false, done: section.count === 0, failedAt: 0,
      }));
      return this.sections.length > 0;
    } catch {
      return false;
    }
  }

  /**
   * Fill sections from the plain list's first pages, which hold the same
   * titles in the same order, so the top of the grid needn't wait. Only the
   * first section's cursor is the list's own start; any other is filled only
   * when the pages cover it whole.
   */
  seed(items: readonly any[]): void {
    let at = 0;
    for (const [index, section] of this.sections.entries()) {
      if (at >= items.length) return;
      const covered = items.slice(at, at + section.count);
      at += section.count;
      if (section.paged || section.items.length >= covered.length) continue;
      if (covered.length === section.count) {
        section.items = covered;
        section.done = true;
      } else if (index === 0) {
        section.items = covered;
      }
    }
  }

  /** Page section `index` in until it holds its first `upTo` titles. */
  async load(index: number, upTo: number): Promise<void> {
    const section = this.sections[index];
    if (!section) return;
    section.wanted = Math.max(section.wanted, Math.min(upTo, section.count));
    if (section.loading || section.done || section.paged >= section.wanted || Date.now() - section.failedAt < RETRY_MS) return;
    section.loading = true;
    try {
      while (!section.done && section.paged < section.wanted) {
        const data = await request(new SectionWorksStore(), {
          ...this.variables,
          first: Math.min(PAGE, section.count - section.paged),
          after: section.cursor ?? section.after,
        });
        const nodes = data.works.edges.map((edge: { node: unknown }) => edge.node);
        // A section the list has grown past since its count was read is cut
        // at its count; one it has shrunk under keeps placeholders for the rest.
        const paged = [...section.items.slice(0, section.paged), ...nodes].slice(0, section.count);
        section.items = [...paged, ...section.items.slice(paged.length)];
        section.paged = paged.length;
        section.cursor = data.works.pageInfo.endCursor;
        if (!data.works.pageInfo.hasNextPage || !nodes.length || section.paged >= section.count) section.done = true;
      }
    } catch {
      section.failedAt = Date.now();
    } finally {
      section.loading = false;
    }
  }
}
