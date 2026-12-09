// The landing selection over the real rules: what owed-range.ts says a range
// owes -- the union of both endpoints' rules, each evaluated in its own
// committed tree, so a change cannot narrow its own check -- mapped through
// the LANDING table of the code that runs it, which for the service is main's.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { INVENTORY_STEPS } from "../gate/landing-inventory-output.ts";
import { isToolingTest } from "../gate/tooling-discovery.ts";
import { selectRange, type RangeSelection } from "../gate/owed-range.ts";
import { owedRustTestTargets } from "../gate/rust-target-reach.ts";
import { inCorpus, LANDING } from "../gate/owed.mjs";
import { STEPS } from "../gate/step-table.mjs";
import type { Selected } from "./service.ts";
import { costLookup, landingSelection, owedReach, owedToolingScope, readBaseline, readLandingCosts, readToolingSlow, recompilesRust, testsShare, type Budget, type StepRow, type Table, type ToolingScope } from "./selection.ts";

const ROWS = new Map<string, StepRow>((STEPS as StepRow[]).map(row => [row.name, row]));

/** A committed file's text, or null when the commit has none. */
function committedText(root: string, revision: string, path: string): string | null {
  const shown = spawnSync("git", gitArguments(["show", `${revision}:${path}`]), { cwd: root, encoding: "utf8", maxBuffer: 16 << 20 });
  return shown.status === 0 ? shown.stdout : null;
}
/** How many tooling test entries `revision` holds: the share a narrowed scope runs is measured against it. */
function toolingEntries(root: string, revision: string): number {
  const listed = spawnSync("git", gitArguments(["ls-tree", "-r", "-z", "--name-only", revision, "--", "tooling"]), { cwd: root, encoding: "utf8", maxBuffer: 64 << 20 });
  if (listed.status !== 0) throw new Error(`git ls-tree ${revision} failed: ${listed.stderr}`);
  return listed.stdout.split("\0").filter(isToolingTest).length;
}
const SLOW_LIST = "tooling/gate/tooling-slow.json";
/** The landing's tooling scope for `base..tip`, from the rules' steps and scope and both slow lists. */
export function landingToolingScope(root: string, base: string, tip: string, steps: readonly string[] | "all", scope: string | null): ToolingScope | undefined {
  if (steps !== "all" && !steps.includes("tooling")) return undefined;
  return owedToolingScope(steps, scope, readToolingSlow(committedText(root, base, SLOW_LIST)), readToolingSlow(committedText(root, tip, SLOW_LIST)));
}

/** The selection for `base..tip` in the repository at `root`, costed from the landing check's record `costs`
 * and, for a narrowed tests step, the landing tree's per-target record `testCosts` (gate-costs/tests.json).
 * `select` is the range's rule evaluation; a test supplies its answer. */
export function ruleSelect(root: string, costs: string, budget: Budget, testCosts?: string, select: (root: string, range: string) => RangeSelection = selectRange): (base: string, tip: string, paths: string[]) => Selected {
  return (base, tip, paths) => {
    const range = select(root, `${base}..${tip}`);
    const catalogue = range.views[range.views.length - 1]!.catalogue;
    const rules = range.views.flatMap(view => view.rules);
    const compilePaths = new Set(range.views.flatMap(view => view.rustCompilePaths ?? []));
    const kind = recompilesRust(paths, path => compilePaths.has(path)) ? "rust" as const : "other" as const;
    const baseline = (() => { try { return readBaseline(readFileSync(join(root, "tooling/gate/times.tsv"), "utf8")); } catch { return new Map(); } })();
    // Only a change that owes the tooling step has a scope or slow deferrals.
    const tooling = landingToolingScope(root, base, tip, range.checks.steps, range.checks.tooling ?? null);
    const entries = tooling ? toolingEntries(root, tip) : 0;
    const runs = !tooling ? 0 : tooling.files === null ? entries - tooling.deferred.length : tooling.files.length;
    // The Rust test targets the change owes, when it owes the tests step narrowed.
    const owedTests = owedRustTestTargets(range.checks), rust = Array.isArray(owedTests) ? owedTests : undefined;
    const share = rust && testCosts ? testsShare((() => { try { return readFileSync(testCosts, "utf8"); } catch { return null; } })(), rust) : undefined;
    const selection = landingSelection({
      owed: { steps: range.checks.steps === "all" ? "all" : [...new Set([...range.checks.steps, ...INVENTORY_STEPS])], reach: owedReach(rules, catalogue) }, paths, catalogue, table: LANDING as Table, inCorpus, rows: ROWS,
      cost: costLookup(readLandingCosts(costs), baseline, kind, ROWS, budget), budget,
      ...(tooling ? { tooling } : {}), ...(entries > 0 ? { toolingShare: Math.min(1, Math.max(0, runs) / entries) } : {}),
      ...(share ? { testsShare: share } : {}),
    });

    return { selection, kind, interop: range.checks.interop, doctests: range.checks.doctests ?? null, ...(tooling ? { tooling } : {}), ...(rust ? { rust } : {}),...(range.rustRecords?{rustRecords:range.rustRecords}:{}),...(range.absent?{absent:range.absent}:{}) };
  };
}
