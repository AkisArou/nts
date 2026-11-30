import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { committedInventory, revParse } from "../landing/git.ts";
import type { RecordFamily } from "../records/recorder-core.ts";
import { durableBytes } from "./durable-record.ts";
import { FULL_GATE_RECORD, parseFullGateRecord } from "./full-gate-census.ts";
import { checkedInventoryOutput, inventoryDigest } from "./landing-inventory-output.ts";

const name = "full-gate inventory";
const body = (text: string) => parseFullGateRecord(JSON.parse(text));
const source = (root: string) => inventoryDigest(committedInventory({ root }, revParse({ root }, "HEAD"), FULL_GATE_RECORD));

export const fullGateFamily: RecordFamily = {
  scope(_root, context) {
    const { scope: _scope, ...family } = fullGateFamily;
    const run = context?.recordingRun;
    return { ...family, afterRuns(root, _before, say) {
      try {
        if (!run) throw Error("there is no green core run for the full-gate inventory");
        const summary = JSON.parse(readFileSync(join(run, "summary.json"), "utf8")) as {
          verdict?: string; identities?: { commit?: string }; environment?: { canonical?: boolean };
          steps?: { name: string; verdict: string; origin?: unknown }[];
        };
        if (summary.verdict !== "green" || summary.identities?.commit !== revParse({root}, "HEAD") || summary.environment?.canonical !== true ||
            !summary.steps?.some(step => step.name === "gate-inputs" && step.verdict === "PASS" && step.origin === undefined))
          throw Error("the full-gate inventory needs this checkout's own passing census in a green core");
        durableBytes(join(root, FULL_GATE_RECORD), checkedInventoryOutput(run, "gate-inputs").body);
        return 0;
      } catch (error) {
        say(`full-gate inventory: ${String(error)}`);
        return 1;
      }
    } };
  },
  pending: () => [],
  files: () => [FULL_GATE_RECORD],
  records: () => [FULL_GATE_RECORD],
  runs: () => [],
  audit(_file, before, after) {
    assert.ok(before, "the accepted full-gate inventory is missing");
    body(before);
    body(after);
    return [name];
  },
  rows: () => null,
  changes: (kind, record, before, after) => [{ kind, record, case: name, key: name, before, after }],
  validate(row, bad) {
    if (row.key !== name || row.case !== name || row.before === null || !/^[a-f0-9]{64}$/.test(row.sources))
      bad(row, "expected one complete measured census against an accepted inventory");
    for (const text of [row.before, row.after]) {
      try { body(text ?? ""); }
      catch { bad(row, "invalid full-gate inventory"); }
    }
  },
  merge: (_file, _text, rows) => rows[0]!.after,
  sourceDigests: (root, names) => names.length ? new Map([[name, source(root)]]) : new Map(),
};
