// The landing selection of a change: the steps change-steps.ts's table gives
// its paths, costed for this machine. The service runs main's code, so main's
// table judges every change.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { changeSteps, readTree, SelectionUnavailable } from "../gate/change-steps.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { INVENTORY_STEPS } from "../gate/landing-inventory-output.ts";
import { STEPS } from "../gate/step-table.mjs";
import type { Selected } from "./service.ts";
import { costLookup, landingSelection, readBaseline, readLandingCosts, readToolingSlow, toolingScope, type Budget, type StepRow } from "./selection.ts";

const ROWS = new Map<string, StepRow>((STEPS as StepRow[]).map(row => [row.name, row]));
const SLOW_LIST = "tooling/gate/tooling-slow.json", STEP_TABLE = "tooling/gate/step-table.mjs";

/** A committed file's text, or null when the commit has none. */
function committedText(root: string, revision: string, path: string): string | null {
  const shown = spawnSync("git", gitArguments(["show", `${revision}:${path}`]), { cwd: root, encoding: "utf8", maxBuffer: 16 << 20 });
  return shown.status === 0 ? shown.stdout : null;
}
const textOr = <T>(read: () => T, otherwise: T): T => { try { return read(); } catch { return otherwise; } };

/** What landing `paths` between `base` and `tip` runs, costed from the landing check's own record at `costs`. */
export function ruleSelect(root: string, costs: string, budget: Budget): (base: string, tip: string, paths: string[]) => Selected {
  return (base, tip, paths) => {
    const tree = readTree(root, tip), chosen = changeSteps(paths, tree);
    // A step the change removes has nothing left to run.
    const table = committedText(root, tip, STEP_TABLE);
    if (table === null) throw new SelectionUnavailable(`${STEP_TABLE} at ${tip} could not be read`);
    const has = (step: string) => table.includes(`name: "${step}"`);
    const steps = [...new Set([...chosen.steps, ...INVENTORY_STEPS])].filter(has), reach = chosen.reach.filter(has);
    const tooling = steps.includes("tooling")
      ? toolingScope(chosen.tooling, readToolingSlow(committedText(root, base, SLOW_LIST)), readToolingSlow(committedText(root, tip, SLOW_LIST))) : undefined;
    const kind = steps.includes("tests") ? "rust" as const : "other" as const;
    const baseline = textOr(() => readBaseline(readFileSync(join(root, "tooling/gate/times.tsv"), "utf8")), new Map());
    const selection = landingSelection({
      steps, reach, rows: ROWS, budget, cost: costLookup(readLandingCosts(costs), baseline, kind, ROWS, budget),
      ...(tooling ? { tooling, toolingShare: (tooling.files?.length ?? tree.tests.length) / Math.max(1, tree.tests.length) } : {}),
    });
    return { selection, kind, interop: null, doctests: null, ...(tooling ? { tooling } : {}) };
  };
}
