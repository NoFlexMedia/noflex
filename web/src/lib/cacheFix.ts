// SPDX-License-Identifier: AGPL-3.0-only
//
// Houdini 2.0.13's cache can't write to a record it has deleted. `@X_delete`
// leaves the record's pending operations without a `fields` map, and the next
// link written to it, or list insert or remove, reads `fields[field]` and
// throws ("this.operations[e].fields is undefined"). A query that left before
// a delete mutation and answers after it does exactly that: deleting a library
// mid-scan took the admin page down. Give such records an empty map before
// those writes. Drop this once Houdini guards the access itself.

import { Layer } from "houdini/runtime/cache/storage";

for (const name of ["writeLink", "insert", "remove"] as const) {
  const write = Layer.prototype[name] as (this: Layer, id: string, ...rest: never[]) => unknown;
  (Layer.prototype[name] as unknown) = function (this: Layer, id: string, ...rest: never[]) {
    const pending = this.operations[id];
    if (pending && !pending.fields) pending.fields = {};
    return write.call(this, id, ...rest);
  };
}
