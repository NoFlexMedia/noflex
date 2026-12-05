// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos chosen on a timeline for acting on together.

export class Selection {
  ids = $state(new Set<string>());
  /** Where a shift-click range starts: the last photo picked on its own. */
  #anchor: string | null = null;

  get size(): number { return this.ids.size; }
  get active(): boolean { return this.ids.size > 0; }
  has(id: string): boolean { return this.ids.has(id); }

  /**
   * Pick or unpick one photo. With `range`, everything between the last one
   * picked and this one in `order` (the timeline as loaded) is picked.
   */
  toggle(id: string, order: readonly string[], range = false): void {
    const next = new Set(this.ids);
    const from = this.#anchor ? order.indexOf(this.#anchor) : -1;
    const to = order.indexOf(id);
    if (range && from !== -1 && to !== -1) {
      const [start, end] = from < to ? [from, to] : [to, from];
      for (const each of order.slice(start, end + 1)) next.add(each);
    } else if (next.has(id)) {
      next.delete(id);
    } else {
      next.add(id);
    }
    this.#anchor = id;
    this.ids = next;
  }

  /** Pick all of `group` (a day), or unpick it when it's all picked already. */
  toggleAll(group: readonly string[]): void {
    const next = new Set(this.ids);
    const all = group.every((id) => next.has(id));
    for (const id of group) {
      if (all) next.delete(id);
      else next.add(id);
    }
    this.ids = next;
  }

  /** Forget `ids`, which have left the view. */
  forget(ids: Iterable<string>): void {
    const next = new Set(this.ids);
    for (const id of ids) next.delete(id);
    this.ids = next;
  }

  clear(): void {
    this.ids = new Set();
    this.#anchor = null;
  }
}
