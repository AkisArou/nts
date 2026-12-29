// Which gate steps a change owes: one table from folders to steps.
//
// `changeSteps` takes every path a change touches and answers what runs before
// it lands, what the full check runs for it afterwards, and which tooling test
// files it owes. Several changes landing together ask once, with the union of
// their paths.
//
// The rules are coarse on purpose. A path takes every row that matches it, and
// a path no row matches runs everything, so a new folder is checked in full
// until it has a row. Code runs every Rust test target: nothing here follows
// what one test reads. The code that asks is main's, so a change cannot narrow
// its own check.
import { spawnSync } from "node:child_process";
import { posix } from "node:path";
import { gitArguments } from "./git-arguments/main.ts";
import { STEPS, stepPrerequisites } from "./step-table.mjs";
import { COMPILER_TOOLING_TESTS, isToolingTest, toolingNeedsCompiler } from "./tooling-discovery.ts";

/** Every change: the checks that only read the tree, seconds each. `gate-inputs` takes minutes, and runs after landing. */
const TREE = STEPS.filter(step => step.treeOnly && step.name !== "gate-inputs").map(step => step.name);
const CODE = ["build", "clippy", "tests", "test262", "provider-resolution-census"];
const TOOLING = ["tooling", "services-smoke"];

/**
 * A row of the table. `steps` run before landing. `tests` names the tooling
 * test files, besides every test whose imports reach the path: "own" is the
 * path's own folder, "compiler" the fixed group that runs the compiler, "all"
 * the suite, and a folder that folder's tests. The full check runs every step
 * for the path, unless `after` says "nothing".
 */
export type Row = {
  name: string; paths: RegExp; steps?: readonly string[];
  tests?: readonly ("own" | "compiler" | "all" | `tooling/${string}/`)[]; after?: "nothing";
};

/** Expectations the compiler's own steps are held to, kept beside the tools that read them. */
const EXPECTATIONS = String.raw`(?:conformance\/(?:[^/]+\.known|audit-incidental|compiled-axis\.floor|missing-exports|unclaimed-reviewed)|gate\/(?:definitions|example-refusals|gjs-c-expectations\.json|rust-runtime-(?:inputs|path-debt)\.json|times\.tsv)|records\/native-count-acceptances\.json)$`;

