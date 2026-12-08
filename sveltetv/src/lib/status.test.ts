// SPDX-License-Identifier: AGPL-3.0-only
//
// The web and the TV read statuses as the app does: every case in the shared
// fixture, which flutter/test/status_chip_test.dart holds the app's port to.

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { reportChip, requestChip, REQUEST_STATUSES } from "$status";
import { ICON_CELLS } from "$lib/icons.generated.js";

interface Case { kind: "request" | "report"; status: string; progress: number | null; short: string; label: string; tone: string; icon: string; meter: number | null }
const { cases } = JSON.parse(readFileSync(new URL("../../../lib/status-cases.json", import.meta.url), "utf8")) as { cases: Case[] };

describe("status chips", () => {
  it.each(cases.map((item) => [`${item.kind} ${item.status}${item.progress == null ? "" : ` at ${item.progress}`}`, item] as const))("%s", (_name, item) => {
    const chip = item.kind === "report" ? reportChip(item.status) : requestChip({ status: item.status, progress: item.progress });
    expect({ short: chip.short, label: chip.label, tone: chip.tone, icon: chip.icon, meter: chip.progress })
      .toEqual({ short: item.short, label: item.label, tone: item.tone, icon: item.icon, meter: item.meter });
  });

  it("covers every request status", () => {
    expect(new Set(cases.filter((item) => item.kind === "request").map((item) => item.status))).toEqual(new Set(REQUEST_STATUSES));
  });

  it("names only icons the TV's sheet draws", () => {
    for (const item of cases) expect(ICON_CELLS).toHaveProperty([item.icon]);
  });
});
