// SPDX-License-Identifier: AGPL-3.0-only

import type { ConfigFile } from "houdini";
import { computeID, marshalInputs, type DocumentArtifact, type GraphQLObject } from "houdini/runtime";
import { Cache } from "houdini/runtime/cache";
import { evaluateKey, rootID } from "houdini/runtime/cache/stuff";
import ChildPage, { type ChildPage$input, type ChildPage$result } from "$houdini/artifacts/ChildPage";
import WorkUserData, { type WorkUserData$data } from "$houdini/artifacts/WorkUserData";

const playState: Readonly<Record<string, string>> = {
  MarkPlayed: "markPlayed",
  MarkUnplayed: "markUnplayed",
  SetFavorite: "setFavorite",
  ReportProgress: "reportProgress",
};

export function normalizedCache(config: ConfigFile) {
  const cache = new Cache({ ...config, disabled: false });
  const workID = (id: string) => `Work:${computeID(config, "Work", { id })}`;
  const childPages = new Map<string, ChildPage$input>();
  const watching = new Set<() => void>();

  function markChildrenStale(id: string): void {
    for (const [field, variables] of childPages) {
      const page = cache.read({ selection: ChildPage.selection, variables }).data as ChildPage$result | null;
      if (!page?.works) { childPages.delete(field); continue; }
      const parent = cache.read({
        parent: workID(variables.parent),
        selection: { fields: { parentId: { type: "ID", keyRaw: "parentId", visible: true } } },
      }).data;
      if (variables.parent !== id && parent?.parentId !== id) continue;
      cache.markRecordStale(rootID, { field });
      for (const node of page.works.nodes) cache.markRecordStale(workID(node.id), { field: "userData" });
    }
    for (const query of watching) query();
  }

  function record(document: DocumentArtifact, variables: Record<string, unknown>, result: GraphQLObject): void {
    if (document.name === ChildPage.name && typeof variables.library === "string" && typeof variables.parent === "string") {
      const args: ChildPage$input = { library: variables.library, parent: variables.parent, after: typeof variables.after === "string" ? variables.after : null };
      childPages.set(evaluateKey(ChildPage.selection.fields.works.keyRaw, args), args);
      return;
    }
    const field = playState[document.name];
    if (!field || typeof variables.id !== "string") return;
    const userData = result[field] as WorkUserData$data["userData"];
    if (!userData) return;
    const id = variables.id;
    // These mutations return only embedded UserData. Put it on their target Work.
    cache.write({
      parent: workID(id),
      selection: WorkUserData.selection,
      data: { id, __typename: "Work", userData: { ...userData, __typename: "UserData" } },
    });
    if (field === "markPlayed" || field === "markUnplayed") markChildrenStale(id);
  }

  return {
    cache,
    record,
    stale: (artifact: DocumentArtifact, variables: Record<string, unknown>) => cache.read({
      selection: artifact.selection,
      variables: marshalInputs({ config, artifact, input: variables }) ?? {},
      fullCheck: true,
    }).stale,
    onChildrenStale: (listener: () => void) => {
      watching.add(listener);
      return () => watching.delete(listener);
    },
  };
}