export const ROWS: readonly Row[] = [
  { name: "docs", paths: /^(?:docs|licenses)\/|^[^/]+\.md$|^(?:LICENSE|NOTICE|\.ignore)$/, after: "nothing" },
  // The benchmark groups are declared in these pages.
  { name: "benchmark groups", paths: /^docs\/(?:foundations\/|primitives\.md$|language\/async\.md$)|^benchmarks\/cases\//, steps: TOOLING, tests: ["tooling/bench/"] },
  { name: "issue forms", paths: /^\.github\//, steps: ["tooling"], tests: ["tooling/tasks/"], after: "nothing" },

  { name: "code", paths: /^(?:compiler|runtime|tests|benchmarks|build|third_party)\/|\.rs$|^(?:Cargo\.(?:toml|lock)|rust-toolchain\.toml|rustfmt\.toml)$/, steps: [...CODE, "tooling"], tests: ["compiler"] },
  // Read by Rust tests, and run by them: the config package, the pinned inputs' recipes and the platform scripts.
  { name: "code the Rust tests run", paths: /^tooling\/(?:android|apple|bootstrap|config|jvm|memory|windows)\/(?!.*\.test\.ts$)/, steps: [...CODE, "tooling"], tests: ["compiler"] },
  { name: "records the Rust tests read", paths: /^results\/(?:oracle-counts\/|builtin-study\/|differential-call-costs\/|compile-|benchmarks\/count-(?:bands|settle-warmups)\.json$)/, steps: CODE },
  { name: "example programs", paths: /^tests\/programs\//, steps: ["expect-ir", "example-refusals"] },
  { name: "memory cases", paths: /^tests\/memory\//, steps: ["memory"] },
  { name: "outcomes", paths: /^tests\/outcomes\//, steps: ["jvm-verifies"] },

  // A compiler change edits these with its fixtures. They owe the tests that read them.
  { name: "expectations", paths: new RegExp(`^tooling/${EXPECTATIONS}`), steps: TOOLING },
  { name: "tooling", paths: new RegExp(`^tooling/(?!${EXPECTATIONS})[^/]+/`), steps: TOOLING, tests: ["own"] },
  // Every step runs on this code, and every tooling test in its runner.
  { name: "gate and landing code", paths: new RegExp(`^tooling/(?!${EXPECTATIONS})(?:gate|landing)/(?!.*\\.test\\.(?:ts|mjs)$)`), steps: TOOLING, tests: ["all"] },
  // Tools write these, and the tree checks read them.
  { name: "run records", paths: /^results\/(?:tooling-types\/|benchmarks\/(?:runs\/|full\.md$))/, after: "nothing" },
  { name: "records", paths: /^results\/(?!tooling-types\/|benchmarks\/(?:runs\/|full\.md$))/, steps: ["test262", "tooling"], tests: ["tooling/records/", "tooling/bench/"] },

  // What every step runs on.
  { name: "the gate's runner", paths: /^tooling\/(?:inputs\/|differential\/command-entry\/|gate\/(?:all\.sh|run\.mjs|step-table\.mjs|pinned\.sh|tokens?\.)|tsconfig\.json$)/, steps: [...CODE, ...TOOLING], tests: ["all"] },
];

/** The scripts of the landing steps a tooling change can break: a module one imports runs its step. */
const SCRIPTS: Readonly<Record<string, string>> = {
  "tooling/gate/build.ts": "build", "tooling/gate/clippy.ts": "clippy", "tooling/gate/tests.mjs": "tests", "tooling/census/audit.ts": "test262",
};

/** What the rules read of the changed tree. */
export type Tree = {
  /** The tooling test files. */
  tests: readonly string[];
  /** The Cargo package folders under tooling/, each ending in `/`. */
  crates: readonly string[];
  /** A path to the files that import it, or name it by its own relative URL. */
  importers: ReadonlyMap<string, ReadonlySet<string>>;
  /** The tooling files a Rust source names. */
  rustNamed: ReadonlySet<string>;
};

export type ChangeSteps = {
  /** What runs before the change lands. */
  steps: string[];
  /** Every step the change can affect: `steps`, and what the full check runs after it. */
  reach: string[];
  /** The tooling test files the `tooling` step runs, or null for all of them. */
  tooling: string[] | null;
  /** The paths no row matches, each of which runs everything. */
  unmapped: string[];
};

/** `path` and every file whose imports reach it. */
function reaching(path: string, importers: Tree["importers"]): Set<string> {
  const seen = new Set([path]);
  for (const at of seen) for (const importer of importers.get(at) ?? []) seen.add(importer);
  return seen;
}

/** The steps the paths of a change owe. A rename is two paths. */
export function changeSteps(paths: readonly string[], tree: Tree): ChangeSteps {
  const steps = new Set(TREE), tests = new Set<string>(), unmapped: string[] = [], everyStep = STEPS.map(step => step.name);
  let all = false, affects = false;
  const apply = (row: Row, path: string) => {
    for (const step of row.steps ?? []) steps.add(step);
    if (row.after !== "nothing") affects = true;
    for (const group of row.tests ?? []) {
      if (group === "all") all = true;
      else if (group === "compiler") for (const test of COMPILER_TOOLING_TESTS) tests.add(test);
      else {
        const folder = group === "own" ? `${path.split("/", 2).join("/")}/` : group;
        for (const test of tree.tests) if (test.startsWith(folder)) tests.add(test);
      }
    }
  };
  const code = ROWS.find(row => row.name === "code")!;
  for (const path of paths) {
    const rows = ROWS.filter(row => row.paths.test(path));
    // A tooling crate's own files, and a tooling file a Rust source names, are code too.
    if (!isToolingTest(path) && (tree.rustNamed.has(path) || tree.crates.some(crate => path.startsWith(crate)))) rows.push(code);
    for (const row of rows) apply(row, path);
    for (const reached of reaching(path, tree.importers)) {
      if (SCRIPTS[reached]) steps.add(SCRIPTS[reached]);
      if (isToolingTest(reached)) { tests.add(reached); steps.add("tooling"); }
    }
    if (!rows.length) { unmapped.push(path); for (const row of ROWS) for (const step of row.steps ?? []) steps.add(step); all = affects = true; }
  }
  const tooling = all ? null : [...tests].filter(test => tree.tests.includes(test)).sort();
  if (tooling?.length === 0) steps.delete("tooling");
  if (steps.has("tooling") && toolingNeedsCompiler(tooling)) steps.add("build");
  for (const step of steps) for (const needed of stepPrerequisites(STEPS.find(row => row.name === step))) steps.add(needed);
  // The gate's order, whatever order the paths came in.
  const chosen = everyStep.filter(step => steps.has(step));
  return { steps: chosen, reach: affects ? everyStep : chosen, tooling: steps.has("tooling") ? tooling : [], unmapped };
}

const REFERENCE = String.raw`["'](?:\.{1,2}/|tooling/)[^"'\n\s]*(?=["'])`;

/** Git could not be read: the change is held and selected again, never refused. */
export class SelectionUnavailable extends Error { readonly code = "NTS_SELECTION_INFRASTRUCTURE"; }

/** The changed tree at `revision`, from two git reads: nothing is checked out. */
export function readTree(root: string, revision: string): Tree {
  const git = (args: string[], statuses = [0]) => {
    const run = spawnSync("git", gitArguments(args), { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
    if (run.error || !statuses.includes(run.status!)) throw new SelectionUnavailable(`git ${args[0]} at ${revision} failed: ${run.error?.message ?? run.stderr.trim()}`);
    return run.stdout;
  };
  const files = git(["ls-tree", "-r", "-z", "--name-only", revision, "--", "tooling"]).split("\0").filter(Boolean);
  const importers = new Map<string, Set<string>>(), rustNamed = new Set<string>();
  // Records are `<revision>:<file>\0<text>\n`. Status 1 is a tree with no reference.
  for (const line of git(["grep", "--no-line-number", "--no-column", "--no-color", "-zPoI", "--full-name", "-H", "-e", REFERENCE, revision, "--", "*.ts", "*.mts", "*.mjs", "*.rs"], [0, 1]).split("\n")) {
    const at = line.indexOf("\0");
    if (at < 0) continue;
    const file = line.slice(revision.length + 1, at), text = line.slice(at + 2).replace(/[?#].*/, "");
    const relative = text.startsWith("."), rust = file.endsWith(".rs");
    if (!relative && !rust) continue;
    const target = posix.normalize(relative ? posix.join(posix.dirname(file), text) : text);
    if (rust) { if (target.startsWith("tooling/")) rustNamed.add(target); continue; }
    let known = importers.get(target);
    if (!known) importers.set(target, known = new Set());
    known.add(file);
  }
  return {
    tests: files.filter(isToolingTest), importers, rustNamed,
    crates: files.filter(path => /^tooling\/[^/]+\/Cargo\.toml$/.test(path)).map(path => path.slice(0, -"Cargo.toml".length)),
  };
}
