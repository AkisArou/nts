import {ToolingInstrumentError} from './step-result.ts';
import {gitArguments} from "./git-arguments/main.ts";
import {cargoRustRuntimeTargets} from "./rust-runtime-declarations.ts";
import {cargoMetadata,cargoCompileTargets,cargoRuntimeLinkageFromMetadata} from './cargo-inputs.ts';
import {readDependencyCatalog} from '../inputs/dependency-catalog.ts';
// Which checks does this change owe? Takes the change, not the author's
// reading of it, and prints the checklist.
//
//   node tooling/gate/owed.mjs                  uncommitted and untracked changes
//   node tooling/gate/owed.mjs --since <rev>    everything since <rev>, plus uncommitted
//   node tooling/gate/owed.mjs --commit <rev>   one commit's changes
//   node tooling/gate/owed.mjs --range <a>..<b> the commits after <a> up to <b>, and
//                                               nothing uncommitted: what a landing gates
//   node tooling/gate/owed.mjs --run            also run the owed gate steps
//   node tooling/gate/owed.mjs --self-test
//   node tooling/gate/owed.mjs --full-census [--record [--initialize]] [--json]
//
// Invalid arguments are refused before repository discovery or selection.
//
// # Why
//
// On 2026-09-27 several of the compiler lane's commits were corrections of
// the ones before, and **none needed a new measurement**. Each was caught by
// a check that already existed and was not run:
//
//   - an example that aborts on the JVM, shipped after running it on C only;
//   - a backend check landed as an error against written advice, red for twelve
//     hours on one example;
//   - a name added to build-floor.sh's BLOCKED list, whose never-run loop then
//     built into the shared addon directory and turned `addons` red for every
//     lane.
//
// The rules were obvious in hindsight and none was in front of the author at
// the moment. A list of rules is read by nobody, so this takes the change as
// its input: the paths `git` says were touched, and whether they are new.
//
// # What a path owes, when no rule names it
//
// **A path no rule matches owes the full gate**: a list of rules is a claim
// about what each path reaches, and a path nobody thought about is exactly the
// one whose reach nobody knows. Three maps derived from the tree narrow that
// before the default applies, so a rule does not have to be written for every
// file:
//
//   - **the crate graph** (`cargo metadata`): a change in a crate is a change
//     in every crate that depends on it, so `compiler/semantic-schema` owes
//     what `compiler/core` and every backend owe, through them;
//   - **the corpora's tsconfigs and targets**: a file a gated program's
//     tsconfig includes (`files`, `include`, `extends`, `paths`), or that a
//     target its nts.config.ts builds for brings in, is an input to the steps
//     that compile that corpus -- runtime/chromium/dom/types/*.d.ts is part of
//     three blockers fixtures, so it owes `blockers`, and `target.chromium()`
//     brings it to an interop project, so it owes `interop`;
//   - **what each step runs**: the files all.sh's step bodies name, and what
//     those scripts name and import in turn, owe that step.
//
// The runner itself (all.sh, run.mjs, the tokens, pinned.sh) owes the full gate.
// A program's imports beyond its tsconfig are not followed: such a file is
// matched by a rule or by nothing, and nothing is the full gate.
//
// # Two kinds of arm
//
// **Gate steps**, by the name `all.sh` gives them. `--run` runs exactly those,
// in one `NTS_GATE_STEPS=... sh tooling/gate/all.sh` in the tree, so what runs
// is the gate's own command and not one resembling it, and a misspelt name
// fails there rather than selecting nothing. `build` goes first: most steps
// drive this tree's `target/release/nts`. The environment passes through, and
// a worktree's missing corpus inputs are the gate's to name, not this script's.
// The native frontend is part of the pinned compiler binary.
//
// **Everything else** is printed and left to the author: a comparison of two
// binaries, a sabotage, an announcement. The gate is a floor, not a
// comparison, so what it cannot say is exactly this list. `<before>` is a
// clean build of the base the change sits on and `<after>` a clean build with
// it -- never `target/release/nts`, which is whichever session linked last.
// Build both with `tooling/conformance/pin.ts <rev> [--worktree <dir>]`: a
// pin records its commit and what was applied, and every comparison tool then
// prints what separates the two arms, and how many of those commits touch
// what the binary is built from.

import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, globSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, normalize, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { preciseChange } from "./precise-changes.ts";
import { mergeRuleMetadata } from "./rule-metadata.ts";
import { selectRange, SelectionInfrastructureError, selectionInfrastructure, stepSuccessorProblem, withCommittedSelectorSource, withSelectorSources } from "./owed-range.ts";
import {parseNameStatus,contentChanges} from "./change-paths.ts";
import {discoverToolingTests,isToolingTest,readToolingTestExclusions,toolingNeedsCompiler,toolingTestStep,TOOLING_TEST_EXCLUSIONS} from "./tooling-discovery.ts";
import {lintsPath} from "./test-code.ts";
import { STEP_SUCCESSORS } from "./step-successors.ts";
import { STEPS, stepPrerequisites } from "./step-table.mjs";
import { programOracleConsumers } from "./program-oracle-consumers.ts";
import { closeModuleGraphOwners, moduleGraph } from "./module-closure.ts";
import { projectInputBatch } from "./project-input-batch.ts";
import { corpusProjectsFor } from "./corpus-region.ts";
import { installationPins } from "../inputs/dependency-inputs.ts";
import {readerObservationDependency,readerObservationIndex,readerDependencyIndex} from './reader-observations.ts';
import {removedProjectMatches,withRemovedProjectMatches} from './project-discovery.ts';
import {rustSelectorTrust,RUST_RUNTIME_DECLARATIONS} from './rust-selector-selection.ts';
import {bindRustRuntimeDeclarations,readRustRuntimeManifest} from './rust-runtime-declarations.ts';
import {withRustSelectorSource} from './rust-selector-write.ts';
import {sameOracleObservation} from '../differential/oracle-runtime.ts';
import {matchesModuleMember,selectionInput} from "./reader-inputs/main.ts";
import {collectFullGateCensus,FULL_GATE_RECORD,runFullGateCensus} from "./full-gate-census.ts";
import {emitInventory,inventoryPolicy} from "./landing-inventory-output.ts";
import {improvedLine} from "../records/pending.ts";
import {binariesRun,pathAttributes,rustTargetReach} from "./rust-target-reach.ts";
import {cargoBuildInputScopes,cargoBuildProducers,cargoCompileInventory,coversCompileInput} from './rust-compile-inputs.ts';
import {checkTestLayout} from "./test-layout.ts";
export {parseNameStatus} from "./change-paths.ts";
/** `corpusProjects`: how the graph reads compiled-program corpus projects
 * (corpus-region.ts), as a selection chose it from its changes (corpusMode);
 * absent, every Program is built and no region applies. `corpusChanges`: a
 * declared selection's changed paths, whose own compiled-program declarations
 * are new to this graph and so are read checked. `projectSlots` is a grant
 * the calling step already holds for project reads.
 * @typedef {import('./rust-selector-selection.ts').RustSelectorOptions&{readonly projectBase?:Pick<import('./owed-range.ts').CommittedSelectorSource,'tree'|'revision'>;readonly corpusProjects?:import('./corpus-region.ts').CorpusProjects;readonly corpusChanges?:readonly string[];readonly projectSlots?:number}} StepSelectorOptions */
/** @typedef {import('./module-closure.ts').InputSnapshot['projectMatches'][number]&{steps:Set<string>}} StepProjectMatch */

const USAGE = `usage: node tooling/gate/owed.mjs [--since <rev> | --range <base>..<tip>] [--run]
       node tooling/gate/owed.mjs --commit <rev>
       node tooling/gate/owed.mjs --self-test
       node tooling/gate/owed.mjs --full-census [--record [--initialize]] [--json]
       node tooling/gate/owed.mjs   (working-tree and untracked changes)
`;
const VALUE_ARGUMENTS = new Set(["--since", "--commit", "--range"]);
const SWITCH_ARGUMENTS = new Set(["--run", "--self-test", "--full-census", "--record", "--initialize", "--json"]);

/** Validate the complete request before Git or a derived-input graph is read.
 * @param {string[]} argv */
export function validateArguments(argv) {
  const seen = new Set();
  for (let index = 0; index < argv.length; index++) {
    const arg = argv[index];
    if (arg === undefined) throw new Error("missing argument");
    if (!VALUE_ARGUMENTS.has(arg) && !SWITCH_ARGUMENTS.has(arg)) throw new Error(`unknown argument ${arg}`);
    if (seen.has(arg)) throw new Error(`repeated argument ${arg}`);
    seen.add(arg);
    if (VALUE_ARGUMENTS.has(arg)) {
      const value = argv[++index];
      if (!value || value.startsWith("-")) throw new Error(`${arg} requires a value${value ? `; got ${value}` : ""}`);
    }
  }
  if (seen.has("--full-census")) {
    for (const arg of seen) if (!["--full-census", "--record", "--initialize", "--json"].includes(arg))
      throw new Error(`${arg} cannot be combined with --full-census`);
    if (seen.has("--initialize") && !seen.has("--record")) throw new Error("--initialize requires --record");
  } else {
    for (const arg of ["--record", "--initialize", "--json"]) if (seen.has(arg)) throw new Error(`${arg} requires --full-census`);
    if (seen.has("--self-test") && seen.size !== 1) throw new Error("--self-test cannot be combined with other arguments");
    const selectors = [...seen].filter(arg => VALUE_ARGUMENTS.has(arg));
    if (selectors.length > 1) throw new Error(`${selectors.join(" and ")} select different changes; choose one`);
    if (seen.has("--run") && seen.has("--commit")) throw new Error("--run with --commit would gate today's tree for another commit's change");
  }
}

const IS_COMMAND = Boolean(process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href);
if (IS_COMMAND) {
  try {validateArguments(process.argv.slice(2));}
  catch (error) {
    process.stderr.write(`owed.mjs: ${error instanceof Error ? error.message : String(error)}\n\n${USAGE}`);
    process.exit(2);
  }
}

/**
 * The tree whose change is asked about: the one the command is run from, not
 * the one this script lives in. "The repo" is two things here -- the rules
 * travel with the script, the change belongs to the worktree you stand in --
 * and every task works in a tree of its own. Resolving it from the script's path
 * answered, confidently, about the shared checkout's uncommitted files. The
 * `--commit` mode reads history and could not show it.
 */
const invocationDirectory = process.cwd();
function selectorTree() {
  return once("tree-root", () => execFileSync("git", gitArguments(["rev-parse", "--show-toplevel"]),
    {cwd: invocationDirectory, encoding: "utf8"}).trim());
}

// Policy data and lexer/tool versions, as distinct from the derived project
// and reader graph. The range selector fingerprints these plus every loaded
// module before using candidate reach for a newly added path.
const FULL_SELECTOR_POLICY_DATA = [
  "tooling/config/src/target.ts",
  "tooling/gate/all.sh", "tooling/gate/run.mjs", "tooling/gate/comment-tokens.rs",
  TOOLING_TEST_EXCLUSIONS,
  "package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml",
];
// Data changes invalidate stable-selector reuse, but owe their actual readers
// rather than the full gate that a change to verdict policy owes.
export const SELECTOR_POLICY_DATA = [...FULL_SELECTOR_POLICY_DATA,
  "tooling/gate/rust-runtime-inputs.json", "results/gate-inputs/rust-runtime.json"];

export const TREE_CHECKS = ["rustfmt", "format", "reformat", "records", "old-paths", "primitives", "config", "licenses", "audit", "test-host", "tooling-types", "benchmark-identities"];
const LANDING_TREE_CHECKS = [...TREE_CHECKS, "rust-runtime-structure", "crate-rules"];
const benchmarkRecord = path => /^results\/benchmarks\/(?:runs\/[^/]+\.json|full\.md)$/.test(path);

/**
 * What each instrument asks, and of which kind -- because the failure this
 * file exists for is rarely "forgot to run a step". It is "ran four steps that
 * all asked one question". An unsound narrowing passed a fixture, two
 * differentials, a census reading -22 refusals and +146 definitions, and
 * clippy (2026-09): every one counted *whether* code compiles, and the defect
 * was a wrong answer -- and more code compiling is exactly what unsoundness
 * looks like from a reach instrument.
 *
 *   answers   what the program does, against node or against itself
 *   whether   whether code is emitted: a count, which rises with unsoundness too
 *   valid     whether an artefact or record is well-formed
 *   hygiene   the tree's own rules
 */
/**
 * The steps a landing does not run: the full run does, on a pin of main
 * (`tooling/census/full.ts`, plan phase 3).
 *
 * The gate grew to guard the real programs the lanes were building -- addons,
 * the profile, the runtime's integrity, interop, the device -- and every
 * landing paid for all of it, twenty-odd minutes of steps sharing a loaded
 * machine. That guards work nobody is doing while conformance drives the
 * compiler, and on 2026-10-15/16 it held main still for five hours: trains
 * halved over steps no landing in them touched. So a landing runs the core:
 * build, lint, tests, the recorded conformance rows, the programs on every
 * backend, outcomes, blockers, output validity and the representation facts.
 * These run in the full run instead, and one that goes red there is bisected
 * over the landings since the last.
 *
 * A rule whose path *is* a wide step's subject marks itself `wide`, and
 * still owes that step per landing: the N-API backend owes `addons`, a
 * runtime module its integrity, a step's own scripts that step. Moving a step
 * back into every landing is deleting it from this set.
 * Counted C/LLVM execution and allocation counts stay core: reference
 * counting is the shipping native mode, including placement/escape changes.
 */
/** The census each recorded test262 step implies: the whole run over the same backend's records. */
const CENSUS_OF = {
  "test262-cases": "test262-census-c", "test262-builtins-cases": "test262-census-c", "test262-rest-cases": "test262-census-c",
  "test262-llvm": "test262-census-llvm", "test262-jvm": "test262-census-jvm",
};

export const WIDE = new Set([
  "integrity",
  "integrity-runtime",
  "profile",
  "definitions",
  "compile-time",
  "compile-time-rc",
  "addons",
  "interop",
  "on-device",
  "dex",
  "react-sources",
  "divergence",
  "sweep",
  "bench-agree",
  "test262-census-c",
  "test262-census-llvm",
  "test262-census-jvm",
  "rust-inputs",
  "cargo-watch-parity",
]);

/**
 * **How each gate step runs in the landing check** (docs/workflow.md,
 * "Landing: the landing check"; tooling/landing/selection.ts applies it). The
 * rules below say which steps a change owes; this table says which of those
 * run before it lands, in ten minutes or less, and which the full check runs
 * after it has landed:
 *
 *   tree      a tree check: reads the tree and takes seconds
 *   as-is     runs as it is: a broken build, lint, unit test or gate tool on
 *             main would stop everyone, so it is never moved
 *   fixtures  runs as it is when the change touches one of `corpora` (owed.mjs's
 *             CORPORA): a fixture is checked by its own step before it lands.
 *             Owed for any other reason, it runs after landing
 *   sample    runs as `sample`, a sampled step on C, once all.sh defines it;
 *             after landing until then
 *   after     the full check runs it, after landing
 *
 * A `fixtures` or `sample` step that does not fit the ten minutes moves to the
 * full check, costliest first. Every step all.sh defines has a row, and the
 * self-test says so: a new step is placed when it is added.
 */
export const LANDING = {
  rustfmt: { form: "tree" },
  format: { form: "tree" },
  reformat: { form: "tree" },
  records: { form: "tree" },
  "old-paths": { form: "tree" },
  primitives: { form: "tree" },
  config: { form: "tree" },
  licenses: { form: "tree" },
  audit: { form: "tree" },
  "crate-rules": { form: "tree" },
  "unicode-freshness": { form: "as-is" },
  "jvm-members": { form: "as-is" },
  build: { form: "as-is" },
  "cargo-watch-parity": { form: "as-is" },
  clippy: { form: "as-is" },
  tests: { form: "as-is" },
  // The form of `tests` a change to a crate's comments owes.
  doctests: { form: "as-is" },
  tooling: { form: "as-is" },
  "test-host": { form: "tree" },
  // Owed by the test files and fixture modules it reads, and by its own modules.
  "test-timing": { form: "as-is" },
  "tooling-types": { form: "tree" },
  "services-smoke": { form: "as-is" },
  "gate-inputs": { form: "after" },
  "benchmark-identities": { form: "tree" },
  // The pin, the inventory and the features audit: seconds, and what a change
  // to a feature's classification owes for what it classified.
  test262: { form: "as-is" },
  outcomes: { form: "fixtures", corpora: ["the outcomes"] },
  blockers: { form: "fixtures", corpora: ["the blockers"] },
  examples: { form: "fixtures", corpora: ["the examples"] },
  "gjs-c": { form: "fixtures", corpora: ["the GTK ports"] },
  llvm: { form: "fixtures", corpora: ["the examples"] },
  "llvm-rc": { form: "fixtures", corpora: ["the examples"] },
  jvm: { form: "fixtures", corpora: ["the examples"] },
  rc: { form: "fixtures", corpora: ["the examples"] },
  "expect-ir": { form: "fixtures", corpora: ["the examples", "the bench cases"] },
  "example-refusals": { form: "fixtures", corpora: ["the examples"] },
  benches: { form: "fixtures", corpora: ["the bench cases"] },
  memory: { form: "fixtures", corpora: ["the memory cases"] },
  "typescript-oracles": { form: "sample", sample: "typescript-sample" },
  "program-oracles": { form: "sample", sample: "program-oracles-sample" },
  "typescript-c": { form: "sample", sample: "typescript-sample" },
  "typescript-llvm": { form: "sample", sample: "typescript-sample" },
  "typescript-jvm": { form: "sample", sample: "typescript-sample" },
  "test262-cases": { form: "sample", sample: "test262-sample" },
  "test262-builtins-cases": { form: "sample", sample: "test262-sample" },
  "test262-rest-cases": { form: "sample", sample: "test262-sample" },
  "test262-jvm": { form: "sample", sample: "test262-sample" },
  "test262-llvm": { form: "sample", sample: "test262-sample" },
  "test262-census-c": { form: "after" },
  "test262-census-llvm": { form: "after" },
  "test262-census-jvm": { form: "after" },
  "rust-runtime-structure": { form: "tree" },
  "rust-inputs": { form: "after" },
  integrity: { form: "after" },
  "integrity-runtime": { form: "after" },
  definitions: { form: "after" },
  "compile-time": { form: "after" },
  "compile-time-rc": { form: "after" },
  assembles: { form: "after" },
  "c-compiles": { form: "after" },
  types: { form: "after" },
  "provider-resolution-census": { form: "as-is" },
  // An outcomes fixture's JVM output verifies before it lands: a new fixture
  // whose dispatch decline jvm-declines.known does not classify reddened the
  // core twice in a day, and this step needs no program oracles, so it fits
  // beside the fixed steps. Owed for any other reason, it runs after landing.
  "jvm-verifies": { form: "fixtures", corpora: ["the outcomes"] },
  corpus: { form: "after" },
  "frontend-tsrs": { form: "after" },
  "react-sources": { form: "after" },
  profile: { form: "after" },
  sweep: { form: "after" },
  dex: { form: "after" },
  "on-device": { form: "after" },
  "bench-agree": { form: "after" },
  // Compared with the snapshot the full check accepted at verified, which no
  // landing has: the full check's core runs it after landing.
  "native-counts": { form: "after" },
  // The launch rows' whole programs on every backend: a few small programs.
  "launch-agree": { form: "fixtures", corpora: ["the bench cases"] },
  addons: { form: "after" },
  divergence: { form: "after" },
  interop: { form: "after" },
};
const LANDING_FORMS = new Set(["tree", "as-is", "fixtures", "sample", "after"]);

/** What is wrong with a landing table over the steps all.sh defines, or null. */
export function landingTableProblem(table, catalogue) {
  for (const step of catalogue) if (!Object.hasOwn(table, step)) return `all.sh defines step "${step}", which LANDING does not place`;
  for (const [step, row] of Object.entries(table)) {
    if (!catalogue.includes(step)) return `LANDING places "${step}", which all.sh does not define`;
    if (!row || !LANDING_FORMS.has(row.form)) return `LANDING gives "${step}" no landing form`;
    const keys = Object.keys(row).sort().join(",");
    if (row.form === "fixtures") {
      if (keys !== "corpora,form" || !Array.isArray(row.corpora) || row.corpora.length === 0) return `LANDING's fixtures step "${step}" names no corpora`;
      for (const name of row.corpora) if (!CORPORA.some((c) => c.name === name)) return `LANDING's "${step}" names corpus "${name}", which CORPORA does not define`;
    } else if (row.form === "sample") {
      if (keys !== "form,sample" || typeof row.sample !== "string" || !/^[a-z][a-z0-9-]*$/.test(row.sample)) return `LANDING's sampled step "${step}" names no sample step`;
      if (table[row.sample]?.form === "sample") return `LANDING samples "${step}" as "${row.sample}", which is itself sampled`;
    } else if (keys !== "form") return `LANDING's "${step}" has fields its form does not read`;
  }
  const tree = Object.keys(table).filter((step) => table[step].form === "tree").sort().join(" ");
  if (tree !== [...LANDING_TREE_CHECKS].sort().join(" ")) return `LANDING's tree checks (${tree}) are not LANDING_TREE_CHECKS`;
  return null;
}

/** Whether `path` is in the corpus `name` by its path, as a deleted or renamed fixture still is. */
export function inCorpus(name, path) {
  const corpus = CORPORA.find((c) => c.name === name);
  if (!corpus) throw new Error(`no corpus named ${name}`);
  return corpus.member.test(path);
}

export const ASKS = {
  build: ["hygiene", "does it build"],
  clippy: ["hygiene", "does it lint clean"],
  tests: ["answers", "do the unit tests pass, including the runtime tables"],
  "rust-runtime-structure": ["valid", "does every structurally reached Rust source have a runtime reader declaration"],
  "rust-inputs": ["valid", "does a change to every tracked file a Rust test opens owe the tests"],
  "cargo-watch-parity": ["valid", "do the selector's Rust compile readers match Cargo watches and dep-info"],
  doctests: ["answers", "do the doc examples of the touched Rust crates pass"],
  audit: ["valid", "do feature and exclusion classifications cite existing authorities and suite entries"],
  format: ["hygiene", "is runtime/c formatted"],
  rustfmt: ["hygiene", "is the Rust tree formatted"],
  examples: ["answers", "does every example answer as node does, on C"],
  "gjs-c": ["valid", "does every GTK port compile and link on C"],
  llvm: ["answers", "the same on LLVM"],
  "llvm-rc": ["answers", "the same on LLVM with reference counting"],
  jvm: ["answers", "the same on the JVM, whose verifier types what C (`T *`) and LLVM (`ptr`) agree on by construction"],
  dex: ["valid", "does d8 accept what the JVM backend emits"],
  "jvm-verifies": ["valid", "does the runtime's and the outcomes' JVM output load, verify and link -- the jvm step runs examples only"],
  rc: ["answers", "the same on C with reference counting, where a lifetime error shows"],
  outcomes: ["answers", "does each pinned defect still do exactly what it did"],
  "expect-ir": ["answers", "does every `// expect-ir:` representation fact in the corpora still hold, on each backend it names"],
  integrity: ["valid", "is every refusal, cut and location honest, over examples, blockers and outcomes"],
  "integrity-runtime": ["valid", "the same over the runtime"],
  definitions: ["whether", "did the runtime's reach go down, per module"],
  assembles: ["valid", "is the runtime's LLVM valid IR"],
  "c-compiles": ["valid", "does every runtime project's emitted C compile, including web-platform"],
  types: ["valid", "is the snapshot's type table consistent"],
  "provider-resolution-census": ["valid", "does every provider profile still choose what the resolution census records"],
  "bench-agree": ["answers", "does every backend build and agree on the benchmarks"],
  "native-counts": ["whether", "did any benchmark row's nts C or nts LLVM instruction count per op rise past its band of verified's"],
  "launch-agree": ["answers", "does each launch row's whole program print what node prints and end as node ends, on C, LLVM and the JVM"],
  memory: ["answers", "does counting leak or free twice, measured by live objects"],
  "example-refusals": ["valid", "is every example's recorded refusal row still exactly what lowering prints"],
  blockers: ["valid", "does every blocker still refuse with its `// expect:` line"],
  "test262-cases": ["answers", "does every recorded test/language case still do what it did, read from the printed diagnostics"],
  "test262-builtins-cases": ["answers", "the same over test/built-ins"],
  "test262-rest-cases": ["answers", "the same over test/annexB, test/staging and test/harness"],
  "test262-jvm": ["answers", "does every recorded test262 row on the JVM still do what it did"],
  "test262-llvm": ["answers", "the same on LLVM"],
  "test262-census-c": ["answers", "run whole on C, does every test262 directory hold its records, and which cases run now that no record has"],
  "test262-census-llvm": ["answers", "the same on LLVM"],
  "test262-census-jvm": ["answers", "the same on the JVM"],
  "program-oracles": ["answers", "one authenticated Node answer for each example and outcome program"],
  "unicode-freshness": ["hygiene", "do committed URL-host cases match the pinned offline Unicode source and Node oracle"],
  "jvm-members": ["hygiene", "are JVM member outputs fresh and reserved names exclusive to their catalogue"],
  "typescript-oracles": ["answers", "one authenticated Node reference for every TypeScript case the backend steps check"],
  "typescript-c": ["answers", "does every recorded TypeScript conformance case still do what it did, on C"],
  "typescript-llvm": ["answers", "does every recorded TypeScript conformance case still do what it did, on LLVM"],
  "typescript-jvm": ["answers", "does every recorded TypeScript conformance case still do what it did, on the JVM"],
  "benchmark-identities": ["valid", "do recorded benchmark compile rows name the current sources and compile driver, and does a count driver change leave no count acceptance at accepted main's driver"],
  // A corpus of its own, and the only step that compiles it: `any` as Erased
  // (093733f2d) left awfy-towers emitting C that clang rejects, and nothing a
  // lowering change owed pointed at it until another lane found it red.
  "benches": ["answers", "does every benchmarks/cases program still emit C that compiles and runs"],
  addons: ["valid", "does each runtime module build, load and publish something"],
  "compile-time": ["hygiene", "did NoGC lowering exceed its calibrated instruction budget (perf from exec)"],
  "compile-time-rc": ["hygiene", "did RC lowering exceed its calibrated instruction budget (perf from exec)"],
  profile: ["whether", "does runtime/node emit without a panic, under the refusal ceiling, above the definition floor"],
  interop: ["answers", "does every interop project build the way its README says and run"],
  divergence: ["valid", "do node's divergence instruments still hold"],
  sweep: ["answers", "does the value-kind cross-product agree on C"],
  corpus: ["valid", "does the recorded core population finish without frontend, HIR, compiler or backend failures"],
  "on-device": ["answers", "do the bench cases agree on java and dalvikvm, on a device"],
  test262: ["valid", "is the test262 pin reachable, the inventory and the features audit current"],
  config: ["valid", "are the nts.config.ts files coherent"],
  "react-sources": ["valid", "do the vendored React sources match their manifest"],
  "licenses": ["valid", "do full compiler dependency notices match the locked closure"],
  "crate-rules": ["hygiene", "does every crate in the Cargo graph have a rule here, so that no crate under it owes the full gate"],
  "frontend-tsrs": ["valid", "do native sources, adapter tests and every program's reachable capture graph pass"],
  primitives: ["valid", "does every name docs/primitives.md cites exist"],
  records: ["hygiene", "is every record number used once"],
  "old-paths": ["hygiene", "does anything sit or point where the corpora used to be"],
  reformat: ["hygiene", "no whitespace-only diffs"],
  tooling: ["valid", "do the gate's own tools pass their tests (tokens, owed)"],
  "test-host": ["hygiene", "do tooling tests and their dependencies obey host observation ownership"],
  "test-timing": ["hygiene", "is every timer and clock in a tooling test or fixture module an exact reviewed site"],
  "tooling-types": ["hygiene", "does every registered TypeScript project keep or lower its diagnostic counts"],
  "services-smoke": ["hygiene", "do both services still load from this tree and read the state the running services write"],
  "gate-inputs": ["hygiene", "does every newly placed gate input keep the full-fallback inventory from growing"],
};

/** The comparisons a lowering change owes, each with the question only it answers. */
const COMPARE = [
  { kind: "answers", asks: "which code is emitted: does every example answer as it did, case by case", run: "node tooling/differential/agree.mjs <before> <after>   # and NTS_BACKEND=llvm, NTS_BACKEND=jvm, NTS_RC=1" },
  { kind: "whether", asks: "whether code is emitted: which functions stopped, started, or lost their root", run: "node tooling/conformance/refusal-diff.ts <before> <after>   # 0 moves is not no effect" },
  { kind: "answers", asks: "expected neutral? neutral has two causes -- the construct is absent, or the arm never fired -- and only one is good: which runtime modules emit differently, and what node's tests say of them", run: "node tooling/conformance/emitted-diff.ts <before> <after> --axis" },
];

/**
 * What a change owes, as data. `when` sees one changed path and whether it is
 * new; `steps` are gate steps, `arms` what the gate cannot do, each a question
 * first. An arm with `if` depends on what the change *is* -- a type rule, a
 * representation -- which no path says; it is printed as a condition rather
 * than dropped.
 */
export const RULES = [
  { name: "tooling test collection policy", when: p => p === TOOLING_TEST_EXCLUSIONS, full: true, wide: true, steps: [], arms: [] },
  { name: "owner-emission cost reports", when: p => /^tooling\/gate\/owner-emission-calls(?:\.test)?\.ts$/.test(p), settled: true, steps: ["tooling"], arms: [] },
  { name: "tooling test discovery", when: p => p === "tooling/gate/tooling-discovery.ts", settled: true, steps: ["tooling"], arms: [] },
  { name: "shared ignored-input policy", when: p => p === ".gitignore", full: true, steps: [], arms: [] },
  {
    // Offline complete-AST comparison; its only gate consumer is its test.
    name: "the node transcription proof",
    when: (p) => /^tooling\/conformance\/node-transcription(?:\.test)?\.mjs$/.test(p),
    settled: true,
    steps: ["tooling"],
    arms: [{ kind: "answers", asks: "does the proof reject undeclared body or scaffolding changes", run: "node --test tooling/conformance/node-transcription.test.mjs" }],
  },
  {
    name: "the bundled Node native dependencies",
    when: p => /^build\/node-deps\//.test(p)
      || /^tooling\/bootstrap\/node(?:\.test)?\.ts$/.test(p)
      || p === "tooling/bootstrap/node_recipe.py"
      || /^tooling\/conformance\/(?:node-deps\.(?:ts|mjs)|c-tests\.sh)$/.test(p)
      || /^runtime\/node\/.*\.[ch]$/.test(p),
    steps: ["tests", "tooling", "licenses", "addons"],
    arms: [{ kind: "valid", asks: "do runtime and program ELFs avoid system Node dependency libraries", run: "the tests step runs CLI ELF/poisoned-discovery controls and every native Node C fixture; addon builds check their ELFs" }],
  },
  {
    name: "direct native probe links",
    when: p => /^runtime\/react\/upstream-compile\/tools\/(?:host-native-test|representation-probe)\.sh$/.test(p)
      || p === "tooling/sweep/probe.sh",
    settled: true,
    steps: ["tooling"],
    arms: [{ kind: "answers", asks: "does the standalone native wrapper still run its real fixture", run: "run the changed React native wrapper or tooling/sweep/probe.sh with one focused program from the committed tree" }],
  },
  {
    name: "the standalone tooling load experiment",
    when: p => p === "tooling/gate/tooling-load.ts",
    settled: true,
    steps: ["tooling"],
    arms: [{ kind: "answers", asks: "which tests fail only under admitted synthetic load", run: "run node tooling/gate/tooling-load.ts --out <fresh kept-scratch directory> in a named agent unit; inspect the completed round before starting another; this manual experiment is never a gate step" }],
  },
  {
    // Hand-run JVM backend instruments: no gate step runs either script, and
    // no test runs the scripts themselves. They are argument glue: every
    // decision -- which configs declines.sh asks and how a decline reads,
    // agrees-with-c.sh's comparison, its "compared nothing" failure, its
    // bounded diff and every exit -- is check-report/main.ts's, in
    // check-report.ts and check-command.ts, whose pure tests
    // (check-report-consumers.test.ts) run when those modules change (#1188).
    // A change to either script is proved by running it by hand.
    name: "the standalone JVM backend instruments",
    when: p => p === "tooling/gate/declines.sh" || p === "tooling/jvm/agrees-with-c.sh",
    settled: true, // No gate step and no test runs them.
    steps: [],
    arms: [
      { kind: "answers", asks: "which examples and bench cases does the JVM backend decline", run: "NTS_BIN=<jvm-built nts> sh tooling/gate/declines.sh   # silence, or only the standing declines the script names" },
      { kind: "answers", asks: "do the C and JVM backends answer identically where node is not the oracle", run: "NTS_BIN=<nts> sh tooling/jvm/agrees-with-c.sh   # ~5 min; must not end in \"compared nothing\"" },
      { kind: "valid", asks: "does each script still only pass its arguments to check-report/main.ts and its exit through, with no decision of its own", run: "read it against the declines, project and compare commands in tooling/differential/check-report/main.ts, then one hand run of each" },
    ],
  },
  // The Android gate invokes agrees-on-device.sh and dexes.sh. These exact
  // paths belong to separate, hand-run device instruments. on-device.sh calls
  // barrier.sh and runs its suites through hang-guard.sh, and
  // allocation-sweep.sh calls ref-bytes-on-device.sh.
  ...Object.entries({
    "allocation-sweep.sh": {
      asks: "what do the compiled and reference cases allocate on HotSpot and ART in a fresh bigint row",
      run: "sweep_root=\"$HOME/.cache/nts-scratch/${NTS_ISSUE:?set NTS_ISSUE to the issue number}\" && mkdir -p \"$sweep_root\""
        + " && sweep_dir=$(mktemp -d \"$sweep_root/allocation-sweep.XXXXXX\")"
        + " && sh tooling/android/allocation-sweep.sh \"$sweep_dir/out.tsv\" bigint"
        + " && awk -F '\\t' 'NR==2 && NF==5 && $1==\"bigint\" && $2~/^[0-9]+$/ && $3~/^[0-9]+$/ && $4~/^[0-9]+$/ && $5~/^[0-9]+$/ {measured=1} END {exit !(NR==2 && measured)}' \"$sweep_dir/out.tsv\"",
    },
    "aot-minima.sh": { asks: "what are the minimum AOT times across sittings", run: "sh tooling/android/aot-minima.sh awfy-permute" },
    "arm-barrier.sh": { asks: "does the ARM64 boot image emit a release store for the volatile field", run: "sh tooling/android/arm-barrier.sh" },
    "barrier.sh": { asks: "does ART emit the volatile publication barrier in the device suite", run: "sh tooling/android/barrier.sh" },
    "hang-guard.sh": { asks: "does each device suite still end, by its CPU bound or no-progress window, and pass when it is not hung", run: "sh tooling/android/on-device.sh" },
    "on-device.sh": { asks: "do the JVM backend's Java suites pass on ART", run: "sh tooling/android/on-device.sh" },
    "proxy-app.sh": { asks: "what proxy settings does the Android framework propagate to a real app", run: "sh tooling/android/proxy-app.sh" },
    "ref-bytes-on-device.sh": { asks: "what does the reference case allocate on HotSpot and ART", run: "sh tooling/android/ref-bytes-on-device.sh generator" },
  }).map(([script, proof]) => ({
    name: `the standalone Android instrument ${script}`,
    when: (/** @type {string} */ p) => p === `tooling/android/${script}`,
    settled: true,
    steps: [],
    arms: [{ kind: "answers", ...proof }],
  })),
  {
    name: "standalone native conformance probes",
    when: p => /^tooling\/conformance\/(?:binding-probe\.sh|fuzz-runtime\.mjs|native-link\.ts)$/.test(p),
    settled: true,
    steps: ["tooling"],
    arms: [{ kind: "answers", asks: "does the affected probe still build and run through the shared native plan", run: "run its focused fixture or module mode from the committed tree; retain its status and stdout" }],
  },
  {
    name: "the Unicode model and its runtime",
    when: (p) => /^compiler\/unicode\//.test(p) || /^runtime\/c\/nts_unicode/.test(p),
    // The version pin and the full-range census live in the tooling step
    // (tooling/gate/unicode-*.test.ts) and name no path here, so without
    // this rule a data or generator change would owe only what the crate
    // graph derives and the census that guards it would not run.
    steps: ["tooling"],
    arms: [],
  },
  {
    // This is a standalone validation driver, not an input to a gate step.
    // Its command policy is covered by the tracked-launch tooling audit;
    // execute its provider witness explicitly when changing the driver.
    name: "the standalone ICU validation driver",
    when: p => p === "runtime/ecmascript/tools/icu.ts",
    steps: ["tooling", "licenses"],
    arms: [
      { kind: "answers", asks: "does the changed ICU witness still validate", run: "NTS_BIN=<pinned compiler> node runtime/ecmascript/tools/icu.ts --string-case; run other affected witness modes explicitly" },
    ],
  },
  {
    // A crate the graph reaches with no rule of its own makes every crate
    // that links it owe the full gate (crateRules). The selector's own tests
    // and gate-inputs, which would see it, run after landing; this tree check
    // refuses it at landing. 3aa670f26c added tooling/bench-workload with no
    // rule and turned the full check's core red.
    name: "the Cargo crate graph against the crate rules",
    when: (/** @type {string} */ p) => p === "Cargo.lock" || /(^|\/)Cargo\.toml$/.test(p) || p === "tooling/gate/owed.mjs",
    steps: ["crate-rules"],
    arms: [],
  },
  {
    name: "compiler dependency notices",
    when: (p) => p === "Cargo.lock" || p === "NOTICE" || /(^|\/)Cargo\.toml$/.test(p) || /^(third_party|licenses|tooling\/licenses)\//.test(p),
    steps: ["licenses"],
    arms: [],
  },
  {
    name: "the native TypeScript frontend",
    // The corpus invariant snapshots every program, including a new fixture
    // whose source exposes capture demand not reached by previous programs.
    when: (p) => /^(third_party\/tsrs|compiler\/frontend-ts(?:rs)?|compiler\/semantic-schema|tests\/programs)\//.test(p),
    steps: ["frontend-tsrs"],
    arms: [],
  },
  {
    name: "workspace dependency and toolchain inputs",
    when: (p) => /^(Cargo\.(toml|lock)|rust-toolchain\.toml)$/.test(p),
    // Preserve the full core gate these shared inputs already owed.
    full: true,
    steps: ["frontend-tsrs"],
    arms: [],
  },
  {
    name: "a new Cargo manifest outside the workspace's crates",
    // Cargo and the tests' scratch owner (compiler/test-support/scratch.rs)
    // walk up from a crate reading each Cargo.toml for a `[workspace]`: a new
    // one between a crate and the root changes what every test reads.
    when: (/** @type {string} */ p, added = false) => added && /(^|\/)Cargo\.toml$/.test(p) && p !== "Cargo.toml" && !crates().has(dirname(p)),
    full: true,
    steps: [],
    arms: [],
  },
  {
    name: "a new example",
    when: (p, added) => added && /^tests\/programs\/[^/]+\/tsconfig\.json$/.test(p),
    steps: ["examples", "llvm", "llvm-rc", "jvm", "rc", "integrity"],
    arms: [
      { kind: "answers", asks: "does it agree on every backend -- by hand, because the differential reads the shared tree and cannot see an example not yet in it", run: "node tooling/differential/agree.mjs <after> --only=<example>   # and NTS_BACKEND=llvm, llvm+NTS_RC=1, jvm, NTS_RC=1" },
      { kind: "answers", asks: "does it guard the change: it must not agree on the binary before", run: "node tooling/differential/agree.mjs <before> <after> --only=<example>" },
      { kind: "hygiene", asks: "can a pinned gate see it", run: "commit it before a pinned gate run: a worktree gate cannot see an uncommitted example" },
    ],
  },
  {
    name: "an example changed",
    when: (p, added) => !added && /^tests\/(programs\/[^/]+|interop|workspace)\//.test(p),
    steps: ["examples", "llvm", "llvm-rc", "jvm", "rc"],
    arms: [],
  },
  {
    name: "the GTK port configurations",
    when: (/** @type {string} */ p) => /^tests\/gjs\//.test(p),
    steps: ["config"],
    arms: [],
  },
  {
    name: "lowering",
    when: (p) => /^compiler\/core\//.test(p),
    // The refusal tables are read by four steps, and a change that adds or
    // rewords a refusal moves them whatever it compiles: c3eeff139 gained
    // ~10 rows in 26 of 29 projects with program.c byte-identical.
    //
    // **And the recorded test262 sets**, the largest corpus a lowering change
    // reaches: on 2026-09-29 two changes that were green on every step above
    // regressed recorded passes by the hundred -- `any` as Erased (243, the
    // `var f;` shape) and generator expressions (112, private generator
    // methods; landed, and reddened main) -- and only these steps saw either.
    // A byte-identical emitted-diff does not clear them: it reads the runtime
    // corpus, which has no class declared in a block, no generator function
    // expression and no method handed out as a value, and three changes that
    // night emitted 29 of 29 projects identically while moving recorded rows.
    // Where evaluation goes missing is a site that decides "nothing to do"
    // from the wrong quantity: `typeof` answered from the type and skipped its
    // operand, a class declaration answered `Ok(())` and skipped its statics,
    // and a pattern that binds no names skipped its initializer. Each dropped
    // effects silently; two of them had made recorded passes hollow (21 rows
    // for `typeof`, 6 for the pattern).
    //
    // **And `jvm-verifies`, because a change that compiles more code publishes
    // the JVM's latent defects in it.** 1cf6a7ebe (`.then`) was green on every
    // step this rule listed and turned `jvm-verifies` red on main: buffer's
    // `module#init` stopped refusing, so two module-scope IIFEs compiled for the
    // first time, and the JVM left their `erased_call$raises` abstract. The `jvm`
    // step runs examples only; the runtime corpus is what `jvm-verifies` reads.
    //
    // **And the runtime corpus's other readers, and compile-time**, the step
    // written for a lowering that got slower: a lowering change reaches every
    // program the gate compiles, so addons, profile, assembles, memory,
    // bench-agree, corpus and dex read its output as much as examples does.
    steps: ["expect-ir", "examples", "gjs-c", "llvm", "llvm-rc", "jvm", "rc", "outcomes", "integrity", "integrity-runtime", "definitions", "example-refusals", "blockers", "test262-cases", "test262-builtins-cases", "test262-rest-cases", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm", "benches", "jvm-verifies", "compile-time", "addons", "profile", "assembles", "memory", "bench-agree", "corpus", "dex", "native-counts"],
    arms: [
      ...COMPARE,
      { if: "a type rule", kind: "answers", asks: "a generic class with two live instantiations appears in the corpus, never in a hand-written fixture", run: "the emitted-diff --axis above, and a full census per-case diff (conformance262.ts --rows, both binaries)" },
      { if: "a representation change", kind: "answers", asks: "only the JVM types references; C and LLVM agree by construction", run: "NTS_BACKEND=jvm node tooling/differential/agree.mjs <before> <after>" },
      { if: "it records, rewords or removes a refusal", kind: "whether", asks: "which refusal rows moved, and in which tables -- the byte-identical C cannot say. Blockers is not a formality behind the census here: it is the only corpus that holds a refusal about some constructs (an evolving type's, 2026-09-30, where every other step was green on a wrong phrasing)", run: "node tooling/census/messages.ts <before> <after>; the example-refusals, blockers, outcomes and integrity steps above hold the tables" },
      { if: "meant to make programs compile", kind: "answers", asks: "did it buy cases, per file -- --recorded cannot see a gain", run: "node tooling/census/rerun.ts --rows <census rows> --message '<the root it clears>' --before <control> --after <pin>: FIXED is a pass bought, MOVED the next blocker. On 2026-09-30 a change aimed at 117 sole-root files read 0 FIXED, 299 MOVED here, and nothing else could have said so. A full census for both binaries only when the root is not one message" },
    ],
  },
  {
    name: "shared selector and toolchain policy",
    // The target API determines corpus membership, the comment lexer decides
    // whether compiler work is owed, and package/toolchain pins choose the
    // implementations every step invokes. Their reach is the gate itself.
    when: (/** @type {string} */ p) => FULL_SELECTOR_POLICY_DATA.includes(/** @type {string} */ p) || p === ".tool-versions",
    full: true,
    steps: [],
    arms: [],
  },
  {
    name: "ungated React implementation and conformance",
    when: (/** @type {string} */ p) => p.startsWith("runtime/react/"),
    settled: true,
    steps: [],
    arms: [{ kind: "valid", asks: "the standalone React conformance reader, outside the gate", run: "runtime/react/conformance/upstream-tests/run.ts" }],
  },
  {
    name: "ungated SDK consistency and coverage",
    when: (/** @type {string} */ p) => p.startsWith("runtime/sdk/"),
    settled: true,
    steps: [],
    arms: [{ kind: "valid", asks: "the standalone SDK readers, outside the gate", run: "runtime/sdk/tools/check-consistency.py; runtime/sdk/tools/check-coverage.py" }],
  },
  {
    // Specific gated JSON/provider readers still add their own obligations.
    // The broader witness suites are standalone, not a core gate corpus.
    name: "standalone ECMAScript provider witnesses",
    when: (/** @type {string} */ p) => /^runtime\/ecmascript\/(?:src|providers|tests|tools)\//.test(/** @type {string} */ p)
      || /^runtime\/ecmascript\/[^/]+\.(?:md|json)$/.test(p)
      || p === "runtime/ecmascript/third_party/lunisolar-sources.json"
      || p.startsWith("tooling/conformance/ecmascript/"),
    settled: true,
    steps: [],
    arms: [{ kind: "valid", asks: "the provider's standalone tests, ICU witnesses and data generators, outside the gate", run: "runtime/ecmascript/tests; runtime/ecmascript/tools/icu.ts; runtime/ecmascript/tools/generate-lunisolar-data.ts" }],
  },
  {
    name: "benchmark comparator harnesses",
    when: (/** @type {string} */ p) => p.startsWith("benchmarks/common/"),
    settled: true,
    steps: ["benches", "bench-agree", "native-counts"],
    arms: [],
  },
  {
    name: "standalone benchmark subjects and transcription checks",
    when: (/** @type {string} */ p) => p.startsWith("benchmarks/") && !p.startsWith("benchmarks/cases/"),
    settled: true,
    steps: [],
    arms: [{ kind: "answers", asks: "nightly nts-bench and standalone benchmark checks, outside the gate", run: "nts-bench; node --test benchmarks/*.test.ts; benchmarks/gtk/run.sh; benchmarks/interop-copy/run.sh; benchmarks/interop-facade/run.sh" }],
  },
  {
    name: "shared Rust test fixtures",
    when: (/** @type {string} */ p) => p.startsWith("compiler/test-support/"),
    steps: ["tests"],
    // Its targets are exactly the harnesses and libraries that include it.
    rustTargets: "reach",
    arms: [{ kind: "valid", asks: "shared source included by integration-test harnesses across crates", run: "the workspace tests" }],
  },
  {
    name: "native platform build and launch helpers",
    wide: true,
    when: (/** @type {string} */ p) => /^tooling\/(?:apple|windows)\/[^/]+\.sh$/.test(p),
    steps: ["interop"],
    arms: [],
  },
  {
    name: "the JVM member catalogue owner",
    when: (/** @type {string} */ p) => /^tooling\/jvm\/(members|member-catalogue|member-grammar)(?:\.test)?\.ts$/.test(p),
    steps: ["jvm-members", "tooling"],
    arms: [{kind:"valid",asks:"fresh outputs and exclusive member names retain their real scanner controls",run:"node --test tooling/jvm/member-catalogue.test.ts"}],
  },
  {
    name: "the JVM catalogue launcher",
    wide: true,
    when: (/** @type {string} */ p) => p === "tooling/jvm/member-name.ts",
    steps: ["interop", "on-device"],
    arms: [],
  },
  {
    name: "native memory measurement harnesses",
    when: (/** @type {string} */ p) => /^tooling\/memory\/[^/]+\.[ch]$/.test(p) || /^tests\/memory\/[^/]+\.c$/.test(p),
    steps: ["memory"],
    arms: [],
  },
  {
    name: "reference counting",
    when: (p) => /^compiler\/core\/src\/hir\/(rc|own)\.rs$/.test(p),
    steps: ["rc", "llvm-rc", "memory"],
    arms: [
      { kind: "answers", asks: "where releases go: the default provider is no-gc, rc.rs never runs, and a diff without --rc reads byte-identical whatever this changed", run: "node tooling/conformance/emitted-diff.ts <before> <after> --rc --axis" },
      { kind: "answers", asks: "does every example still answer under counting", run: "NTS_RC=1 node tooling/differential/agree.mjs <before> <after>" },
      { kind: "valid", asks: "is the runtime's counted LLVM IR valid -- `assembles` without --rc emits no release", run: "NTS_BIN=<after> node tooling/conformance/assembles.ts --rc" },
    ],
  },
  {
    name: "the C backend",
    when: (p) => /^compiler\/codegen\/c\//.test(p),
    // memory/run.sh emits C with --rc and runs it through clang, and does
    // the same for LLVM (`emit-llvm --count-operations`): both backends' rules
    // list it.
    steps: ["examples", "gjs-c", "rc", "memory", "outcomes", "c-compiles", "test262-cases", "test262-builtins-cases", "test262-rest-cases", "typescript-c", "benches", "native-counts"],
    arms: [COMPARE[0], COMPARE[2]],
  },
  {
    name: "native addon code generation",
    when: (p) => /^compiler\/codegen\/(c|napi|common)\//.test(p),
    wide: true,
    steps: ["addons"],
    arms: [],
  },
  {
    name: "the LLVM backend",
    when: (p) => /^compiler\/codegen\/llvm\//.test(p),
    // Every step that selects it through the CLI (see SELECTED_BY_THE_CLI):
    // the differential runs, the IR check, benches.sh's emit-llvm, the interop
    // projects built with `backend: "llvm"`, outcomes marked `// backend: llvm`,
    // and memory/run.sh's counting LLVM column (`emit-llvm --count-operations`).
    steps: ["llvm", "llvm-rc", "assembles", "benches", "interop", "outcomes", "memory", "test262-llvm", "typescript-llvm", "native-counts"],
    arms: [{ kind: "answers", asks: "which code is emitted, on LLVM", run: "NTS_BACKEND=llvm node tooling/differential/agree.mjs <before> <after>; NTS_RC=1 ..." }],
  },
  {
    name: "the JVM backend",
    when: (p) => /^compiler\/codegen\/jvm\//.test(p),
    // Every step that selects it through the CLI (see SELECTED_BY_THE_CLI):
    // emit-jvm in the differential, d8, the verifier, bench-agree (JVM by
    // default), benches.sh, the device, the JVM interop projects (java-from-ts,
    // ts-from-java, android-shape), and outcomes marked `// backend: jvm`.
    steps: ["jvm", "dex", "jvm-verifies", "bench-agree", "benches", "on-device", "interop", "outcomes", "test262-jvm", "typescript-jvm"],
    interop: () => interopBuiltWith("jvm"),
    arms: [
      { kind: "answers", asks: "which code is emitted, on the JVM", run: "NTS_BACKEND=jvm node tooling/differential/agree.mjs <before> <after>" },
      { kind: "valid", asks: "does the runtime's JVM output pass the verifier -- the jvm step runs examples only", run: "NTS_BIN=<after> node tooling/conformance/jvm-verifies.ts" },
    ],
  },
  {
    name: "the frontend or the snapshot schema",
    when: (p) => /^compiler\/(frontend-ts|semantic-schema)\//.test(p),
    steps: ["types", "examples", "gjs-c", "expect-ir", "test262-cases", "test262-builtins-cases", "test262-rest-cases", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm", "native-counts"],
    arms: [
      { kind: "hygiene", asks: "does a cache written by the old schema get rejected", run: "bump SCHEMA_VERSION if a semantic-schema struct changed" },
      { kind: "valid", asks: "the examples' type tables too, not only the runtime's", run: "NTS_BIN=<after> node tooling/conformance/types-check.mjs --examples" },
      { if: "a new TypeKind variant", kind: "valid", asks: "can types-check read it", run: "add it to types-check.mjs's KINDS, or every type of it reads as unread" },
    ],
  },
  {
    // What each profile chooses: the catalogue's manifests, the shared profile
    // data, the resolver, the census's printer and its record.
    name: "provider manifests, profiles and resolution",
    when: (/** @type {string} */ p) =>
      /^build\/(src\/features\/|providers\/)/.test(p)
      || p === "compiler/core/providers/manifest.json"
      || p === "tooling/config/src/profiles/data.json"
      || p === "tooling/cli/src/providers.rs"
      || p === "tests/providers/resolution-census.tsv",
    steps: ["provider-resolution-census"],
    arms: [{ kind: "valid", asks: "does every profile still choose what the census records", run: "nts providers --census | diff tests/providers/resolution-census.tsv -" }],
  },
  {
    name: "a runtime helper",
    when: (p) => /^runtime\/c\/nts_runtime\.h$/.test(p),
    steps: ["tests", "bench-agree"],
    arms: [
      { kind: "valid", asks: "do the four cross-check tables and nts-core's sorted table name it", run: "nts-core runtime_signatures, nts-codegen-llvm signatures, nts-codegen-c ERASES_CLASS, nts-codegen-jvm REFUSED_FLOOR -- all read by `tests`" },
    ],
  },
  {
    name: "the C runtime",
    when: (p) => /^runtime\/c\//.test(p),
    steps: ["format", "examples", "gjs-c", "rc", "llvm", "llvm-rc", "memory", "assembles", "native-counts"],
    arms: [
      { kind: "hygiene", asks: "is the binary testing the new runtime", run: "rebuild nts: runtime/c is include_str!-ed, so an old binary tests the old runtime" },
      COMPARE[0],
      COMPARE[2],
    ],
  },
  {
    // A provider entry not placed under an existing provider tree still
    // needs the complete compiler and runtime checks. An inferred reader
    // cannot turn this conservative reach into only that reader's step.
    name: "unplaced ECMAScript provider definitions",
    when: (p) => /^runtime\/ecmascript\/[^/]+\.ts$/.test(p),
    full: true,
    steps: ["build", "tests", "types"],
    arms: [{ kind: "answers", asks: "do the provider's checking and compiled consumers still agree", run: "the full gate until the provider has a more specific reach rule" }],
  },
  {
    // The two program controls and the JSON benchmark cases import these
    // sources outside their tsconfig directories. The generic corpus map
    // intentionally does not follow those external imports.
    name: "the ECMAScript JSON provider",
    wide: true,
    when: (p) => /^runtime\/(ecmascript|web-platform)\/src\/json\/.*\.ts$/.test(p),
    steps: ["examples", "llvm", "llvm-rc", "jvm", "rc", "benches", "bench-agree", "definitions", "integrity-runtime", "integrity", "profile", "c-compiles", "addons", "assembles", "tooling", "types"],
    arms: [{ kind: "answers", asks: "do the JSON host tests and the compiled web suite still pass", run: "sh tooling/conformance/web-platform/check.sh" }],
  },
  {
    // Recursive test collection supplies tooling through the generic test
    // rule. This guard also checks provider identities consumed by types.
    name: "the provider family identity guard",
    when: (p) => p === "tooling/conformance/provider-family-paths.test.ts",
    settled: true,
    steps: ["types"],
    arms: [],
  },
  {
    name: "a runtime module",
    wide: true,
    when: (p) => /^runtime\/(node|web-platform)\//.test(p),
    steps: ["definitions", "integrity-runtime", "assembles", "addons"],
    arms: [{ kind: "answers", asks: "what node's own tests say of each compiled module", run: "node tooling/conformance/compiled-axis-floor.mjs   # in your own tree, ~16 min" }],
  },
  {
    // A printed diagnostic is an interface: eleven readers anchored on `^TS`,
    // three of them gate steps, and ff7e6444a's diff showed neither an example
    // nor a table -- nothing in it said who parses the line it changed.
    name: "the printed diagnostics",
    when: (p) => /^(tooling\/cli\/src|compiler\/diagnostics|tooling\/differential\/src)\//.test(p),
    steps: ["outcomes", "integrity", "example-refusals", "blockers", "test262-cases", "test262-builtins-cases", "test262-rest-cases", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm"],
    arms: [
      { if: "it changes what a printed diagnostic line says or how it is shaped", kind: "valid", asks: "who parses this line: every reader of it, widened to accept both shapes before the shape changes", run: "git grep -nE 'TS(.d|.0-9)|refused:|not (rendered|emitted):' -- '*.mjs' '*.sh' '*.ts' ':!*.d.ts'   # `.` is the \\ of a JS reader's \\d and the [ of a shell one's [0-9]" },
    ],
  },
  {
    name: "an instrument",
    // `.ts` since the lanes' tools became TypeScript (2026-09-29): until then
    // this matched none of them, and no instrument change owed a self-test.
    // The fixture trees are programs, not instruments, and have rules below.
    when: (p) => /^tooling\/(conformance|census|differential|gate)\/.*\.(mjs|ts|sh)$/.test(p)
      && p !== "tooling/census/fixtures/resident-worker.ts",
    // Owes what runs it, from the derived map of what each step runs (see
    // `stepInputs`); an instrument that map cannot place owes the full gate.
    placedBy: "stepInputs",
    steps: [],
    arms: [
      { kind: "valid", asks: "does it catch what it guards", run: "its --self-test, and a sabotage arm: break the thing it guards and watch it fail, naming the thing" },
      { kind: "valid", asks: "has every loop in it had input", run: "feed any list it loops over one entry, in a scratch copy, before relying on it" },
      { kind: "valid", asks: "does a clean result mean it judged something", run: "print the population beside the verdict" },
      { kind: "valid", asks: "does it work where it will be run", run: "run it from a worktree, and every mode it has: the one its author tests is the easy one" },
    ],
  },
  {
    // The runner decides what every step is given and how a verdict is read:
    // a change to it can change any step's answer.
    name: "the gate's runner",
    // step-successors routes historical verdict/budget identities, while
    // memory-watch supplies the peak accounting used to admit every step.
    when: (p) => /^tooling\/gate\/(all\.sh|run\.mjs|step-table\.mjs|step-successors\.ts|memory-watch\.ts|token\.sh|tokens\.mjs|token-pool\.ts|pinned\.sh)$/.test(p)
      // One entry owner starts the tooling commands and reports their exits.
      || p.startsWith('tooling/differential/command-entry/'),
    // Every step, the wide ones too: it runs them all, the full run's among them.
    full: true,
    wide: true,
    steps: [],
    arms: [
      { kind: "valid", asks: "does it parse, and do the touched steps run", run: "sh -n tooling/gate/all.sh; node --test tooling/gate/*.test.mjs; then the steps, from a worktree" },
      { kind: "hygiene", asks: "is a run of it executing from this tree", run: "never edit it while one is: the shell reads a running script as it goes" },
    ],
  },
  {
    name: "an outcomes fixture",
    when: (p) => /^tests\/outcomes\//.test(p),
    // jvm-verifies reads every outcomes fixture (`--outcomes`): a fixture the
    // JVM declines needs its jvm-declines.known row in the same commit.
    steps: ["outcomes", "integrity", "jvm-verifies"],
    arms: [
      { kind: "hygiene", asks: "is the record a claim about main", run: "record it with NTS_BIN=<a clean main build> node tooling/conformance/outcomes-check.ts --record <name>" },
      { kind: "answers", asks: "is the defect specific to what the fixture names", run: "a control differing in one thing, measured" },
    ],
  },
  {
    // A fixture is a program, so it is an input to `integrity`, and one that
    // pins a refusal shows that refusal's structural consequences -- a cut
    // module-scope statement -- which want their `integrity.known` entries in
    // the same commit. On 2026-09-29 two fixtures moved here from outcomes/
    // reddened integrity for exactly that.
    name: "a blockers fixture",
    when: (p) => /^tests\/refusals\//.test(p),
    steps: ["blockers", "integrity"],
    arms: [
      { kind: "hygiene", asks: "is the `// expect:` line the refusal main prints", run: "emit-c it on a clean main build and copy the NTS1001 text, names included" },
      { kind: "hygiene", asks: "will it fail for the gap being fixed", run: "when the refusal is only a means, pick a documented permanent gap (a RegExp field, a stack read), not whatever refuses today" },
    ],
  },
  // **One rule per workspace crate the rules above do not name**, so that the
  // crate graph (see `owed`) can add each crate's reach to the crates under
  // it. A crate the graph reaches that has no rule owes the full gate.
  {
    name: "the N-API backend",
    wide: true,
    when: (p) => /^compiler\/codegen\/napi\//.test(p),
    steps: ["addons", "profile", "divergence"],
    arms: [],
  },
  {
    name: "the backends' common code",
    when: (p) => /^compiler\/codegen\/common\//.test(p),
    steps: ["examples", "llvm", "jvm", "rc", "llvm-rc", "assembles", "jvm-verifies", "dex", "bench-agree", "benches", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm", "native-counts"],
    arms: [],
  },
  {
    // The JVM's own wide steps, per landing for what the JVM itself is made
    // of -- the lane's choice when the wide steps moved to the full run
    // (2026-10-16), each for a hole nothing core covers: d8 rejects class names
    // the verifier accepts (`__@kCount@2`); bench-agree answers the benchmarks'
    // hostile pools, which benches only compiles (absences' u32 remainder); and
    // the interop projects call foreign ABIs and callbacks that loading a
    // class never runs. Matched here rather than inherited through the crate
    // graph, which carries no `wide`. on-device stays in the full run.
    name: "the JVM's own wide steps",
    when: (p) => /^(compiler\/codegen\/jvm|compiler\/jvm-emitter|runtime\/jvm)\//.test(p),
    wide: true,
    steps: ["dex", "bench-agree", "interop"],
    interop: () => interopBuiltWith("jvm"),
    arms: [],
  },
  {
    // The JVM runtime: the jar every emitted class links against. Its direct
    // rule was the lane's wide trio above; jvm and jvm-verifies reached it only
    // indirectly, through the JVM backend's embedded jar and crate graph. This
    // states that obligation where the runtime is, and adds the JVM's test262
    // rows, which nothing owed before.
    name: "the JVM runtime",
    when: (p) => /^runtime\/jvm\//.test(p),
    steps: ["jvm", "jvm-verifies", "test262-jvm"],
    arms: [],
  },
  {
    // Immutable run evidence and its rendered table are data, not benchmark
    // inputs. Producer changes retain their own obligations below.
    name: "benchmark run records",
    when: benchmarkRecord,
    settled: true,
    steps: ["format", "records"],
    arms: [],
  },
  {
    // Unlike display output, every oracle-store byte is checked authority.
    // The inventory control catches unknown/missing/orphaned records too.
    name: "the oracle record inventory",
    when: p => p.startsWith("results/oracle-counts/"),
    steps: ["tooling"],
    arms: [],
  },
  {
    name: "a program's recorded oracle population",
    when: p => /^results\/oracle-counts\/tests\/programs\/[^/]+\.json$/.test(p) || p === "results/oracle-counts/_generator.json",
    steps: ["examples", "llvm", "llvm-rc", "jvm", "rc"],
    arms: [],
  },
  {
    name: "a benchmark's recorded oracle population",
    wide: true,
    when: p => /^results\/oracle-counts\/benchmarks\/cases\/[^/]+\.json$/.test(p) || p === "results/oracle-counts/_generator.json",
    steps: ["bench-agree", "launch-agree"],
    arms: [],
  },
  {
    // Tool-written measurements are outputs. Recorded conformance baselines
    // still owe their readers through the rules and derived maps below.
    name: "tool-written results",
    when: p => p.startsWith("results/") && !benchmarkRecord(p),
    settled: true,
    steps: TREE_CHECKS,
    arms: [],
  },
  {
    // A record is what its step holds a run to: re-recording one owes that
    // step on that backend, not the full gate an unmatched path would. C's
    // records need no rule -- all.sh names each one, so `stepInputs` places
    // them -- but test262_backend builds these paths from its argument.
    name: "a JVM test262 record",
    when: (p) => /^results\/test262\/jvm\/[^/]+\.tsv$/.test(p),
    steps: ["test262-jvm"],
    arms: [],
  },
  {
    name: "an LLVM test262 record",
    when: (p) => /^results\/test262\/llvm\/[^/]+\.tsv$/.test(p),
    steps: ["test262-llvm"],
    arms: [],
  },
  {
    // A case: each backend's typescript step runs it. A pending case (one
    // node cannot be the oracle for yet) runs nowhere, and is here so it owes
    // no more.
    name: "the TypeScript conformance suite",
    when: (p) => /^(tests\/typescript|tests\/typescript-pending)\//.test(p) || p === "tooling/census/suites/typescript.ts",
    steps: ["typescript-c", "typescript-llvm", "typescript-jvm"],
    arms: [{ kind: "answers", asks: "does node, the oracle, pass a new case first", run: "node tooling/census/conformance262.ts --suite typescript --under tests/typescript/<family>" }],
  },
  {
    // A record is what its step holds a run to, and typescript_backend builds
    // its path from the backend's name: re-recording one owes that backend.
    name: "a C TypeScript record",
    when: (p) => /^results\/typescript\/c\//.test(p),
    steps: ["typescript-c"],
    arms: [],
  },
  {
    name: "an LLVM TypeScript record",
    when: (p) => /^results\/typescript\/llvm\//.test(p),
    steps: ["typescript-llvm"],
    arms: [],
  },
  {
    name: "a JVM TypeScript record",
    when: (p) => /^results\/typescript\/jvm\//.test(p),
    steps: ["typescript-jvm"],
    arms: [],
  },
  {
    // Generators do not execute with their fixture outputs. A declared
    // freshness reader (URL hosts) adds that check through stepInputs; the
    // remaining standalone generators keep no inferred product reach.
    name: "the standalone Unicode fixture generators",
    when: (p) => p.startsWith("tooling/unicode-cases/"),
    settled: true,
    steps: [],
    arms: [],
  },
  {
    name: "the JVM class writer",
    when: (p) => /^compiler\/jvm-emitter\//.test(p),
    steps: ["jvm", "dex", "jvm-verifies", "bench-agree", "on-device", "test262-jvm"],
    interop: () => interopBuiltWith("jvm"),
    arms: [],
  },
  {
    // nts.config.ts, targets, `nts build`: what interop and the Android steps build through.
    name: "the build driver",
    when: (p) => /^build\//.test(p),
    steps: ["interop", "config", "gjs-c", "dex", "on-device", "bench-agree", "jvm"],
    arms: [],
  },
  {
    name: "the CLI",
    when: (p) => /^tooling\/cli\//.test(p),
    steps: ["interop", "config", "addons", "profile", "dex", "bench-agree", "examples", "gjs-c", "llvm", "jvm", "rc", "expect-ir", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm"],
    arms: [],
  },
  {
    // Run by `tests/interop/{java-from-ts,android-shape}/build.sh` and
    // nothing else, which the `interop` step runs. Before this rule it owed the
    // full gate.
    name: "the refused.ts claim checker",
    when: (p) => p === "tooling/jvm/check-refusals.sh",
    steps: ["interop"],
    interop: () => interopBuiltWith("jvm"),
    arms: [],
  },
  {
    name: "shared atomic publication",
    when: (/** @type {string} */ p) => /^tooling\/publication\//.test(p),
    steps: ["build", "tests", "config", "examples"],
    arms: [],
  },
  {
    name: "the dependency installer, the surfaces and the React compiler",
    when: (p) => /^(tooling\/deps|tooling\/surfaces|runtime\/react\/compiler)\//.test(p),
    steps: ["interop", "config", "react-sources", "examples"],
    arms: [],
  },
  {
    // The workload selector is the bench driver's source contract, in a crate
    // of its own so that the CLI can answer `nts bench-workload` with it.
    name: "the bench driver",
    when: (p) => /^tooling\/bench(?:-workload)?\//.test(p),
    steps: ["benches", "bench-agree", "on-device", "native-counts"],
    arms: [],
  },
  {
    name: "the suite and the test262 protocol",
    when: (p) => /^tooling\/suite\//.test(p),
    steps: ["corpus", "test262", "test262-cases", "test262-builtins-cases", "test262-rest-cases", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm"],
    arms: [],
  },
  {
    // Read by two steps and by people; no program compiles a page of it.
    name: "documentation",
    when: (p) => /\.md$/.test(p) && !benchmarkRecord(p) && !/^(tests|benchmarks|tooling\/(conformance|memory)|runtime)\//.test(p),
    settled: true,
    steps: ["records", "primitives"],
    arms: [],
  },
  {
    name: "notes in corpus and runtime trees",
    when: (/** @type {string} */ p) => /\.md$/.test(p) && /^(tests|benchmarks|tooling\/(conformance|memory)|runtime)\//.test(p),
    settled: true,
    steps: [],
    arms: [],
  },
  {
    name: "license notices",
    when: (/** @type {string} */ p) => /(?:^|\/)(?:LICENSE|COPYING|[^/]+-LICENSE)(?:[.-][^/]*)?$/.test(/** @type {string} */ p),
    settled: true,
    steps: [],
    arms: [],
  },
  {
    name: "the gate affinity command",
    when: (/** @type {string} */ p) => p === "tooling/gate/affinity/main.ts",
    steps: ["tooling"],
    arms: [{kind:"valid",asks:"the affinity entry preserves its CPU, scope and descriptor handoff contract",run:"node --test tooling/gate/measurement-cpus.test.ts tooling/gate/gate-resource.test.ts"}],
  },
  {
    name: "reader input declaration ownership",
    when: (/** @type {string} */ p) => /^tooling\/gate\/reader-inputs\/(?:main\.ts|tsconfig\.json)$/.test(p),
    steps: ["tooling"],
    arms: [{kind:"valid",asks:"data declarations retain lexical ownership and a one-file oracle project",run:"node --test tooling/gate/source-facts.test.ts tooling/gate/module-closure-fixture.test.ts"}],
  },
  {
    name: "Git observation ownership",
    when: (/** @type {string} */ p) => /^tooling\/gate\/(?:git-arguments\/(?:main\.ts|tsconfig\.json)|git-observations(?:\.test)?\.ts)$/.test(p),
    steps: ["tooling"],
    arms: [{kind:"valid",asks:"Git command ownership and unchanged observer indexes",run:"node --test tooling/gate/git-observations.test.ts"}],
  },
  {
    name: "standalone census row queries",
    when: (/** @type {string} */ p) => p === "tooling/census/rows.ts",
    settled: true,
    steps: [],
    arms: [{kind:"valid",asks:"the standalone row query and gain-comparison readers, outside the gate",run:"node tooling/census/rows.ts --self-test; node tooling/census/rerun.ts"}],
  },
  {
    name: "record number allocation",
    when: (/** @type {string} */ p) => p === "tooling/gate/claim-record.sh",
    settled: true,
    steps: [],
    arms: [{kind:"valid",asks:"the contributor's record-number allocator, outside the gate",run:"tooling/gate/claim-record.sh '<title>'"}],
  },
  {
    name: "machine package bootstrap inputs",
    when: (/** @type {string} */ p) => p === "tooling/bootstrap/arch-packages.txt",
    settled: true,
    steps: [],
    arms: [{kind:"valid",asks:"the machine bootstrap reader, outside the gate",run:"tooling/bootstrap/bootstrap.sh"}],
  },
  {
    name: "standalone gate project configuration",
    when: (/** @type {string} */ p) => p === "tooling/gate/tsconfig.json",
    settled: true,
    steps: [],
    arms: [{kind:"valid",asks:"the standalone project checker; the gate uses tooling/tsconfig.json instead",run:"node node_modules/typescript/bin/tsc --project tooling/gate/tsconfig.json"}],
  },
  {
    // Only worker-memory.test.ts executes this synthetic compiler. The
    // production census uses attempt262-worker.ts, not this allocation control.
    name: "the resident worker control fixture",
    when: (p) => p === "tooling/census/fixtures/resident-worker.ts",
    steps: ["tooling"],
    arms: [],
  },
  {
    name: "the native counter control fixture",
    when: (p) => p === "tooling/gate/fixtures/counter-thread.c",
    steps: ["tooling"],
    arms: [],
  },
  {
    name: "the compile-time baselines",
    wide: true,
    when: (p) => /^results\/compile-times(?:-rc)?\.tsv$/.test(p) || /^results\/compile-counter(?:-rc)?-calibration\.json$/.test(p),
    steps: ["compile-time"],
    arms: [],
  },
  {
    // Each configured directory here is a module the tripwire measures
    // (compile-counter.ts's compileTimeModules), with its rows in the baselines.
    name: "the compile-time fixtures",
    wide: true,
    when: (p) => p.startsWith("tests/compile-time/"),
    steps: ["compile-time"],
    arms: [],
  },
  {
    // What each step cost on a healthy run: it orders the next run and warns
    // when a step is much slower. No step's verdict reads it.
    name: "the gate's step times",
    when: (p) => p === "tooling/gate/times.tsv",
    settled: true,
    steps: [],
    // The runner uses estimates only for scheduling and warnings; tooling
    // tests read private copies. Independently declared byte audits still run.
    stepReaders: () => [],
    arms: [{ kind: "hygiene", asks: "were they taken on a healthy run", run: "NTS_GATE_RECORD_TIMES=1 on a full gate whose summary you have read" }],
  },
  {
    // The Chromium runtime's own files: the Blink build, its harnesses and the
    // bindings generator (tooling/chromium), and what only that build compiles
    // -- the app host, the Blink adapter, the embedder probe, the apps, the
    // tests and benchmarks, their docs (runtime/chromium). The runtime half
    // is read by the C backend's foreign_window test at the three DOM
    // declarations below. processes.test.ts reads only processes.ts and a
    // private /proc fixture. Keep inferred readers for tooling/chromium;
    // a new direct runtime reader must update this complete declaration.
    // What a gated program does reach stays additive below and is
    // charged as its own path, through the corpora: the DOM surface and its
    // native half (runtime/chromium/dom) that `target.chromium()` brings to an
    // interop project owe `interop`, and the declarations the blockers
    // fixtures' tsconfigs name owe `blockers` and `integrity`. The rest is
    // checked by tooling/chromium/verify.ts (both backends, against the V8
    // oracle).
    name: "the Chromium runtime",
    stepReaders: p => !p.startsWith("runtime/chromium/") ? undefined
      : /^runtime\/chromium\/dom\/types\/(dom-idl|dom-abi|lib-dom-bindings)\.d\.ts$/.test(p) ? ["tests"] : [],
    wide: true,
    when: (p) => /^(tooling|runtime)\/chromium\//.test(p),
    settled: true,
    steps: [],
    arms: [{ kind: "answers", asks: "does it still agree with V8 on both backends", run: "node tooling/chromium/verify.ts: the bindings current, both backends staged, built and smoked against the V8 oracle, and every example app built and checked" }],
  },
  {
    // This offline inventory reads pinned source objects; tooling discovers
    // its test dynamically, so the static shell scanner cannot infer it.
    name: "the node migration work-list inventory",
    when: (p) => /^tooling\/conformance\/node-work-list(?:\.test)?\.ts$/.test(p),
    settled: true,
    steps: ["tooling"],
    arms: [{ kind: "answers", asks: "does the inventory preserve exact sources, closure and ownership", run: "node --test tooling/conformance/node-work-list.test.ts" }],
  },
  {
    name: "the sealed node harness runtime",
    when: p => p === "tooling/differential/oracle-node-harness.ts",
    settled: true,
    steps: ["tooling", "outcomes"],
    arms: [],
  },
  {
    // The node harness (NODE_HARNESS): the runner node's own tests go
    // through, its stand-ins for their `test/common`, and the instruments
    // over what the modules publish. A new harness file joins that list, or
    // it owes what any instrument no step runs owes. No gate step runs them.
    // One that does still owes that step through the step map (build.sh owes
    // `addons`). A gate step that starts reading one must enter that map too,
    // or this rule hides it. What the harness says is checked where it runs:
    // the compiled axis against its floor, and the web platform's own suite.
    name: "the node harness",
    wide: true,
    when: (p) => nodeHarness(p) && !/^tooling\/conformance\/(node-work-list(?:\.test)?\.ts|node-transcription(?:\.test)?\.mjs)$/.test(p),
    settled: true,
    steps: [],
    arms: [
      { kind: "answers", asks: "what node's own tests say of each compiled module", run: "node tooling/conformance/compiled-axis-floor.mjs   # in your own tree, ~16 min" },
      { if: "it touches the web platform's harness", kind: "answers", asks: "does every web platform test file still run and pass", run: "sh tooling/conformance/web-platform/check.sh" },
    ],
  },
  {
    name: "the gate's own tests",
    when: (p) => /^tooling\/gate\/([^/]+\.test\.mjs|owed\.mjs)$/.test(p),
    steps: ["tooling"],
    arms: [],
  },
  {
    // Observation rows owe structural, selection-identity and integrity checks.
    name: "static memory census records",
    when: (/** @type {string} */ p) => /^results\/memory-census\/[a-z0-9-]+\.json$/.test(p),
    steps: ["records"],
    arms: [{kind:"valid",asks:"each static observation has the current census structure, identity and integrity",run:"node tooling/records/memory-census.ts --check"}],
  },
  {
    // Instrument changes owe their tests and the records contract they write.
    name: "memory census observations",
    when: (/** @type {string} */ p) => /^tooling\/records\/memory-census(?:-record-family)?(?:\.test)?\.ts$/.test(p),
    steps: ["tooling", "records"],
    arms: [],
  },
  {
    // The record checks' shared notion of a pending case, and the recorder the
    // full check runs after landing. A check that imports a module here owes
    // its own step through `stepInputs`; the modules' tests run in tooling.
    name: "the record writers",
    when: (p) => p.startsWith("tooling/records/"),
    steps: ["tooling"],
    arms: [
      { kind: "answers", asks: "does it still write only pending and improved rows", run: "NTS_BIN=<main's pin> node tooling/records/record-pending.ts in a scratch tree at main; git diff shows only those rows" },
    ],
  },
  {
    // The task spec and the tools that make issues and labels by it. No step
    // or program reads them; their tests, in tooling, read the label file.
    name: "the task issues' spec and tools",
    when: (p) => p.startsWith("tooling/tasks/") || p.startsWith(".github/"),
    steps: ["tooling"],
    arms: [
      { kind: "answers", asks: "does every draft or new issue still keep the spec", run: "node tooling/tasks/new.ts --from <drafts.json> --dry-run" },
    ],
  },
  {
    // Every gate tree's inputs are linked through these, the full run's too,
    // so they owe every step, as the runner does.
    name: "the gate trees' inputs",
    when: (p) => /^tooling\/inputs\//.test(p),
    full: true,
    wide: true,
    steps: [],
    arms: [],
  },
  {
    // The landing check: its queue, the worktree pool, and the selection that
    // maps what a change owes to what runs before it lands. It runs the gate's
    // steps; no step runs it, so a change to it owes its own tests, in the
    // tooling step, and whatever a step that imports one of its modules owes
    // through `stepInputs`.
    name: "the landing check",
    when: (p) => p.startsWith("tooling/landing/"),
    settled: true,
    steps: ["tooling", "services-smoke"],
    arms: [{ kind: "answers", asks: "does a dry run still name a change's landing steps, its deferred steps and the estimate", run: "node tooling/landing/check.ts HEAD --dry-run" }],
  },
  {
    // The landing's slow list (tooling-slow.json): read from both committed
    // endpoints by the landing service (landing/rules.ts), never by a step.
    name: "the tooling slow list",
    when: (/** @type {string} */ p) => p === "tooling/gate/tooling-slow.json",
    settled: true,
    steps: ["tooling"],
    // Its reader's tests; a file leaving it runs through its own change.
    toolingFiles: ["tooling/landing/tooling-scope.test.ts"],
    arms: [],
  },
  {
    // The full check after landing (tooling/full-check/service.ts): a service
    // that runs the gate, as the landing check does, so no gate step runs it.
    // Its tests, which drive it over scratch repositories, run in `tooling`.
    name: "the full check",
    when: (p) => p.startsWith("tooling/full-check/"),
    settled: true,
    steps: ["tooling", "services-smoke"],
    arms: [{ kind: "answers", asks: "does the service still read its state and count the machine", run: "node tooling/full-check/service.ts --status; node tooling/full-check/count.ts" }],
  },
];

/** The node harness's paths: a file, or a directory and what is under it. */
const NODE_HARNESS = [
  "tooling/conformance/audit.mjs",
  "tooling/conformance/build.sh",
  "tooling/conformance/c-tests.sh",
  "tooling/conformance/check.sh",
  "tooling/conformance/common.mjs",
  "tooling/conformance/compiled-axis-floor.mjs",
  "tooling/conformance/compiled-axis-rows.mjs",
  "tooling/conformance/compiled-axis.floor",
  "tooling/conformance/compiled-axis.sh",
  "tooling/conformance/fixtures.mjs",
  "tooling/conformance/hijackstdio.mjs",
  "tooling/conformance/honours-addon-out.mjs",
  "tooling/conformance/instance-shape-diff.mjs",
  "tooling/conformance/interpreted-lane.sh",
  "tooling/conformance/missing-exports",
  "tooling/conformance/node-work-list.test.ts",
  "tooling/conformance/node-work-list.ts",
  "tooling/conformance/run-one.mjs",
  "tooling/conformance/run.mjs",
  "tooling/conformance/same-shape-classes.mjs",
  "tooling/conformance/shape-blindspot.mjs",
  "tooling/conformance/shaped-surface.mjs",
  "tooling/conformance/tmpdir.mjs",
  "tooling/conformance/unclaimed-reviewed",
  "tooling/conformance/web-platform-reach.mjs",
  "tooling/conformance/web-platform/",
  "tooling/conformance/wpt-url-setters.mjs",
  "tooling/conformance/wpt-url.mjs",
];
function nodeHarness(path) {
  return NODE_HARNESS.some((p) => path === p || path.startsWith(p.endsWith("/") ? p : `${p}/`));
}

/** The selector's own self-test, run as a tooling entry beside the collected test files. */
export const TOOLING_SELF_TEST = "tooling/gate/owed.mjs";
/** Every ordinary change owes the cheap tree invariants, seconds each. */
const ALWAYS = { name: "every change", when: () => true, steps: ["old-paths", "test-host", "tooling-types"], arms: [] };
/** What compiling and testing Rust owes: only a Rust input owes it. */
export const RUST_STEPS = ["clippy", "tests", "rustfmt"];
const RUST_INPUT = "a Rust input";
const TIMING_LINT = "the test timing lint";
/** The rule naming the paths that owe every tooling test file: the step's runner reaches them, or no test file does. */
const WHOLE_TOOLING_SUITE = "the whole tooling suite: the tooling runner reaches the path, or no test file's declared reach does";
/** The rule naming the paths that owe every Rust test target: no source, manifest or runtime declaration attributes them to one. */
const ALL_RUST_TARGETS = "every Rust test target: no Cargo source, manifest or runtime declaration attributes the path to a target";
/** Cargo inputs every target compiles with: the workspace manifest, lock and configuration, and the toolchain. */
const WORKSPACE_CARGO_INPUT = /^(?:Cargo\.toml|Cargo\.lock|\.cargo\/.*|rust-toolchain(?:\.toml)?|\.?rustfmt\.toml|\.?clippy\.toml)$/;
/**
 * The compiler and runtime policies, Rust sources, and Cargo/toolchain
 * configuration. Non-Rust data a crate actually compiles is attributed by
 * rustCompileInputs; a runtime read is attributed by its reader declaration.
 * @param {string} path
 */
export function rustInput(path) {
  return /^(?:compiler|runtime)\//.test(path) || /\.rs$/.test(path)
    || /(?:^|\/)(?:Cargo\.toml|Cargo\.lock|build\.rs)$/.test(path) || path.startsWith(".cargo/")
    || /^(?:rust-toolchain(?:\.toml)?|\.?rustfmt\.toml|\.?clippy\.toml)$/.test(path);
}

/**
 * `{ path, added, deleted }` for the change asked about. A rename or copy is
 * both of its paths: the old one deleted (moving a fixture out of blockers/
 * still owes blockers) and the new one added (moving one into tests/programs/ is a
 * new example).
 */
/** The base of a non-range question, shared by path discovery and native replay.
 * @param {string[]} argv */
function changeBase(argv) {
  const at = (/** @type {string} */ flag) => (argv.includes(flag) ? argv[argv.indexOf(flag) + 1] : null);
  const commit = at("--commit");
  return commit ? `${commit}^` : at("--since") ?? "HEAD";
}
export function changedPaths(argv) {
  const git = (...args) => execFileSync("git",gitArguments( args), { cwd: selectorTree(), encoding: "utf8" });
  const at = (flag) => (argv.includes(flag) ? argv[argv.indexOf(flag) + 1] : null);
  const commit = at("--commit");
  const base=changeBase(argv);
  if (commit) return contentChanges(selectorTree(), parseNameStatus(git("diff", "--name-status", "-z", "-M", base, commit)), base, commit);
  // Two commits and nothing else: no working tree and no untracked files. What
  // a landing gates is a commit, and a tree's uncommitted or linked files (a
  // symlinked submodule, a node_modules link) are not part of it -- read from
  // a worktree they made every change owe the full gate.
  const range = at("--range");
  if (range) {
    const [from, to] = range.split("..");
    if (!from || !to) throw new Error(`--range wants A..B, got ${range}`);
    return contentChanges(selectorTree(), parseNameStatus(git("diff", "--name-status", "-z", "-M", from, to)), from, to);
  }
  const tracked = parseNameStatus(git("diff", "--name-status", "-z", "-M", base));
  const untracked = git("ls-files", "-z", "--others", "--exclude-standard").split("\0").filter(Boolean).map((path) => ({ path, added: true, deleted: false }));
  return [...contentChanges(selectorTree(), tracked, base, null), ...untracked];
}

// ---------------------------------------------------------------------------
// The maps derived from the tree. Each is read once per process, from the invocation tree.
// ---------------------------------------------------------------------------
const memo = new Map();
const once = (key, f) => (memo.has(key) ? memo.get(key) : (memo.set(key, f()), memo.get(key)));
const rel = (abs) => relative(selectorTree(), abs).split("\\").join("/");
/** @returns {string[]} */
function trackedFiles() {return once("tracked-files", () => execFileSync("git",gitArguments( ["ls-files", "-z", "--cached"]), {cwd:selectorTree(),encoding:"utf8",maxBuffer:64<<20}).split("\0").filter(Boolean));}

/** Every step all.sh defines, in its order: what "the full gate" means. */
export function allSteps() {
  return once("steps", () => {
    const r = spawnSync("sh", [join(selectorTree(), "tooling/gate/all.sh"), "--list"], { cwd: selectorTree(), encoding: "utf8" });
    if (r.status !== 0) throw new Error(`all.sh --list exited ${r.status}`);
    return r.stdout.split("\n").filter(Boolean);
  });
}

// Explicit transfers of a removed step's checks to current steps: the one
// table, which the gate's scheduler reads too.
export { STEP_SUCCESSORS };

/** Production/build dependency reach; workspace tests cover dev dependencies.
 * Every crate of `root`'s Cargo graph (workspace members and the path
 * dependencies Cargo compiles), by directory.
 * @param {string} root @param {Parameters<typeof cargoMetadata>[1]} [execute] */
export function cargoCrates(root, execute) {
  try {
    const meta = cargoMetadata(root,execute);
    const runtimeTargets=cargoRustRuntimeTargets(meta,root);
    const graph=cargoRuntimeLinkageFromMetadata(meta,root);
    const out = new Map();
    for (const p of graph.packages) {
      const dir = p.directory;
      const targets=runtimeTargets.get(dir)??[];
      const ownedTargets=Object.freeze(targets.map(target=>Object.freeze({...target,kind:Object.freeze([...target.kind])})));
      out.set(dir, { name: p.name, runtimeTargets:ownedTargets, doctests:targets.some(target=>target.doctests), deps: [...new Set(p.dependencies.filter((d) => d.kind !== "dev").map((d) => d.directory))],
        // A test links its package's dev-dependencies too: what the tests see.
        linked: [...new Set(p.dependencies.map((d) => d.directory))], users: [], testUsers: [] });
    }
    for (const [dir, c] of out) for (const d of c.deps) out.get(d)?.users.push(dir);
    for (const [dir, c] of out) for (const d of c.linked) if (d !== dir) out.get(d)?.testUsers.push(dir);
    return out;
  } catch (error) {
    if(error instanceof ToolingInstrumentError)throw error;
    throw new SelectionInfrastructureError(`selector ${String(error)}`, { cause: error });
  }
}

/**
 * The rules that give the crate at `dir` its own reach: the rules matching its
 * root source that owe a step or the full gate. The crate graph adds these to
 * every crate that links it, and a crate with none makes each of those owe the
 * full gate (`owed`), so every crate needs one (crate-rules.ts checks it).
 * @param {string} dir
 * @param {typeof rulesFor} rules the selector's rule lookup, or a fixture's
 */
export function crateRules(dir, rules) {
  return rules(`${dir}/src/lib.rs`, false).filter(r => r.steps.length || r.full);
}

export function crates() {
  return once("crates", () => cargoCrates(selectorTree()));
}

/** Portable runtime identities share the crate graph's single metadata read. */
/** @returns {import('./rust-runtime-declarations.ts').RustRuntimeTarget[]} */
export function rustRuntimeTargets(){return structuredClone([...crates().values()].flatMap(crate=>crate.runtimeTargets));}

/** The crate a path is in (the longest crate directory above it), or null. */
export function crateOf(path) {
  const all = crates();
  for (let input=path;;) {
    if(all.has(input))return input;
    const slash=input.lastIndexOf("/");if(slash<0)return null;
    input=input.slice(0,slash);
  }
}

/**
 * **The CLI runs a backend only when a command selects it.** `nts` links every
 * backend, and `emit-llvm`, `emit-jvm`, `--napi`, a config's
 * `backend` or NTS_BACKEND decide which one runs; every other command never
 * enters it. So a change inside one of these backends changes what the CLI
 * does on exactly the steps that select that backend -- which the backend's
 * own rule lists -- and not on everything the CLI's rule owes.
 *
 * The C backend is not here: it is what every one of those runs by default.
 * The other crates that link a backend (the differential, the bench driver,
 * the suite) call into it in their own code, and keep their reach.
 */
const SELECTED_BY_THE_CLI = new Set(["compiler/codegen/llvm", "compiler/codegen/jvm", "compiler/codegen/napi", "compiler/jvm-emitter"]);

/**
 * `dir` and every crate whose tests or doc tests link it, by any Cargo kind:
 * a dev-dependency links into the dependent's tests though not its
 * production code, so it owes those tests and never the dependent's rules.
 * No backend exception: the CLI's own tests run every backend it selects.
 */
export function testDependents(dir) {
  const all = crates();
  const seen = new Set([dir]);
  const queue = [dir];
  while (queue.length) for (const u of all.get(queue.shift())?.testUsers ?? []) if (!seen.has(u)) { seen.add(u); queue.push(u); }
  return [...seen];
}

/**
 * The Cargo test targets a change can reach (rust-target-reach.ts), from this
 * tree's crate graph, harness layout and two source scans: the `.rs` files a
 * `#[path]` attribute includes, and the binaries a file runs without a Cargo
 * edge to their package (NTS_BIN, CARGO_BIN_EXE_*, target/<profile>/<bin>).
 * Fresh every run; nothing is stored.
 * @returns {import('./rust-target-reach.ts').RustTargetReach}
 */
export function rustTargets() {
  return once("rust-targets", () => rustTargetReach(rustTargetGraph()));
}

const declaredReach = new WeakMap();
/**
 * `rustTargets` with the binaries the Rust tests' declared runtime inputs run:
 * a test that executes a module (a Node tool, a build script) which runs the
 * compiler binary depends on that binary's whole closure too. A module the
 * declarations execute that names a binary (`binariesRun`) adds the run to
 * every source whose declarations reach it; data they only read does not.
 * @param {{rustModules:InputMap}} graph @returns {import('./rust-target-reach.ts').RustTargetReach}
 */
function rustReachOf(graph) {
  const known = declaredReach.get(graph);
  if (known) return known;
  const reach = (() => {
    const base = rustTargetGraph(), binaryRuns = new Map(base.binaryRuns);
    const marked = spawnSync("git", gitArguments(["grep", "-lE", "CARGO_BIN_EXE_|NTS_BIN|NTS_SUITE_BIN|target/(release|debug|nts-dev)/"]), { cwd: selectorTree(), encoding: "utf8", maxBuffer: 1 << 26 });
    if (marked.status !== 0 && marked.status !== 1) throw new SelectionInfrastructureError(`git grep for binary runs exited ${marked.status}: ${marked.stderr}`);
    for (const file of marked.stdout.split("\n").filter(Boolean)) {
      const sources = graph.rustModules.covering(file);
      if (!sources.size) continue;
      const runs = binariesRun(readFileSync(join(selectorTree(), file), "utf8"));
      for (const source of sources) if (runs.length) binaryRuns.set(source, [...new Set([...(binaryRuns.get(source) ?? []), ...runs])].sort());
    }
    return rustTargetReach({ ...base, binaryRuns });
  })();
  declaredReach.set(graph, reach);
  return reach;
}

/** The inputs `rustTargets` reaches over, read fresh from this tree.
 * @returns {import('./rust-target-reach.ts').RustTargetGraph} */
export function rustTargetGraph() {
  return once("rust-target-graph", () => {
    const all = crates();
    const packages = [...all].map(([directory, crate]) => ({ name: crate.name, directory,
      targets: crate.runtimeTargets.filter((/** @type {{unitTests:boolean}} */ target) => target.unitTests)
        .map((/** @type {{name:string,kind:string[],source:string}} */ target) => ({ package: crate.name, kind: target.kind[0] ?? "", name: target.name, source: target.source })),
      dependencies: crate.linked.map((/** @type {string} */ dependency) => ({ directory: dependency, kind: "linked" })) }));
    const metadata = cargoMetadata(selectorTree()), workspace = new Set(metadata.workspace_members);
    const members = metadata.packages.filter(row => workspace.has(row.id));
    const layout = checkTestLayout(selectorTree(), /** @type {import('./test-layout.ts').CargoPackage[]} */ (/** @type {unknown} */ (members)));
    // A layout defect is the tests step's own red (tests.mjs checks the
    // layout first); here it only means no file can be attributed.
    const problem = layout.problems.length ? `the Rust test layout: ${layout.problems.join("; ")}` : undefined;
    /** @type {Map<string,string[]>} */
    const harnessFiles = new Map();
    for (const harness of layout.harnesses) for (const file of [harness.file, ...harness.cases.map(row => row.file), ...harness.helpers.map(row => row.file)])
      harnessFiles.set(file, [...new Set([...(harnessFiles.get(file) ?? []), harness.file])]);
    /** @type {Map<string,string[]>} */
    const includers = new Map(), binaryRuns = new Map();
    const marked = spawnSync("git", gitArguments(["grep", "-lE", "#\\[path|CARGO_BIN_EXE_|NTS_BIN|NTS_SUITE_BIN|target/(release|debug|nts-dev)/", "--", "*.rs"]), { cwd: selectorTree(), encoding: "utf8", maxBuffer: 1 << 26 });
    if (marked.status !== 0 && marked.status !== 1) throw new SelectionInfrastructureError(`git grep for Rust includes and binary runs exited ${marked.status}: ${marked.stderr}`);
    for (const file of marked.stdout.split("\n").filter(Boolean)) {
      const source = readFileSync(join(selectorTree(), file), "utf8");
      for (const included of pathAttributes(file, source)) includers.set(included, [...(includers.get(included) ?? []), file]);
      const runs = binariesRun(source);
      if (runs.length) binaryRuns.set(file, runs);
    }
    return { packages, harnessFiles, includers, binaryRuns, ...(problem ? { problem } : {}) };
  });
}

/**
 * `dir` and every crate that depends on it, directly or not -- except the CLI
 * when `dir` is a backend it selects (SELECTED_BY_THE_CLI), by whichever
 * crate the graph reaches it: the CLI also runs the differential, which runs
 * the JVM and LLVM backends only for the commands that ask for them.
 */
export function dependents(dir) {
  const all = crates();
  const selected = SELECTED_BY_THE_CLI.has(dir);
  const seen = new Set([dir]);
  const queue = [dir];
  while (queue.length) {
    for (const u of all.get(queue.shift())?.users ?? []) {
      const name = all.get(u)?.name;
      if (seen.has(u) || (selected && name === "nts-cli")) continue;
      seen.add(u);
      queue.push(u);
    }
  }
  return [...seen];
}

/**
 * The gated corpora: which programs each compiles, and the steps that do.
 * `dirs` lists program directories; a program without a tsconfig.json is
 * compiled under tsconfig.fixtures.json (dexes.sh, bench cases).
 */
// `member` decides membership by the path alone, so a deleted or renamed
// program still owes its corpus: the tree no longer has it to list.
const CORPORA = [
  { name: "the examples", member: /^tests\/(programs\/[^/]+|workspace)\//, dirs: () => [...kids("tests/programs"), "tests/workspace"], steps: ["examples", "expect-ir", "llvm", "llvm-rc", "jvm", "rc", "integrity", "example-refusals", "dex"] },
  { name: "the GTK ports", member: /^tests\/gjs\//, dirs: () => kids("tests/gjs").filter(dir => existsSync(join(selectorTree(), dir, "tsconfig.json"))), steps: ["gjs-c"] },
  { name: "the interop projects", wide: true, member: /^tests\/interop\/[^/]+\//, dirs: () => kids("tests/interop"), steps: ["interop"] },
  { name: "the blockers", member: /^tests\/refusals\/[^/]+\//, dirs: () => kids("tests/refusals"), steps: ["blockers", "integrity"] },
  { name: "the outcomes", member: /^tests\/outcomes\/[^/]+\//, dirs: () => kids("tests/outcomes"), steps: ["outcomes", "integrity", "jvm-verifies"] },
  { name: "the runtime modules", wide: true, member: /^runtime\/(node\/[^/]+|web-platform)\//, dirs: () => [...kids("runtime/node"), "runtime/web-platform"], steps: ["definitions", "integrity-runtime", "compile-time", "assembles", "c-compiles", "addons", "profile", "types", "jvm-verifies", "divergence"] },
  { name: "the bench cases", wide: true, member: /^benchmarks\/cases\/[^/]+\//, dirs: () => kids("benchmarks/cases"), steps: ["benchmark-identities", "benches", "bench-agree", "launch-agree", "dex", "expect-ir"] },
  { name: "the memory cases", wide: true, member: /^tests\/memory\/[^/]+\//, dirs: () => kids("tests/memory"), steps: ["memory"] },
];
function kids(dir) {
  try {
    return readdirSync(join(selectorTree(), dir), { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => `${dir}/${e.name}`);
  } catch {
    return [];
  }
}

/** A tsconfig's JSON: comments and trailing commas allowed, as tsc allows them. */
function readJsonc(path) {
  return once("jsonc:"+path,()=>{
  const text = readFileSync(path, "utf8");
  let out = "";
  for (let i = 0, str = false; i < text.length; i++) {
    const c = text[i];
    if (str) { out += c; if (c === "\\") out += text[++i] ?? ""; else if (c === '"') str = false; continue; }
    if (c === '"') { str = true; out += c; continue; }
    if (c === "/" && text[i + 1] === "/") { while (i < text.length && text[i] !== "\n") i++; out += "\n"; continue; }
    if (c === "/" && text[i + 1] === "*") { i = text.indexOf("*/", i + 2); if (i < 0) break; i++; continue; }
    out += c;
  }
  return JSON.parse(out.replace(/,(\s*[}\]])/g, "$1"));
  });
}

/**
 * Target constructor name -> the files it brings into every program built for
 * it, repo-relative: the `runtimeFile("...")` calls in that constructor in
 * tooling/config/src/target.ts, its `surface` and `native`. A program reaches
 * them through its nts.config.ts, and no tsconfig names them:
 * tests/interop/chromium-surface builds on Chromium's DOM surface and links
 * its native half with neither in its tsconfig.json.
 */
export function targetFiles() {
  return once("targetFiles", () => {
    const map = new Map();
    let name = null;
    for (const line of readFileSync(join(selectorTree(), "tooling/config/src/target.ts"), "utf8").split("\n")) {
      // The constructors are the members of `export const target = {`.
      const head = /^  (\w+): \(/.exec(line);
      if (head) map.set((name = head[1]), []);
      else if (line.startsWith("}")) name = null;
      for (const [, path] of line.matchAll(/runtimeFile\("([^"]+)"\)/g)) if (name) map.get(name).push(`runtime/${path}`);
    }
    return map;
  });
}

/** What the targets a program's nts.config.ts builds for bring into it (`targetFiles`). */
function configTargetInputs(dir) {
  const config = join(selectorTree(), dir, "nts.config.ts");
  if (!existsSync(config)) return [];
  const files = targetFiles();
  return [...readFileSync(config, "utf8").matchAll(/\btarget\.(\w+)\(/g)].flatMap(([, name]) => files.get(name) ?? []);
}

/** The files and directories a tsconfig takes its program from, repo-relative. */
export function tsconfigInputs(config, seen = new Set()) {
  const abs = resolve(selectorTree(), config);
  if (seen.has(abs) || !existsSync(abs)) return [];
  seen.add(abs);
  const at = dirname(abs);
  const out = [rel(abs)];
  let json;
  try { json = readJsonc(abs); } catch { return out; }
  // The part of a glob before its first wildcard is the directory it reads.
  const root = (pattern) => rel(resolve(at, pattern.split(/[*?{[]/)[0] || ".")).replace(/\/$/, "");
  for (const f of json.files ?? []) out.push(rel(resolve(at, f)));
  for (const g of json.include ?? ["**/*"]) out.push(root(g));
  const ext = Array.isArray(json.extends) ? json.extends : json.extends ? [json.extends] : [];
  for (const e of ext) if (e.startsWith(".")) out.push(...tsconfigInputs(rel(resolve(at, e.endsWith(".json") ? e : `${e}.json`)), seen));
  const opts = json.compilerOptions ?? {};
  for (const targets of Object.values(opts.paths ?? {})) for (const t of targets) out.push(root(resolve(at, opts.baseUrl ?? ".", t)));
  for (const t of opts.typeRoots ?? []) out.push(root(t));
  return out;
}

/** input (file or directory, repo-relative) -> Set of corpus names. */
/**
 * interop project -> what its build reads, as `corpusInputs` maps a corpus:
 * its directory, its tsconfig's inputs and its config's target files, so a
 * path owes the projects that read it and no other. A path no project reads
 * maps to none, and owes every project.
 */
export function interopInputs() {
  return once("interop-inputs", () => {
    const map = new InputMap();
    const add = (input, project) => { map.add(input, project); };
    for (const dir of kids("tests/interop")) {
      if (!existsSync(join(selectorTree(), dir, "build.sh"))) continue;
      const project = dir.split("/")[2];
      add(dir, project);
      const config = existsSync(join(selectorTree(), dir, "tsconfig.json")) ? `${dir}/tsconfig.json` : null;
      for (const input of config ? tsconfigInputs(config) : []) if (input !== "" && input !== ".") add(input, project);
      for (const input of configTargetInputs(dir)) add(input, project);
    }
    return map;
  });
}

export function corpusInputs() {
  return once("corpora", () => {
    const map = new InputMap();
    const add = (input, corpus) => { map.add(input, corpus); };
    for (const c of CORPORA) {
      for (const dir of c.dirs()) {
        const config = existsSync(join(selectorTree(), dir, "tsconfig.json")) ? `${dir}/tsconfig.json` : null;
        add(dir, c.name);
        for (const input of config ? tsconfigInputs(config) : tsconfigInputs("tsconfig.fixtures.json")) {
          // A config's `include` of its own directory, or of the whole tree for
          // the shared fixtures config, says nothing a directory rule does not.
          if (input === "" || input === "." || (!config && input === "")) continue;
          add(input, c.name);
        }
        for (const input of configTargetInputs(dir)) add(input, c.name);
      }
    }
    return map;
  });
}

/**
 * file or directory (repo-relative) -> Set of steps whose run reads it: the
 * paths a step's body in all.sh names, and what each named script names and
 * imports in turn.
 */
/** @param {Iterable<string>} steps */
function readsRustInputs(steps) {
  for(const step of steps)if(step==='tests'||step==='doctests')return true;
  return false;
}
/** A graph whose compiled-program corpus projects are read as `corpusProjects` says.
 * @param {StepSelectorOptions} [options] */
function stepInputGraph(options) {
  const trust=rustSelectorTrust(selectorTree(),options),corpusProjects=options?.corpusProjects;
  const changed=corpusProjects==="declared"?new Set(options?.corpusChanges??[]):undefined;
  return once("stepInputs:"+(corpusProjects??"program")+":"+JSON.stringify(changed?[...changed].sort():null)+":"+JSON.stringify(trust), () => {
    const toolingTests=discoverToolingTests(selectorTree());
    const text = readFileSync(join(selectorTree(), "tooling/gate/all.sh"), "utf8");
    const bodies = new Map();
    // A function's body runs to the next definition or step line: some are
    // one-liners (`llvm() { ( ...; backend_examples ... ); }`), and the
    // comments in between are dropped below.
    const starts = [...text.matchAll(/^([a-z_][a-z0-9_]*)\(\) \{/gm)];
    for (const [k, m] of starts.entries()) {
      const from = m.index + m[0].length;
      const rest = text.slice(from, k + 1 < starts.length ? starts[k + 1].index : text.length);
      const stop = rest.search(/^step "/m);
      bodies.set(m[1], stop < 0 ? rest : rest.slice(0, stop));
    }
    // A segment never ends in `.`: "... in tooling/x.ts." is the file, not "x.ts.".
    const PATH = /(?:^|[\s"'=(/$])((?:tooling|runtime|tests|benchmarks|results|compiler|build|docs)(?:\/[A-Za-z0-9_.@+*-]*[A-Za-z0-9_@+*-])+)/g;
    // Code, not prose: a comment that mentions a path does not read it. A
    // directory of two segments (`tooling/conformance`, from a path built
    // with a variable) is too wide to mean anything and is dropped.
    const code = (body) => body.split("\n").filter((l) => !/^\s*(#|\/\/|\*|\/\*)/.test(l)).join("\n");
    // A data tree is named wide on purpose -- `join(repo, "examples")` walks
    // every example for its nts.config.ts -- so a bare quoted top directory of
    // programs, or a short path into one, is kept.
    const DATA = /^(tests|benchmarks|runtime|docs)(\/|$)/;
    // A glob names the files it matches, not the directory it sits in:
    // `node --test tooling/gate/*.test.mjs` reads each test file, and cut back
    // to `tooling/gate` it was a directory of two segments, dropped below as
    // too wide -- so no step was found to run the gate's own tests, and a
    // change to one owed the full gate.
    const expand = (p) => {
      if (!/[*?]/.test(p)) return [p];
      const files = globSync(p, { cwd: selectorTree() });
      return files.length > 0 ? files : [p.replace(/\/[^/]*[*?].*$/, "")];
    };
    const named = (body) => [
      ...[...code(body).matchAll(PATH)]
        .flatMap((m) => { const path=m[1]; if(path===undefined)throw new Error("gate input path has no capture"); return expand(path.replace(/\/$/, "")); })
        .filter((p) => p.split("/").length > 2 || /\.[a-z]+$/.test(p) || DATA.test(p)),
      ...[...code(body).matchAll(/["'](benchmarks)["']/g)].map((m) => m[1]),
    ];
    // Canonical step declarations and collected entries can place an input.
    // A glob's expansion and paths found recursively in source text cannot:
    // they describe conservative reach, not an execution declaration.
    const exact = (/** @type {string} */ body) => {
      const text = code(body);
      return [...text.matchAll(PATH)].flatMap(match => {
        const path = match[1], token = match[0];
        if(path===undefined||token===undefined)throw new Error("canonical gate input has no captured token");
        const tail = text[(match.index ?? 0) + token.length];
        // A prefix cut off before a brace/class glob is not an exact token.
        return path && !/[*?]/.test(path) && (!tail || /[\s"'`;),|&<>]/.test(tail))
          && existsSync(join(selectorTree(), path)) ? [path] : [];
      });
    };
    const imports = (file, body) => [...body.matchAll(/(?:from\s+|import\s*\(\s*|require\(\s*)["'](\.{1,2}\/[^"']+)["']/g)].map((m) => rel(resolve(selectorTree(), dirname(file), m[1])));
    // `tooling` keyed by test entry rather than by step: what each collected
    // test file (and the selector self-test) reaches, so a change owes the
    // test files that reach it and not the whole suite.
    // `toolingHarness`: what the step's own runner reaches (the commands all.sh
    // names for it); a change there changes how every test file runs.
    const map = new InputMap(), byteReaders = new InputMap(), toolingReach = new InputMap(), toolingHarness = new InputMap();
    // `rustReach`: what each Rust runtime declaration's source reaches, so a
    // path owes the test targets that source runs in (rust-target-reach.ts).
    const rustReach = new InputMap(), rustByteReach = new InputMap(), rustModules = new InputMap();
    /** An entry's reach map: the tests step's entries are Rust sources, the
     * tooling step's are test files. @param {string} step */
    const entryReach = (step) => step === "tests" ? rustReach : toolingReach;
    /** @param {string} path @param {string} step @param {string|undefined} entry */
    const creditByteReader = (path, step, entry) => {
      byteReaders.add(path, step);
      if (entry === undefined) return;
      entryReach(step).add(path, entry);
      if (step === "tests") rustByteReach.add(path, entry);
    };
    const declared = new Set();
    const membership = new Set();
    const directories = new Map();
    /** @type {Map<string,import('./reader-inputs/main.ts').OptionalFileDeclaration&{steps:Set<string>}>} */
    const optionalFiles=new Map();
    /** @type {Map<string,import('./reader-inputs/main.ts').MembershipDeclaration&{steps:Set<string>}>} */
    const memberships=new Map();
    /** @type {Map<string,import('./module-closure.ts').ReaderObservation&{steps:Set<string>}>} */
    const observations=new Map();
    /** @type {Map<string,StepProjectMatch>} */
    const projectMatches=new Map();
    /** @type {Map<string,import('./rust-selector-record.ts').RustSelectorRoles['typedDependencies'][number]&{steps:Set<string>}>} */
    const projectedDependencies=new Map();
    /** @type {Map<string,import('./module-closure.ts').UnavailableInput&{steps:Set<string>}>} */
    const unavailableInputs=new Map();
    /** How the walk continues from `input`: a module it describes, a shell or
     * Python script whose text names further paths and the JS it launches, or
     * nothing. The runner names every step's tools; reading it would make each
     * step an input to all of them, so it owes the full gate by its own rule;
     * owed.mjs and the tests name paths as cases, not as inputs.
     * @param {string} input @returns {{kind:"none"}|{kind:"module"}|{kind:"script",named:string[],other:string[],launched:string[]}} */
    const inferenceOf = (input) => {
      const abs = join(selectorTree(), input);
      let st;
      try { st = statSync(abs); } catch { return { kind: "none" }; }
      if (/^tooling\/gate\/(all\.sh|run\.mjs|owed\.mjs|[^/]+\.test\.mjs)$/.test(input)
        || !st.isFile() || !/\.(sh|mjs|js|ts|py)$/.test(input) || st.size > 1 << 20) return { kind: "none" };
      if (/\.[cm]?[jt]sx?$/.test(input)) return { kind: "module" };
      const body = readFileSync(abs, "utf8");
      const beside = [...code(body).matchAll(/["']([A-Za-z0-9_.-]+\.(?:tsv|json|known|txt|csv|ts|mjs|js|sh|py))["']/g)]
        .map((m) => `${dirname(input)}/${m[1]}`).filter((f) => existsSync(join(selectorTree(), f)));
      const namedPaths = named(body), other = [...imports(input, body), ...beside];
      // Shell/Python remain source-format adapters. A named JS launch
      // continues through the same parsed graph without authorizing new
      // fallback placement from conservative shell text.
      const launched = [...namedPaths, ...other].filter(path => /\.[cm]?[jt]sx?$/.test(path) && existsSync(join(selectorTree(), path)) && statSync(join(selectorTree(), path)).isFile());
      return { kind: "script", named: namedPaths, other, launched };
    };
    /** How the walk treats one of its own entries (a step's runner, a
     * collected test, the self-test): an executable module is described as a
     * module whatever the queue's exclusions say; anything else is inferred
     * as the queue would. walkWith's entries are such modules.
     * @param {string} input */
    const entryOf = (input) => {
      if (/\.[cm]?[jt]sx?$/.test(input)) {
        try { if (statSync(join(selectorTree(), input)).isFile()) return /** @type {const} */ ({ kind: "module" }); }
        catch { return /** @type {const} */ ({ kind: "none" }); }
      }
      return inferenceOf(input);
    };
    /** In a declared graph, what may be new to it: the changed paths and all
     * they reach by this walk's own rules, module edges and inferred script
     * launches alike. A compiled-program request one of them declares is read
     * checked. Found in a graph of its own, before the walk.
     * @param {ReadonlySet<string>} changes */
    const changedReach = (changes) => {
      const forward = moduleGraph({sourceRoot:selectorTree(),dependencyCatalog:trust.dependencyCatalog??null,unavailableInputs:'conservative',corpusProjects:'declared'});
      try {
        return forward.withDescriptions(describe => {
          // A changed path is an entry, as the walk's own entries are: the
          // runner exclusion applies only to what the queue infers.
          const reached = new Set(changes), queue = [...changes].map(path => ({ path, entry: true })), seen = new Set();
          while (queue.length) {
            const next = /** @type {{path:string,entry:boolean}} */ (queue.shift());
            const input = normalize(next.path).split("\\").join("/");
            if (seen.has(input)) continue;
            seen.add(input);
            const inference = next.entry ? entryOf(input) : inferenceOf(input);
            if (inference.kind === "none") continue;
            if (inference.kind === "script") queue.push(...[...inference.named, ...inference.other].map(path => ({ path, entry: false })));
            const entries = inference.kind === "module" ? [input] : inference.launched;
            if (!entries.length) continue;
            for (const path of describe(entries).moduleFiles) { reached.add(path); if (/\.(?:sh|py)$/.test(path)) queue.push({ path, entry: false }); }
          }
          return reached;
        });
      } finally { forward.close(); }
    };
    const readers = changed ? changedReach(changed) : undefined;
    const projectInputs=projectInputBatch({source:selectorTree(),dependencyCatalog:trust.dependencyCatalog??null},options?.projectSlots);
    const modules = moduleGraph({sourceRoot:selectorTree(),dependencyCatalog:trust.dependencyCatalog??null,unavailableInputs:'conservative',corpusProjects,projectInputs,...(readers?{corpusReaders:readers}:{})});
    /** The tooling test files each structural fact was read for, beside its
     * steps (`entries` is a membership row's own field).
     * @param {{steps:Set<string>,testFiles?:Set<string>,rustSources?:Set<string>}} fact @param {string|undefined} entry @param {string} step */
    const credit=(fact,entry,step)=>{if(entry!==undefined)(step==="tests"?(fact.rustSources??=new Set()):(fact.testFiles??=new Set())).add(entry);};
    const directory = (/** @type {import('./module-closure.ts').DirectoryDeclaration|import('./rust-selector-record.ts').RustSelectorRoles['directories'][number]} */ row,/** @type {string} */ step,/** @type {string|undefined} */ entry=undefined) => {
      const reader=row.reader==="<entry>"?"tooling/gate/all.sh":row.reader;
      const key=[reader,row.directory,row.kind,row.member??"",row.fixture?.entry??"",row.fixture?.owner??"",JSON.stringify(row.context??null)].join("\0");
      if(row.member){map.declareMember(row.directory,row.member,step);if(entry!==undefined)entryReach(step).declareMember(row.directory,row.member,entry);}
      // A declared data population includes future members. Private grants
      // suppress only their production population and never claim it here.
      if((row.kind==='data'||row.kind==='inspection'||row.kind==='conservative')&&!row.fixture){
        map.add(row.directory,step);creditByteReader(row.directory,step,entry);
      }
      const declaration=directories.get(key)??{...row,reader,steps:new Set()};
      declaration.steps.add(step);credit(declaration,entry,step);directories.set(key,declaration);
    };
    const metadata=(/** @type {Pick<import('./module-closure.ts').InputSnapshot,'optionalFiles'|'memberships'|'observations'|'unavailableInputs'>&Partial<Pick<import('./module-closure.ts').InputSnapshot,'projectMatches'>>} */ snapshot,/** @type {string} */ step,/** @type {string|undefined} */ entry=undefined)=>{
      const bytes=(/** @type {string} */ path)=>{map.add(path,step);creditByteReader(path,step,entry);};
      for(const row of snapshot.unavailableInputs??[]){
        const key=JSON.stringify(row),fact=unavailableInputs.get(key)??{...structuredClone(row),steps:new Set()};
        fact.steps.add(step);credit(fact,entry,step);unavailableInputs.set(key,fact);
      }
      for(const row of snapshot.optionalFiles.filter(selectionInput)){
        const key=JSON.stringify([row.reader,row.path,row.context.entry,Object.entries(row.context.dataNamespaces).sort()]);
        const fact=optionalFiles.get(key)??{...row,steps:new Set()};fact.steps.add(step);credit(fact,entry,step);optionalFiles.set(key,fact);
        bytes(row.path);
      }
      for(const row of snapshot.memberships){
        const key=JSON.stringify([row.reader,row.directory,row.context.entry,Object.entries(row.context.dataNamespaces).sort()]);
        const fact=memberships.get(key)??{...row,steps:new Set()};fact.steps.add(step);credit(fact,entry,step);memberships.set(key,fact);
      }
      for(const row of snapshot.projectMatches??[]){
        const key=JSON.stringify([row.reader,row.context.entry,Object.entries(row.context.dataNamespaces).sort(),row.request]);
        const previous=projectMatches.get(key);
        if(previous&&!sameOracleObservation(previous.files,row.files))throw Error('project matches changed during selection: '+row.request.path);
        const fact=previous??{...structuredClone(row),steps:new Set()};fact.steps.add(step);credit(fact,entry,step);projectMatches.set(key,fact);
      }
      for(const row of snapshot.observations){
        const key=JSON.stringify([row.reader,row.protocol,row.observation.kind,row.observation.path,row.context.entry,Object.entries(row.context.dataNamespaces).sort(),row.capability??null]);
        const previous=observations.get(key);
        if(previous&&!sameOracleObservation(previous.observation.value,row.observation.value))throw Error('reader observation changed during selection: '+row.observation.path);
        const fact=previous??{...row,steps:new Set()};fact.steps.add(step);credit(fact,entry,step);observations.set(key,fact);
        if(!row.observationOnly)delete fact.observationOnly;
        if(previous){
          const causes=new Map(fact.causes.map(value=>[JSON.stringify(value),value]));
          for(const value of row.causes)causes.set(JSON.stringify(value),value);fact.causes=[...causes.values()];
        }
        const dependency=readerObservationDependency(selectorTree(),row);
        if(!row.observationOnly&&dependency?.bytes)bytes(dependency.path);
      }
    };
    /** @type {Map<string,{named:string[],other:string[],data?:string[],directories?:import('./module-closure.ts').DirectoryDeclaration[],bytes?:import('./module-closure.ts').ByteInputDeclaration[],metadata?:Pick<import('./module-closure.ts').InputSnapshot,'optionalFiles'|'memberships'|'observations'|'unavailableInputs'|'projectMatches'>}>} */
    const inferred = new Map();
    const add = (/** @type {string} */ input, /** @type {string} */ step) => { map.add(input, step); };
    /** One walk of a step's entries: their module graph, then the shell and
     * Python inference queue. An `entry` also credits every input it reaches
     * to that tooling test file.
     * @param {Parameters<Parameters<ReturnType<typeof moduleGraph>['withDescriptions']>[0]>[0]} describe
     * @param {string} step @param {string[]} moduleEntries @param {string[]} queue @param {string|undefined} entry */
    const walkWith = (describe, step, moduleEntries, queue, entry) => {
      const harness = step === "tooling" && entry === undefined;
      const reach = (/** @type {string} */ input) => { map.add(input, step); if (entry !== undefined) toolingReach.add(input, entry); else if (harness) toolingHarness.add(input, step); };
      // The parser follows import/export declarations, never data strings
      // containing import-shaped text or paths quoted by a private fixture.
      const placed = new Set();
      const entries=[...moduleEntries];
      while (entries.length) {
        const batch = [...new Set(entries.splice(0))].filter(input => !placed.has(input));
        if (!batch.length) break;
        const snapshot=describe(batch, row => directory(row,step,entry),row=>creditByteReader(row.path,step,entry));
        metadata(snapshot,step,entry);
        for(const input of snapshot.placingFiles)declared.add(input);
        for (const input of snapshot.files) {
          if (placed.has(input)) continue;
          placed.add(input); reach(input);
        }
        // Corpus bytes are inputs, not host modules: their quoted paths and
        // imports must never turn into readers of unrelated repository data.
        queue.push(...snapshot.moduleFiles.filter(path=>/\.(?:sh|py)$/.test(path)));
      }
      const seen = new Set();
      while (queue.length) {
        const queued = queue.shift();
        if(typeof queued!=="string")throw new Error("gate input queue contains a non-path");
        const input = normalize(queued).split("\\").join("/");
        if (seen.has(input)) continue;
        seen.add(input);
        reach(input);
        let references=inferred.get(input);
        if(!references){
        const inference=inferenceOf(input);
        if(inference.kind==="none"){inferred.set(input,{named:[],other:[]});continue;}
        // Module declarations already preserve private fixture contexts. Never
        // flatten their module members back into production-context walks, or
        // infer readers from diagnostics, query strings and generated data.
        if (inference.kind==="module") {
          /** @type {import('./module-closure.ts').ByteInputDeclaration[]} */
          const bytes=[];
          const snapshot=describe([input],undefined,row=>bytes.push(row));
          references={named:[],other:snapshot.moduleFiles.filter(path=>/\.(?:sh|py)$/.test(path)),data:snapshot.files,directories:snapshot.directories,bytes,metadata:snapshot};
        } else {
          references={named:inference.named,other:[...inference.other]};
          /** @type {import('./module-closure.ts').ByteInputDeclaration[]} */
          const bytes=[];
          const launchedInputs=describe(inference.launched,undefined,row=>bytes.push(row));
          references.bytes=bytes;
          references.other.push(...launchedInputs.moduleFiles.filter(path=>/\.(?:sh|py)$/.test(path)));
          references.data=launchedInputs.files;
          references.directories=launchedInputs.directories;
          references.metadata=launchedInputs;
        }
        inferred.set(input,references);
        }
        if(references.metadata)metadata(references.metadata,step,entry);
        for(const row of references.directories??[])directory(row,step,entry);
        for(const row of references.bytes??[])creditByteReader(row.path,step,entry);
        for(const data of references.data??[])reach(data);
        queue.push(...references.named, ...references.other);
      }
    };
    try {return modules.withDescriptions(describe=>{const walk=(/** @type {string} */ step,/** @type {string[]} */ moduleEntries,/** @type {string[]} */ queue,/** @type {string|undefined} */ entry)=>walkWith(describe,step,moduleEntries,queue,entry);try {for (const m of text.matchAll(/^step "([a-z0-9-]+)"\s+(.+)$/gm)) {
      const step = m[1], rawCommand = m[2];
      if(!step||rawCommand===undefined)throw new Error("canonical gate step has no name or command");
      const command = rawCommand.trim();
      // Dynamic collection is an execution input just like a literal script
      // argument. Start from those exact entries so their imports/readers keep
      // their step reach after all.sh stops naming fixed folder globs.
      // Each collected tooling test is walked as its own entry, so its reach
      // is kept per file; the step's other entries (the runner all.sh names)
      // reach the step without any test file of their own.
      const attributed = step === "tooling" ? [...toolingTests.files, ...(existsSync(join(selectorTree(), TOOLING_SELF_TEST)) ? [TOOLING_SELF_TEST] : [])] : [];
      const queue = step === "tooling" ? []
        : toolingTests.exclusions.filter(row=>row.step===step).map(row=>row.path);
      const entries = [...queue];
      // The step's function, and every all.sh function it calls (llvm calls
      // backend_examples, which runs agree.mjs).
      const fns = [command.split(/\s+/)[0]];
      for (let k = 0; k < fns.length; k++) {
        const body = bodies.get(fns[k]);
        if (body === undefined) continue;
        queue.push(...named(body));
        entries.push(...exact(body));
        // Called: a function name where a command starts, not any word.
        for (const m of code(body).matchAll(/(?:^|[;&|(]|\$\(|then|do|else)\s*([a-z_][a-z0-9_]*)\b/gm)) {
          if (bodies.has(m[1]) && !fns.includes(m[1])) fns.push(m[1]);
        }
      }
      queue.push(...named(` ${command.replace(/^\.\//, "")}`));
      entries.push(...exact(` ${command.replace(/^\.\//, "")}`));
      // A canonical directory argument is a corpus/data input. Its tracked
      // members are not host tooling modules whose new URL expressions run.
      const moduleEntries=[];
      for(const input of new Set(entries)){
        if(statSync(join(selectorTree(),input)).isDirectory()){
          const files=trackedFiles().filter(path=>path.startsWith(input+"/"));
          directory({reader:"<entry>",directory:input,files,kind:"data"},step);
          membership.add(input);add(input,step);
        }else moduleEntries.push(input);
      }
      walk(step,moduleEntries,queue,undefined);
      for(const entry of attributed)walk(step,[entry],[entry],entry);
    }
    // Reuse ends with the step loop. Detached facts belong to the final
    // graph; Rust selection has no further use for inference snapshots.
    }finally{inferred.clear();}
    // **What the Rust tests read**, from their declarations
    // (rust-runtime-inputs.json) and the modules those declarations import,
    // walked like any step's entries. Compiled reads (`include_str!`, the
    // crate's own package directory) are the crate graph's, in `owed`. No
    // stored record is consulted, so a change no Rust test reads owes none.
    const catalogue=new Set(allSteps());
    if(catalogue.has('tests')){
      const declarations=bindRustRuntimeDeclarations(readRustRuntimeManifest(join(selectorTree(),RUST_RUNTIME_DECLARATIONS)),rustRuntimeTargets());
      // A changed declaration list may declare any of its projects anew.
      const rust=moduleGraph({sourceRoot:selectorTree(),declarations,dependencyCatalog:trust.dependencyCatalog??null,unavailableInputs:'conservative',corpusProjects,projectInputs,
        ...(readers?{corpusReaders:readers,declarationSource:RUST_RUNTIME_DECLARATIONS}:{})});
      try{
        // One description per declaring source, so each reached path keeps
        // the sources whose test targets read it.
        rust.withDescriptions(describeRust=>{
          for(const source of [...declarations.keys()].sort()){
            const snapshot=describeRust([source],row=>directory(row,'tests',source),row=>creditByteReader(row.path,'tests',source));
            metadata(snapshot,'tests',source);
            for(const path of snapshot.placingFiles)declared.add(path);
            for(const path of snapshot.files){map.add(path,'tests');rustReach.add(path,source);}
            // The modules it executes, which may run a binary themselves.
            for(const path of [...snapshot.moduleFiles,...snapshot.hostFiles])rustModules.add(path,source);
          }
        });
      }finally{rust.close();}
    }
    // **Hand-overs through the runner.** run.mjs gives one step another's
    // output (`if (step.name === "definitions" && plan.includes("integrity-
    // runtime")) e.NTS_DEFINITIONS_FROM = ...`): definitions and compile-time
    // read what integrity --runtime kept, and addons what profile emitted. So
    // whatever the giving step runs, the taking step runs too.
    const runner = readFileSync(join(selectorTree(), "tooling/gate/run.mjs"), "utf8");
    for (const m of runner.matchAll(/step\.name === "([a-z0-9-]+)" && plan\.includes\("([a-z0-9-]+)"\)\)\s*e\.NTS_[A-Z_]+\s*=/g)) {
      const [, taker, giver] = m;
      if(!taker||!giver)throw new Error("gate input handover has no step name");
      for(const inputs of [map,byteReaders])for(const steps of inputs.values())if(steps.has(giver))steps.add(taker);
      for(const facts of [directories,optionalFiles,memberships,observations,projectMatches,projectedDependencies,unavailableInputs])for(const row of facts.values())if(row.steps.has(giver))row.steps.add(taker);
    }
    return { reach: map, byteReaders, toolingReach, toolingHarness, rustReach, rustByteReach, rustModules, declared, directories, membership, optionalFiles,memberships,observations,projectMatches,projectedDependencies,unavailableInputs,
      observationIndex:observations.size?readerObservationIndex(selectorTree(),observations.values(),trackedFiles(),modules.membershipIndex()):undefined,
      projectedIndex:projectedDependencies.size?readerDependencyIndex(projectedDependencies.values(),row=>row.dependency,trackedFiles(),modules.membershipIndex()):undefined,
      membershipIndex:memberships.size?modules.membershipIndex():undefined,tracked:new Set(trackedFiles()) };
    });} finally {closeModuleGraphOwners([{name:'step module graph',close:modules.close},{name:'selector project inputs',close:projectInputs.close}]);}
  });
}

/** @param {import('./rust-selector-selection.ts').RustSelectorOptions} [options] */
export function stepInputs(options) { return stepInputGraph(options).reach; }

function declaredInput(/** @type {string} */ path,/** @type {import('./rust-selector-selection.ts').RustSelectorOptions} */ options) {
  const graph=stepInputGraph(options);
  if(graph.reach.declaresMember(path))return true;
  if(graph.declared.has(path))return true;
  if(!graph.tracked.has(path))return false;
  for(let input=path;;){
    if(graph.membership.has(input))return true;
    const slash=input.lastIndexOf("/");if(slash<0)return false;
    input=input.slice(0,slash);
  }
}

/** @param {import('./rust-selector-selection.ts').RustSelectorOptions} [options] */
export function inputDirectoryDeclarations(options) {
  return [...stepInputGraph(options).directories.values()].map(row => ({
    reader: row.reader, directory: row.directory, kind:row.kind, files: 'files' in row?row.files.length:row.fileCount, steps: [...row.steps].sort(),
    ...(row.fixture?{fixture:row.fixture}:{}),...(row.member?{member:row.member}:{}),...(row.context?{context:structuredClone(row.context)}:{}),
  })).sort((a, b) => a.reader.localeCompare(b.reader) || a.directory.localeCompare(b.directory));
}

/** Canonical metadata keeps its context; it is never an ownership prefix. */
/** @param {import('./rust-selector-selection.ts').RustSelectorOptions} [options] */
export function inputMetadataDeclarations(options){
  const graph=stepInputGraph(options);
  const context=(/** @type {import('./reader-inputs/main.ts').ReaderContext} */ value)=>({entry:value.entry,dataNamespaces:{...value.dataNamespaces}});
  return {optionalFiles:[...graph.optionalFiles.values()].map(row=>({...row,context:context(row.context),steps:[...row.steps].sort()})),
    memberships:[...graph.memberships.values()].map(row=>({...row,context:context(row.context),entries:row.entries.map((/** @type {import('./reader-inputs/main.ts').DirectoryEntry} */ entry)=>({...entry})),steps:[...row.steps].sort()})),
    observations:[...graph.observations.values()].map(row=>({...row,context:context(row.context),observation:structuredClone(row.observation),causes:structuredClone(row.causes),steps:[...row.steps].sort()})),
    dependencies:[...graph.projectedDependencies.values()].map(row=>({...structuredClone(row),steps:[...row.steps].sort()})),
    unavailableInputs:[...graph.unavailableInputs.values()].map(row=>({...structuredClone(row),steps:[...row.steps].sort()}))};
}

/** The entries of `map` (input -> Set) that cover `path`: the path itself, or a directory above it. */
export function covering(map, path) {
  if (map instanceof InputMap) return map.covering(path);
  const out = new Set();
  for (const [input, names] of map) if (input === "." || path === input || path.startsWith(`${input}/`)) for (const n of names) out.add(n);
  return out;
}

/** A tree input has only its own path and its ancestors as possible readers.
 * Keep declaration order without scanning every other file for every query. */
/** @extends {Map<string, Set<string>>} */
class InputMap extends Map {
  /** @type {Map<string, number>} */
  #positions = new Map();
  /** @type {Map<string,Map<string,Set<string>>>} */
  #members = new Map();
  #next = 0;
  constructor() { super(); }
  /** @override */
  set(/** @type {string} */ input, /** @type {Set<string>} */ names) {
    if (!this.has(input)) this.#positions.set(input, this.#next++);
    return super.set(input, names);
  }
  add(/** @type {string} */ input, /** @type {string} */ name) {
    const names = this.get(input);
    if (names) names.add(name);
    else this.set(input, new Set([name]));
  }
  declareMember(/** @type {string} */ directory,/** @type {string} */ member,/** @type {string} */ step){
    const owners=this.#members.get(member)??new Map();
    const steps=owners.get(directory)??new Set();steps.add(step);owners.set(directory,steps);this.#members.set(member,owners);
  }
  memberReaders(/** @type {string} */ path){
    const out=new Set(),member=path.slice(path.lastIndexOf('/')+1);
    for(const [directory,steps]of this.#members.get(member)??[])
      if((directory===''||path.startsWith(directory+'/'))&&matchesModuleMember(directory?path.slice(directory.length+1):path,member))
        for(const step of steps)out.add(step);
    return out;
  }
  declaresMember(/** @type {string} */ path){return this.memberReaders(path).size>0;}
  /** @override */
  delete(/** @type {string} */ input) {
    this.#positions.delete(input);
    return super.delete(input);
  }
  /** @override */
  clear() { this.#positions.clear(); this.#members.clear(); super.clear(); }
  covering(/** @type {string} */ path) {
    const inputs = [];
    if (path !== "." && this.has(".")) inputs.push(".");
    for (let input = path;;) {
      if (this.has(input)) inputs.push(input);
      const slash = input.lastIndexOf("/");
      if (slash < 0) break;
      input = input.slice(0, slash);
    }
    inputs.sort((a, b) => (this.#positions.get(a) ?? 0) - (this.#positions.get(b) ?? 0));
    const out = new Set();
    for (const input of inputs) for (const name of this.get(input) ?? []) out.add(name);
    for(const name of this.memberReaders(path))out.add(name);
    return out;
  }
}

/** Package owners of Rust embeds, non-.rs modules and Cargo build watches.
 * A Cargo watch owns its requested path, including Cargo's default watch.
 * The behavioral projection leaves source identity watches to Cargo.
 * @returns {Map<string,Set<string>> & {behavioral?:InputMap}} */
export function rustCompileInputs() {
  return once("rust-compile-inputs", () => {
    const root=selectorTree(),map=new InputMap(),behavioral=new InputMap();
    const metadata=cargoMetadata(root);
    const {builds,sources}=cargoCompileTargets(metadata,root);
    for(const {source,directory} of builds){
      const inputs=cargoBuildInputScopes(root,source,directory);
      for(const input of inputs.all)map.add(input,directory);
      for(const input of inputs.behavioral)behavioral.add(input,directory);
    }
    const {includes,modules}=cargoCompileInventory(root,sources,builds);
    for(const [directory,inputs] of includes){
      for(const input of inputs){
        map.add(input,directory);
        behavioral.add(input,directory);
      }
    }
    // Rust sources already have lexical and target-level reach. Cargo's
    // module declarations supply the same costs for other file extensions.
    for(const [directory,paths] of modules)for(const path of paths)if(!path.endsWith('.rs')){
      map.add(path,directory);
      behavioral.add(path,directory);
    }
    return Object.assign(map,{behavioral});
  });
}

/** The inputs that can change a Cargo build script's emitted watches. */
function cargoWatchProducers(){
  return once("cargo-watch-producers",()=>{
    const root=selectorTree();
    return cargoBuildProducers(root,cargoCompileTargets(cargoMetadata(root),root).builds);
  });
}

/** File location attributes Rust sources and package manifests only. */
export function rustSourceCrate(/** @type {string} */ path){
  return path.endsWith(".rs")||path.endsWith("/Cargo.toml")?crateOf(path):null;
}

/** Which changed paths this source snapshot attributes to Rust compilation.
 * @param {readonly {path:string}[]} changes */
export function rustCompilePaths(changes){
  return changes.map(change=>change.path).filter(path=>rustSourceCrate(path)!==null||covering(rustCompileInputs(),path).size>0);
}

/**
 * What a change owes. **When unsure, owe more**: the one failure that is not
 * acceptable is a change that needs a step being judged not to owe it. So
 * every source below adds to what a path owes and none replaces another:
 *
 *   - the hand-written rules a path matches;
 *   - the crate graph: a Rust source, manifest or behavioral compile input
 *     owes the rules of that crate and of every crate that
 *     depends on it -- a crate's own rule adds to its dependents', never
 *     stands in for them -- and a crate in that closure with no rule owes the
 *     full gate. Cargo's source identity readers also owe the Rust checks;
 *   - the corpora: a path inside a gated program's directory (by its path, so
 *     a deleted or renamed one counts) or named by its tsconfig owes the steps
 *     that compile that corpus;
 *   - what each step runs (`stepInputs`).
 *
 * A path owes the full gate when a rule says so, when none of these gave it a
 * step, or when it is an instrument the step map cannot place.
 */
export function rulesFor(/** @type {string} */ path,/** @type {boolean} */ added) {
  const cache=once("matched-rules",()=>[new Map(),new Map()]),matches=cache[added?1:0];
  if(!matches.has(path)){
    const rules=RULES.filter(rule=>(/** @type {(path:string,added:boolean)=>boolean} */(rule.when))(path,added));
    if(isToolingTest(path)){
      const exclusions=once("tooling-test-exclusions",()=>readToolingTestExclusions(selectorTree(),allSteps()));
      const step=toolingTestStep(path,exclusions);
      if(step===undefined)throw new Error("tooling test has no execution step: "+path);
      rules.push({name:"a tooling test entry",steps:[step],settled:true,wide:step!=="tooling",arms:[]});
    }
    matches.set(path,rules);
  }
  return matches.get(path);
}

/** How a selection of `changes` reads the corpus projects: 'declared' (no
 * Program) only when no changed path lies in the corpus region or is an
 * installation catalog pin. A selector decides it once per question (a
 * range's endpoints share it) and passes it to owed and selfTest; a declared
 * graph has no corpus Program reach, so it never answers such a selection.
 * @param {readonly {path:string}[]} changes @param {StepSelectorOptions} [options] */
export function corpusMode(changes, options) {
  const trust=rustSelectorTrust(selectorTree(),options);
  return corpusProjectsFor(changes.map(change => change.path), installationPins(trust.committedSource?.tree??selectorTree(), trust.dependencyCatalog??null));
}

/** The accepted-source trust with the selection's corpus mode and changes,
 * which rustSelectorTrust does not carry. @param {StepSelectorOptions} [options] */
function selectorTrust(options) {
  const {corpusProjects,corpusChanges,projectSlots}=options??{};
  return {...rustSelectorTrust(selectorTree(),options),...(corpusProjects?{corpusProjects}:{}),...(corpusChanges?{corpusChanges}:{}),...(projectSlots===undefined?{}:{projectSlots})};
}

/**
 * Resolve the live inputs at the same boundary as selection. A caller with
 * already observed graph facts can supply them to the same policy.
 * @param {StepSelectorOptions} [options]
 */
export function selectorObservations(options) {
  const trust=selectorTrust(options);
  // Every selection needs Cargo ownership, including a prose-only change.
  // Validate that prerequisite before opening the TypeScript reader graph.
  crates();
  const graph=stepInputGraph(trust);
  return {
    graph,
    rustReach:()=>rustReachOf(graph),
    declared: (/** @type {string} */ path) => declaredInput(path,trust),
    rules:rulesFor, rustInput, crates, rustSourceCrate, rustCompileInputs, cargoWatchProducers, dependents, testDependents, interopInputs, corpusInputs,
    toolingTestStep: (/** @type {string} */ path) => toolingTestStep(path,once("tooling-test-exclusions",()=>readToolingTestExclusions(selectorTree(),allSteps()))),
    removedProjects: (/** @type {Iterable<StepProjectMatch>} */ matches,/** @type {readonly import('./reader-metadata.ts').MetadataChange[]} */ changes) => {
      const compare=(/** @type {Pick<import('./owed-range.ts').CommittedSelectorSource,'tree'|'revision'>} */ source) =>
        removedProjectMatches(source.tree,matches,changes,source.revision);
      const base=options?.projectBase??trust.committedSource;
      return base?compare(base):withCommittedSelectorSource(selectorTree(),compare);
    },
  };
}

/** @typedef {ReturnType<typeof selectorObservations>} LiveSelectorObservations */
/** @typedef {Omit<LiveSelectorObservations,'graph'>&{graph:Pick<LiveSelectorObservations['graph'],'projectMatches'|'unavailableInputs'|'observationIndex'|'projectedIndex'|'membershipIndex'|'memberships'>&{reach:Map<string,Set<string>>,byteReaders:Map<string,Set<string>>,toolingReach:Pick<InputMap,'covering'>,toolingHarness:Pick<InputMap,'covering'>,rustReach:Pick<InputMap,'covering'>,rustByteReach?:Pick<InputMap,'covering'>}}} SelectorObservations */

/** @param {StepSelectorOptions} [options] @param {SelectorObservations} [observations] */
export function owed(changes,options,observations=selectorObservations(options)) {
  const out = [];
  const metadataGraph=observations.graph;
  /** The tooling test files a path's change owes: those whose entry reaches
   * it, and the path itself when it is a collected test. A path the step's
   * own runner reaches, or that no entry reaches, owes the whole suite
   * (`toolingOwed`), under a rule that names it.
   * @param {string} path @returns {string[]|"all"} */
  const toolingOf = (path) => {
    // What the step's own runner runs on changes how every file runs.
    if (metadataGraph.toolingHarness.covering(path).size) return "all";
    const files = new Set(metadataGraph.toolingReach.covering(path));
    if (isToolingTest(path) && observations.toolingTestStep(path) === "tooling") files.add(path);
    return files.size ? [...files].sort() : "all";
  };
  /** The test targets the Rust sources in `sources` run in, or every target
   * when one of them has no known owner. @param {Iterable<string>} sources */
  const sourceTargets = (sources) => {
    const reach = observations.rustReach(), out = new Set();
    for (const source of sources) {
      const targets = reach.ofSource(source);
      if (!targets) return "all";
      for (const target of targets) out.add(target);
    }
    return out;
  };
  /** The Rust test targets a path's change owes: what compiles it (a Rust
   * source, its package manifest, a declared build or include input), and the
   * targets whose runtime declarations reach it. A path neither attributes
   * owes every target, under a rule that names it (`ALL_RUST_TARGETS`).
   * A precise change reaches Cargo and runtime readers of the changed bytes.
   * @param {string} path @returns {string[]|"all"} */
  const rustOf = (path, precise = false) => {
    const reach = observations.rustReach(), out = new Set();
    if (WORKSPACE_CARGO_INPUT.test(path) || reach.problem) return "all";
    const merge = (/** @type {Set<string>|"all"|null} */ targets) => { if (!targets || targets === "all") return false; for (const target of targets) out.add(target); return true; };
    if (!precise) {
      if (path.endsWith(".rs") && !merge(reach.ofSource(path))) return "all";
      const own = observations.rustSourceCrate(path);
      if (own && path === `${own}/Cargo.toml`) merge(reach.ofPackage(own));
    }
    const runtimeReaders = precise ? metadataGraph.rustByteReach?.covering(path) ?? [] : metadataGraph.rustReach.covering(path);
    if (!merge(sourceTargets(runtimeReaders))) return "all";
    for (const crate of covering(observations.rustCompileInputs(), path)) merge(reach.ofPackage(crate));
    return out.size ? [...out].sort() : "all";
  };
  /** A structural fact's Rust test targets: those of the sources that read it. */
  const rustOfRow = (/** @type {{rustSources?:Set<string>}} */ row) => {
    if (!row.rustSources?.size) return "all";
    const targets = sourceTargets(row.rustSources);
    return targets === "all" || !targets.size ? "all" : [...targets].sort();
  };
  // A scope fallback names a step's full scope and inherits the calling row's precision.
  const scopeFallbackMetadata = (/** @type {{precise: boolean}} */ row) => row.precise ? { precise: true } : {};
  // `projects`: the interop projects these steps owe, when the source can
  // say; otherwise every one (see `interopOwed`). `tooling`: the test files
  // its `tooling` step owes, when not those reaching `path` (`toolingOf`).
  // `rust`: the test targets its `tests` step owes, when not `rustOf(path)`.
  /** @param {string} name @param {string} path @param {readonly string[]} steps
   * @param {import('./rule-metadata.ts').RuleMetadata} [extra] @param {readonly string[]|null} [projects]
   * @param {string[]|"all"} [tooling] @param {string[]|"all"} [rust] @returns {any} */
  const add = (name, path, steps, extra = {}, projects = null, tooling = undefined, rust = undefined) => {
    let r = out.find((x) => x.name === name);
    if (!r) { r = { name, paths: [], steps: [], arms: [], precise: true }; out.push(r); }
    Object.assign(r, mergeRuleMetadata(r, extra));
    if (!r.paths.includes(path)) r.paths.push(path);
    // Both preparation arms have exactly the same subjects. Centralising the
    // implication keeps future compile-time rules from silently missing RC.
    // A backend's recorded test262 steps and its census hold the same
    // records, so a change that owes the one owes the other.
    for (const st of steps.flatMap(st => st === "compile-time" ? [st, "compile-time-rc"] : CENSUS_OF[st] ? [st, CENSUS_OF[st]] : [st])) {
      if (!r.steps.includes(st)) r.steps.push(st);
    }
    if (steps.includes("interop")) {
      r.interop = !projects || r.interop === "all" ? "all" : [...new Set([...(r.interop ?? []), ...projects])];
    }
    if (steps.includes("tooling")) {
      const files = tooling ?? toolingOf(path);
      r.tooling = files === "all" || r.tooling === "all" ? "all" : [...new Set([...(r.tooling ?? []), ...files])].sort();
      // The fallback names each path that widens the step to every file.
      if (files === "all" && name !== WHOLE_TOOLING_SUITE) add(WHOLE_TOOLING_SUITE, path, ["tooling"], scopeFallbackMetadata(r), null, "all");
    }
    if (steps.includes("tests")) {
      const targets = rust ?? rustOf(path);
      r.rust = targets === "all" || r.rust === "all" ? "all" : [...new Set([...(r.rust ?? []), ...targets])].sort();
      // The fallback names each path that widens the step to every target.
      if (targets === "all" && name !== ALL_RUST_TARGETS) add(ALL_RUST_TARGETS, path, ["tests"], scopeFallbackMetadata(r), null, undefined, "all");
    }
    return r;
  };
  /** A structural fact's test entries, or the whole suite when no test read it. */
  const entriesOf = (/** @type {{steps:Set<string>,testFiles?:Set<string>}} */ row) => row.testFiles?.size ? [...row.testFiles].sort() : "all";
  const full = [];
  const all = observations.crates();

  /** Cargo readers owe compile checks. Only behavioral roots contribute
   * production gate rules. A dev-dependency retains its tests and doctests.
   * @param {string} path @param {boolean} added @param {Set<string>} roots
   * @param {Set<string>|null} behavioralRoots */
  const addCrateRules = (path, added, roots, behavioralRoots) => {
    if (!roots.size) return 0;
    const precise = behavioralRoots === null;
    const compiledTargets = rustOf(path, precise);
    let gave = 0;
    for (const root of roots) {
      const production = behavioralRoots?.has(root) ? new Set(observations.dependents(root)) : undefined;
      for (const dir of observations.testDependents(root)) {
        const crate = all.get(dir);
        const via = dir === root ? path : `${path} (through ${crate.name})`;
        const compiled = ['build', 'clippy', 'rustfmt',
          ...(crate.runtimeTargets.some((/** @type {{unitTests:boolean}} */ target) => target.unitTests) ? ['tests'] : []),
          ...(crate.doctests ? ['doctests'] : [])];
        const row = add('a Rust compile input through Cargo', via, compiled, {precise, wide:false}, null, toolingOf(path), compiledTargets);
        if (crate.doctests) row.doctests = [...new Set([...(row.doctests ?? []), crate.name])];
        gave += compiled.length;
        if (!production?.has(dir)) continue;
        const rules = crateRules(dir, observations.rules);
        if (!rules.length) {
          full.push(`${path} (${crate.name} has no rule in owed.mjs)`);
          continue;
        }
        for (const rule of rules) {
          add(dir === root && observations.rules(path, added).includes(rule) ? rule.name : `${rule.name}, through the crate graph`, via, rule.steps, { full: rule.full }, rule.interop?.(), toolingOf(path), rule.rustTargets === "reach" ? compiledTargets : "all");
          gave += rule.steps.length + (rule.full ? 1 : 0);
        }
      }
    }
    return gave;
  };

  // Structural reads precede prose and record precision: a new Markdown child
  // can change an enumeration even though editing its prose cannot.
  if(metadataGraph.projectMatches.size&&changes.some((/** @type {import('./reader-metadata.ts').MetadataChange} */ change)=>change.deleted)){
    /** @type {Iterable<StepProjectMatch>} */
    const matches=metadataGraph.projectMatches.values();
    for(const [row,paths]of observations.removedProjects(matches,changes))
      for(const path of paths)add('project matches read by '+row.reader,path,[...row.steps],{precise:false,wide:true},null,entriesOf(row),rustOfRow(row));
  }
  if(changes.length)for(const row of metadataGraph.unavailableInputs.values())
    add('installation inputs unknown: '+row.reason+' (read by '+row.reader+')',changes[0].path,[...row.steps],{precise:false,wide:true},null,entriesOf(row),rustOfRow(row));
  for(const [row,subjects]of metadataGraph.observationIndex?.affected(changes)??[])
    for(const path of subjects)add(row.observation.kind+' read by '+row.reader,path,[...row.steps],{precise:false,wide:true},null,entriesOf(row),rustOfRow(row));
  for(const [row,subjects]of metadataGraph.projectedIndex?.affected(changes)??[])
    for(const path of subjects)add(row.dependency.kind+' read by '+row.reader,path,[...row.steps],{precise:false,wide:true});
  if(metadataGraph.membershipIndex)for(const row of metadataGraph.memberships.values()){
    if(!metadataGraph.membershipIndex.affected(row,changes))continue;
    for(const change of changes)if(row.directory===''||change.path===row.directory||change.path.startsWith(row.directory+'/'))
      add('directory membership read by '+row.reader,change.path,[...row.steps],{precise:false,wide:true},null,entriesOf(row),rustOfRow(row));
  }
  let ordinary = false;
  for (const change of changes) {
    const { path, added = false } = change;
    if (path.endsWith('.rs') || /(?:^|\/)Cargo\.(?:toml|lock)$/.test(path) || path === RUST_RUNTIME_DECLARATIONS)
      add("a Rust runtime structure input",path,["rust-runtime-structure"],{precise:true});
    if (/(?:^|\/)Cargo\.toml$/.test(path)||coversCompileInput(observations.cargoWatchProducers(),path))
      add("a Cargo watch producer",path,["cargo-watch-parity"],{precise:true,wide:true});
    const ownCrate = observations.rustSourceCrate(path);
    const compileInputs = observations.rustCompileInputs();
    const compileReaders = covering(compileInputs, path);
    const behavioralReaders = compileInputs.behavioral ? covering(compileInputs.behavioral, path) : compileReaders;
    if (path.startsWith("results/") && all) {
      const readers = new Set([...covering(metadataGraph.reach, path)]);
      for (const name of covering(observations.corpusInputs(), path)) for (const step of CORPORA.find(c => c.name === name).steps) readers.add(step);
      for (const rule of observations.rules(path, added)) for (const step of rule.steps) readers.add(step);
      const fullReader = observations.rules(path, added).some(rule => rule.full);
      // A future compiled include or corpus input keeps its full ordinary
      // reach. Only an output with no execution reader owes just the tree checks.
      if (!fullReader && !ownCrate && !compileReaders.size && [...readers].every(step => TREE_CHECKS.includes(step))) {
        add(benchmarkRecord(path) ? "benchmark run records" : "tool-written results", path, [...readers], {precise:true});
        continue;
      }
    }
    // Behavioral compile readers can observe even a prose-only edit. The
    // source digests read its bytes too, but only owe Cargo's checks.
    let precise = behavioralReaders.size ? null : preciseChange(change);
    if (precise === "comments" && path.endsWith(".rs") && !ownCrate) precise = null;
    if (precise) {
      const records = ["test262-cases", "test262-builtins-cases", "test262-rest-cases", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm"];
      // A changed/removed feature also owes the full metadata selection: it
      // can leave an upstream feature unclassified. Prose cannot do that.
      const steps = precise === "classification meaning" ? ["audit", "test262", ...records] : [...TREE_CHECKS];
      // Declared byte reads survive token/prose precision. An ordinary module
      // import alone does not turn every comment into an execution change.
      steps.push(...covering(metadataGraph.byteReaders,path));
      const byteTargets = steps.includes("tests") ? rustOf(path, true) : undefined;
      const row = add(precise, path, steps, { precise: true }, null, undefined, byteTargets);
      if (precise === "comments" && path.endsWith(".rs") && all?.get(ownCrate)?.doctests) {
        const name = all?.get(ownCrate)?.name;
        if (!name) throw new Error(`no crate name for ${path}`);
        row.steps.push("doctests");
        row.doctests = [...new Set([...(row.doctests ?? []), name])];
      }
      addCrateRules(path, added, compileReaders, null);
      if (precise === "classification meaning") ordinary = true;
      continue;
    }
    ordinary = true;
    let gave = 0;
    let settled = false;
    let unplaced = null; // why the path owes the full gate, when it does
    let unrun = false; // an instrument no step's scripts were found to run
    const matchedRules=observations.rules(path,added);
    for (const rule of matchedRules) {
      // A hand-written rule owes every Rust test target unless it says its
      // targets are its path's reach: when unsure, owe more.
      add(rule.name, path, rule.steps, { arms: rule.arms, full: rule.full, wide: rule.wide }, rule.interop?.(), rule.toolingFiles, rule.rustTargets === "reach" ? undefined : "all");
      gave += rule.steps.length;
      if (rule.full) gave += 1;
      if (rule.settled) settled = true;
      if (rule.placedBy === "stepInputs" && !observations.declared(path)) unrun = true;
    }
    // A settled rule is the claim that no gate step reaches the path, which is
    // the question an unplaced instrument leaves open.
    if (unrun && !settled) unplaced = "an instrument no step's scripts were found to run";
    // Rust sources and configuration owe the build, lints and tests.
    // This places nothing: a Rust input no rule reads still owes the
    // full gate below.
    if (observations.rustInput(path)) add(RUST_INPUT, path, ["build", ...RUST_STEPS], { wide: false });
    // The test timing lint reads every test file and shared fixture module as
    // data, by its own predicate: exactly those owe its step. Like the Rust
    // input, this reader places nothing.
    if (lintsPath(path)) add(TIMING_LINT, path, ["test-timing"], { wide: false });

    // The crate graph.
    const roots = new Set(ownCrate ? [ownCrate, ...compileReaders] : compileReaders);
    const behavioralRoots = new Set(ownCrate ? [ownCrate, ...behavioralReaders] : behavioralReaders);
    gave += addCrateRules(path, added, roots, behavioralRoots);

    // The corpora, by membership and by their tsconfigs.
    // The interop projects whose build reads this path, when any does: what
    // it owes of `interop` (a change in one project builds that project).
    const readers = [...covering(observations.interopInputs(), path)];
    const projects = readers.length > 0 ? readers : null;
    const corpora = new Set(CORPORA.filter((c) => c.member.test(path)).map((c) => c.name));
    for (const c of covering(observations.corpusInputs(), path)) corpora.add(c);
    for (const name of corpora) {
      const c = CORPORA.find((x) => x.name === name);
      add(`an input to ${name}`, path, c.steps, { wide: c.wide }, projects);
      gave += c.steps.length;
    }

    // What the steps run.
    const declaredReaders = observations.rules(path, added).map(rule => rule.stepReaders?.(path)).filter(readers => readers !== undefined);
    const steps = declaredReaders.length
      ? [...new Set([...declaredReaders.flat(),...covering(metadataGraph.byteReaders,path)])]
      : [...covering(metadataGraph.reach, path)];
    if (steps.length) {
      // A step's own scripts owe that step, wide or not; the corpora it reads
      // are owed by their own rules, and a fixture's wide steps run in the
      // full run like any other change's.
      add("an input to what a gate step runs", path, steps, { wide: /^tooling\//.test(path) }, projects);
    }

    if (unplaced) full.push(`${path} (${unplaced})`);
    else if (gave === 0 && !settled && !observations.declared(path)) full.push(path);
  }

  if (full.length) {
    out.push({ name: "owes the full gate", full: true, fallback: true, paths: full, steps: [], arms: [
      { kind: "hygiene", asks: "what does this path reach", run: "a rule in tooling/gate/owed.mjs, so the next change to it owes what it reaches and not everything" },
    ] });
  }
  if (ordinary) out.push({ ...ALWAYS, paths: [] });
  return out;
}

/**
 * The rules that owe `step` for these changes by what reaches it: every rule
 * but the every-change policy. A rule owing the full gate counts, since it owes
 * every step. A stale installation catalog owes every Rust target whatever
 * changed, so it answers nothing about reach and is refused by name.
 * @param {readonly {path:string,added?:boolean,deleted?:boolean,sameMode?:boolean,least?:boolean}[]} changes
 * @param {string} step
 * With `target`, a Rust test target's root source, a rule that owes `tests`
 * counts only when it owes that target: the tests step runs only the targets
 * its rules name.
 * @param {import('./rust-selector-selection.ts').RustSelectorOptions} [options]
 * @param {string} [target]
 */
export function owingByReach(changes, step, options, target) {
  return targetsOwing(owingRulesByReach(changes, step, options), step, target);
}

/** The rules behind `owingByReach`, before a target narrows them: a caller
 * asking about many targets for one change selects once.
 * @param {readonly {path:string,added?:boolean,deleted?:boolean,sameMode?:boolean,least?:boolean}[]} changes
 * @param {string} step
 * @param {StepSelectorOptions} [options]
 * @param {SelectorObservations} [observations]
 * @returns {{name:string,full?:boolean,steps:readonly string[],rust?:string[]|"all"}[]} */
export function owingRulesByReach(changes, step, options, observations) {
  const rules = /** @type {{name:string,full?:boolean,steps:readonly string[],rust?:string[]|"all"}[]} */ (owed(changes, options, observations));
  return rules.filter(rule => rule.name !== ALWAYS.name && !rule.name.startsWith('installation inputs unknown') && (rule.full || rule.steps.includes(step)));
}

/** A batch of reach questions uses one graph, one set of committed project
 * matches and one rule answer per change set, even across several targets.
 * The caller may short-circuit dependent questions within the batch.
 * @template T
 * @param {StepSelectorOptions} options
 * @param {string} step
 * @param {(reach:(changes:Parameters<typeof owingRulesByReach>[0],target?:string)=>string[])=>T} decide
 * @param {SelectorObservations} [observations] */
export function withReachBatch(options,step,decide,observations=selectorObservations(options)) {
  /** @type {Map<string,ReturnType<typeof owingRulesByReach>>} */
  const selected=new Map();
  const answer=(/** @type {SelectorObservations} */ view)=>decide((changes,target)=>{
    const key=JSON.stringify(changes);
    let rules=selected.get(key);
    if(!rules){rules=owingRulesByReach(changes,step,options,view);selected.set(key,rules);}
    return targetsOwing(rules,step,target);
  });
  const base=options.projectBase??options.committedSource;
  return base
    ?withRemovedProjectMatches(base.tree,base.revision,removedProjects=>answer({...observations,removedProjects}))
    :answer(observations);
}

/** The names of `rules` that owe `target` of `step` (every one without a target).
 * @param {readonly {name:string,full?:boolean,rust?:string[]|"all"}[]} rules @param {string} step @param {string} [target] */
export function targetsOwing(rules, step, target) {
  return rules.filter(rule => rule.full || target === undefined || step !== "tests" || rule.rust === "all" || rule.rust === undefined || rule.rust.includes(target)).map(rule => rule.name);
}


/**
 * The gate steps a set of rules owes, deduplicated, `build` first and the
 * cheap always-owed ones next. A rule marked `full` owes every step.
 */
/**
 * The interop projects whose build reaches a backend: its build.sh or
 * nts.config.ts names it. A broad match on purpose -- a project the match
 * takes in needlessly costs a build, one it leaves out lands a change its
 * project never ran.
 */
export function interopBuiltWith(backend) {
  const words = { jvm: /jvm|android|\bdex\b|\bd8\b/i }[backend];
  if (!words) throw new Error(`interopBuiltWith: no match written for ${backend}`);
  return once(`interop-${backend}`, () => {
    const dir = join(selectorTree(), "tests/interop");
    return readdirSync(dir).filter((name) => {
      const read = (f) => (existsSync(join(dir, name, f)) ? readFileSync(join(dir, name, f), "utf8") : "");
      return existsSync(join(dir, name, "build.sh")) && words.test(read("build.sh") + read("nts.config.ts"));
    });
  });
}

/**
 * Which interop projects the rules owe: null when they owe no `interop`,
 * "all" when any rule owing it could not narrow it (or the full gate is
 * owed), else the projects named. all.sh's interop step reads the list from
 * NTS_INTEROP_PROJECTS and builds only those.
 */
export function interopOwed(rules) {
  if (!gateSteps(rules).includes("interop")) return null;
  if (rules.some((r) => r.full)) return "all";
  const owing = rules.filter((r) => r.steps.includes("interop"));
  if (owing.some((r) => r.interop === "all" || !r.interop)) return "all";
  return [...new Set(owing.flatMap((r) => r.interop))].sort();
}

/**
 * Which tooling test files the rules owe: null when they owe no `tooling`,
 * "all" when the full gate is owed or any rule owing it has a path no test
 * file reaches, else the files. The runner reads the list from
 * NTS_TOOLING_FILES and runs only those.
 * @param {readonly {steps:readonly string[],full?:boolean,tooling?:string[]|"all"}[]} rules
 * @returns {string[]|"all"|null}
 */
export function toolingOwed(rules) {
  if (!gateSteps(rules).includes("tooling")) return null;
  if (rules.some((r) => r.full)) return "all";
  const owing = rules.filter((r) => r.steps.includes("tooling"));
  if (owing.some((r) => r.tooling === "all" || !r.tooling)) return "all";
  return [...new Set(owing.flatMap((r) => /** @type {string[]} */ (r.tooling)))].sort();
}

/**
 * Which Rust test targets the rules owe, by root source: null when they owe no
 * `tests`, "all" when the full gate is owed or any rule owing it could not
 * attribute a path, else the targets. tests.mjs reads the list from
 * NTS_RUST_TARGETS and runs only those targets' test binaries.
 * @param {readonly {steps:readonly string[],full?:boolean,rust?:string[]|"all"}[]} rules
 * @returns {string[]|"all"|null}
 */
export function rustOwed(rules) {
  if (!gateSteps(rules).includes("tests")) return null;
  if (rules.some((r) => r.full)) return "all";
  const owing = rules.filter((r) => r.steps.includes("tests"));
  if (owing.some((r) => r.rust === "all" || !r.rust)) return "all";
  return [...new Set(owing.flatMap((r) => /** @type {string[]} */ (r.rust)))].sort();
}

/** A backend cannot run without this run's measured reference population. */
export function withTypeScriptOracles(steps) {
  const consumers=programOracleConsumers(STEPS);
  if(steps.some(step=>consumers.includes(step))&&!steps.includes('program-oracles')){
    steps=[...steps];steps.splice(steps.findIndex(step=>consumers.includes(step)),0,'program-oracles');
  }
  if(!steps.some(step=>["typescript-c","typescript-llvm","typescript-jvm"].includes(step))||steps.includes("typescript-oracles"))return steps;
  const result=[...steps];
  result.splice(result.findIndex(step=>["typescript-c","typescript-llvm","typescript-jvm"].includes(step)),0,"typescript-oracles");
  return result;
}

/** @param {readonly {steps:readonly string[],full?:boolean,wide?:boolean,precise?:boolean}[]} rules @returns {string[]} */
export function gateSteps(rules) {
  if (rules.length === 0) return [];
  if (rules.every(r => r.precise)) return withTypeScriptOracles([...new Set(rules.flatMap(r => r.steps))]);
  // A wide step is a landing's only where a rule that is its subject owes it.
  const kept = new Set(rules.filter((r) => r.wide).flatMap((r) => r.steps));
  const landing = (s) => !WIDE.has(s) || kept.has(s);
  if (rules.some((r) => r.full)) {
    const all = allSteps();
    // The full gate is every core step; a rule both full and wide (the runner,
    // the gate trees' inputs) owes every step there is.
    const every = rules.some((r) => r.full && r.wide);
    const lead = [...RUST_STEPS, ...ALWAYS.steps];
    return withTypeScriptOracles(["build", ...lead, ...all.filter((s) => s !== "build" && !lead.includes(s) && (every || landing(s)))]);
  }
  const owedSteps = new Set(rules.flatMap((r) => r.steps));
  // The Rust checks lead when owed: they hold the longest steps.
  const lead = [...["build", ...RUST_STEPS].filter(s => owedSteps.has(s)), ...ALWAYS.steps];
  const rest = rules.flatMap((r) => r.steps).filter((s) => !lead.includes(s) && landing(s));
  return withTypeScriptOracles([...lead, ...new Set(rest)]);
}

/** The direct gate run executes these steps without applying landing deferrals.
 * @param {readonly string[]} steps @param {readonly string[]|null} [toolingFiles] */
export function gateRunSteps(steps, toolingFiles = null) {
  const selected = new Set(steps);
  const compiler = STEPS.some(step => selected.has(step.name) && stepPrerequisites(step).includes("build"))
    || selected.has("tooling") && toolingNeedsCompiler(toolingFiles);
  return !selected.has("build") && compiler
    ? ["build", ...steps] : steps;
}

// **Seen to select before it is trusted**, on the three changes that motivated it.
/** @param {import('./rust-selector-selection.ts').RustSelectorOptions} [options] */
export function selfTest(options) {
  // The policy probes ask the graph the selection itself reads. Their region
  // paths are answered by rules that match paths: a declared graph has no
  // corpus Program reach, so no probe here may depend on one.
  const trust=selectorTrust(options);
  const checkedOwed=changes=>owed(changes,trust);
  const successorProblem = stepSuccessorProblem(STEP_SUCCESSORS, allSteps());
  if (successorProblem) return successorProblem;
  try {
    cargoCrates(selectorTree(), () => { throw Object.assign(new Error("Cargo control failure"), { stderr: "metadata control stderr" }); });
    return "a failed Cargo metadata command granted a crate graph";
  } catch (error) {
    if (!selectionInfrastructure(error) || !String(error).includes("cargo metadata --format-version 1 --offline") || !String(error).includes("metadata control stderr")) return "a Cargo metadata failure lost its infrastructure cause or stderr";
  }
  const names = (changes) => checkedOwed(changes).map((r) => r.name).join(", ");
  const example = names([{ path: "tests/programs/is-array-of-object/tsconfig.json", added: true }, { path: "tests/programs/is-array-of-object/src/main.ts", added: true }]);
  if (!example.includes("a new example") || example.includes("an example changed")) return `a new example: ${example}`;
  const blocked = names([{ path: "tooling/conformance/build-floor.sh", added: false }]);
  if (!blocked.includes("an instrument")) return `a change to build-floor.sh: ${blocked}`;
  const tool = names([{ path: "tooling/census/rows.ts", added: false }]);
  if (!tool.includes("an instrument")) return `a change to a TypeScript tool: ${tool}`;
  const blocker = checkedOwed([{ path: "tests/refusals/x/src/main.ts", added: true }]);
  if (blocker.some((r) => r.name === "an instrument")) return "a blockers fixture's source read as an instrument";
  if (!blocker.find((r) => r.name === "a blockers fixture")?.steps.includes("integrity")) return "a blockers fixture does not owe integrity";
  const backend = names([{ path: "compiler/codegen/c/src/emit.rs", added: false }]);
  if (!backend.includes("the C backend") || !backend.includes("every change")) return `a backend change: ${backend}`;
  const helper = names([{ path: "runtime/c/nts_runtime.h", added: false }]);
  if (!helper.includes("a runtime helper") || !helper.includes("the C runtime")) return `a runtime header change: ${helper}`;
  if (checkedOwed([]).length !== 0) return "an empty change owed something";
  const printed = checkedOwed([{ path: "tooling/cli/src/main.rs", added: false }]).find((r) => r.name === "the printed diagnostics");
  if (!printed?.steps.includes("test262-cases") || !printed.arms.some((a) => /git grep/.test(a.run))) return "a change to the driver's printing does not owe its readers";
  const lowered = checkedOwed([{ path: "compiler/core/src/hir/lower.rs", added: false }]).find((r) => r.name === "lowering");
  if (!["test262-cases", "test262-builtins-cases", "test262-rest-cases", "test262-jvm", "test262-llvm", "typescript-c", "typescript-llvm", "typescript-jvm"].every((st) => lowered.steps.includes(st))) return "a lowering change does not owe the recorded test262 sets on every backend";
  if (!lowered.steps.includes("benches")) return "a lowering change does not owe the benches corpus";
  // Its own steps first, then what the crates that link it add (the CLI, the
  // suite, the bench driver): a crate's own rule never stands in for theirs.
  const order = gateSteps(checkedOwed([{ path: "compiler/codegen/llvm/src/lib.rs", added: false }]));
  const graph=stepInputGraph(trust),forced=new Set();
  for(const row of graph.unavailableInputs.values())for(const step of row.steps)forced.add(step);
  const ordinaryOrder=order.filter(step=>!forced.has(step)||ALWAYS.steps.includes(step)||RUST_STEPS.includes(step));
  const expectedOrdinaryPrefix="build clippy tests rustfmt old-paths test-host tooling-types rust-runtime-structure program-oracles llvm llvm-rc assembles";
  const ordinaryPrefixLength=expectedOrdinaryPrefix.split(" ").length;
  if (ordinaryOrder.slice(0, ordinaryPrefixLength).join(" ") !== expectedOrdinaryPrefix || !order.includes("corpus") || order.includes("bench-agree")) return `the LLVM backend's steps: ${order.join(" ")}`;
  if(readDependencyCatalog(trust.dependencyCatalog??null,trust.committedSource?.tree??selectorTree()).state==='current'&&ordinaryOrder[ordinaryPrefixLength]!=='benches')
    return `the LLVM backend does not owe benches immediately after its ordinary prefix with a current catalog: ${order.join(" ")}`;
  // #546 adds production reach for benches and benchmark-identities, and
  // #1083 for native-counts, which uses the same benchmark case inputs.
  // The controller's count probe reaches services-smoke, and the test
  // imports reach tooling.
  const caseInputSteps = 'benches benchmark-identities native-counts services-smoke tooling';
  if(trust.dependencyCatalog===null)for(const project of ['benchmarks/cases/node-buffer-alloc-small/tsconfig.json','benchmarks/cases/node-buffer-string-small/tsconfig.json']){
    const inputs=[...graph.unavailableInputs.values()].filter(row=>row.kind==='installed-package-reach'&&row.reader==='tooling/bench/case-inputs.ts'
      &&row.context.entry==='<entry>'&&row.project===project&&row.reason==='installation catalog is missing');
    const steps=[...new Set(inputs.flatMap(row=>[...row.steps]))].sort();
    if(steps.join(' ')!==caseInputSteps)return `missing-catalog unavailable input ${project} read by tooling/bench/case-inputs.ts forces ${steps.join(' ')||'(nothing)'}; expected ${caseInputSteps}`;
  }
  // A step without its question could not say what it asks.
  for (const r of [...RULES, ALWAYS]) for (const st of r.steps) if (!ASKS[st]) return `rule "${r.name}" names gate step "${st}", which ASKS does not describe`;
  for (const st of ["build"]) if (!ASKS[st]) return `ASKS lacks "${st}"`;
  for (const st of allSteps()) if (!ASKS[st]) return `all.sh defines step "${st}", which ASKS does not describe`;
  const landingProblem = landingTableProblem(LANDING, allSteps());
  if (landingProblem) return landingProblem;
  const lowering = checkedOwed([{ path: "compiler/core/src/hir/lower.rs", added: false }]).find((r) => r.name === "lowering");
  const asked = new Set(lowering.arms.filter((a) => !a.if).map((a) => a.kind));
  if (!asked.has("answers") || !asked.has("whether")) return `a lowering change owes only ${[...asked].join(", ")}`;
  if (!lowering.arms.some((a) => /emitted-diff/.test(a.run))) return "a lowering change does not owe the emitted-C diff that tells neutral's two causes apart";
  return null;
}

/** Accepted-source trust is acquired through one owner for preflight and selection. */
function acceptedSourceTrust() { return rustSelectorTrust(selectorTree()); }

/** @template T @param {(trust:import('./rust-selector-selection.ts').RustSelectorOptions)=>T} operation */
function withAcceptedSource(operation) {
  const accepted=acceptedSourceTrust();
  return readsRustInputs(allSteps())
    ?withRustSelectorSource(selectorTree(),source=>operation({...accepted,committedSource:source}))
    :operation(accepted);
}
/** @param {StepSelectorOptions} trust */
function checkAcceptedSource(trust) {
  const broken=selfTest(trust);
  return broken;
}
/** The CLI and pooled entry run this same accepted-source self-test. */
export function acceptedSourceSelfTest() {
  return withAcceptedSource(checkAcceptedSource);
}

function main() {
  const argv = process.argv.slice(2);
  if (argv.includes("--full-census")) {
    const accepted=rustSelectorTrust(selectorTree());
    const inventory=inventoryPolicy("gate-inputs");
    const output=inventory?.emit || process.env.NTS_GATE_STEP==="gate-inputs" && process.env.NTS_GATE_RUN_DIR
      ? (/** @type {string} */ body)=>{
          emitInventory("gate-inputs",body);
          if(!inventory?.observe&&body!==readFileSync(join(selectorTree(),FULL_GATE_RECORD),"utf8"))
            console.log(improvedLine("full-gate inventory",FULL_GATE_RECORD,"accepted inventory","current census"));
        }
      : undefined;
    // The census asks every tracked path, the corpus region's included, so it
    // reads every corpus Program, checked.
    /** @param {import('./rust-selector-selection.ts').RustSelectorOptions} accepted */
    const collect=accepted=>{
      const trust={...accepted,corpusProjects:/** @type {const} */ ("checked")};
      const paths=trackedFiles();
      const census=collectFullGateCensus(paths,path=>{
        const rules=owed([{path,added:false}],trust);
        return {full:rules.some(rule=>rule.full),reasons:rules.filter(rule=>rule.full).map(rule=>rule.name),policyReasons:rules.filter(rule=>rule.full&&!rule.fallback).map(rule=>rule.name)};
      },inputDirectoryDeclarations(trust));
      const graph=stepInputGraph(trust);
      if(graph.unavailableInputs.size)census.unavailableInputs=inputMetadataDeclarations(trust).unavailableInputs;
      return census;
    };
    // Finish the source fence before the record owner changes a tracked input.
    const {census,problems}=runFullGateCensus(selectorTree(),()=>readsRustInputs(allSteps())
      ?withRustSelectorSource(selectorTree(),source=>collect(rustSelectorTrust(selectorTree(),{...accepted,committedSource:source})))
      :collect(accepted),{record:argv.includes("--record"),initialize:argv.includes("--initialize"),
        baseline:inventory?.baseline["gate-inputs"],observe:inventory?.observe,output});
    if(argv.includes("--json"))console.log(JSON.stringify({census,problems},null,2));
    else console.log(`gate input placement: ${census.full.length} of ${census.tracked} tracked files owe the full gate; ${census.unplaced.length} unplaced fallback, ${census.policy.length} full by policy; ${census.directories.length} directory declarations, ${census.conservative.length} paths under conservative dependencies`);
    if(problems.length){console.error(problems.join("\n"));process.exitCode=1;}
    return;
  }
  // The self-test and the requested change observe one committed Rust source.
  // Printing/running follows the fence and source cleanup, as for selection.
  const render=withAcceptedSource(accepted=>{
    // One graph for the self-test and the question: the changes decide how it
    // reads the corpus projects; the self-test alone reads them all.
    const changes = argv.includes("--self-test") ? [] : changedPaths(argv);
    const corpusProjects=argv.includes("--self-test")?/** @type {const} */ ("checked"):corpusMode(changes,accepted);
    const trust={...accepted,corpusProjects,...(corpusProjects==="declared"?{corpusChanges:changes.map(change=>change.path)}:{})};
    const broken=checkAcceptedSource(trust);
    if (broken) {
      console.log(`  NOT MEASURED: self-test failed -- ${broken}`);
      process.exitCode=2;return;
    }
    if (argv.includes("--self-test")) {
      console.log("  self-test: each change selects its arms; every gate step says what it asks; lowering owes answers, counts and the emitted-C diff; a .ts tool is an instrument and a blockers fixture owes integrity");
      return;
    }

    if (changes.length === 0) {
      console.log(`  no change in ${selectorTree()}: nothing owed`);
      return;
    }
    const rangeAt = argv.indexOf("--range");
    const selection = rangeAt < 0 ? null : selectRange(selectorTree(), argv[rangeAt + 1]);
    const currentRules=()=>{
      if(!changes.some(change=>change.deleted))return owed(changes,trust);
      const revision=execFileSync('git',gitArguments(['rev-parse','--verify','--end-of-options',`${changeBase(argv)}^{commit}`]),{cwd:selectorTree(),encoding:'utf8'}).trim();
      return withSelectorSources(selectorTree(),[revision],sources=>owed(changes,{...trust,projectBase:{tree:sources.prepare(0),revision}}));
    };
    const rules = selection ? [...new Map(selection.views.flatMap(v => v.rules).map(r => [JSON.stringify(r), r])).values()] : currentRules();
    const steps = selection ? selection.checks.steps === "all" ? selection.views[1].catalogue : selection.checks.steps : gateSteps(rules);
    const scopedTooling = selection ? selection.checks.tooling?.split("\n") : toolingOwed(rules);
    const toolingFiles = Array.isArray(scopedTooling) ? scopedTooling : null;
    const runSteps = gateRunSteps(steps, toolingFiles);
    const projects = selection ? selection.checks.interop?.split(/\s+/) ?? null : interopOwed(rules);
    return ()=>{
      const narrowed = Array.isArray(projects) ? ` NTS_INTEROP_PROJECTS="${projects.join(" ")}"` : "";
      const docCrates = selection ? selection.checks.doctests?.split(/\s+/) ?? [] : [...new Set(rules.flatMap(r => r.doctests ?? []))];
      const docEnv = docCrates.length ? ` NTS_DOCTEST_CRATES="${docCrates.join(" ")}"` : "";
      const toolingEnv = toolingFiles ? ` NTS_TOOLING_FILES='${toolingFiles.join("\n").replaceAll("'", "'\\''")}'` : "";
      // A bare all.sh is every step there is, which only the runner and the gate
      // trees' inputs owe; the full gate is every core step, so it is a list
      // (`WIDE` is what the full check adds after landing).
      const every = selection ? selection.checks.steps === "all" : rules.some((r) => r.full && r.wide);
      const gate = every
        ? "sh tooling/gate/all.sh   # the full gate"
        : `NTS_GATE_STEPS="${runSteps.join(" ")}"${narrowed}${docEnv}${toolingEnv} sh tooling/gate/all.sh${rules.some((r) => r.full) ? "   # every core step" : ""}`;
      const arm = (a) => `${a.if ? `if ${a.if}: ` : ""}${a.asks}\n        ${a.run}`;
      console.log(`  ${changes.length} path(s) changed in ${selectorTree()}`);
      if (selection) console.log(`  rules: union of base ${selection.base.slice(0,12)} and candidate ${selection.tip.slice(0,12)}`);
      if(selection?.candidateNewPaths?.paths.length)console.log(`  new paths: candidate reach with unchanged selector ${selection.candidateNewPaths.identity.slice(0,12)} (${selection.candidateNewPaths.paths.length} path(s))`);
      for (const r of rules) {
        console.log(`\n  ${r.name}${r.paths.length ? ` (${r.paths.slice(0, 3).join(", ")}${r.paths.length > 3 ? `, +${r.paths.length - 3}` : ""})` : ""}`);
        for (const a of r.arms) console.log(`    [ ] [${a.kind}] ${arm(a)}`);
        if (r.steps.length > 0) console.log(`    gate: ${r.steps.join(" ")}`);
      }
      console.log("\n  the gate steps owed, and what each asks:");
      for (const step of steps) console.log(`    ${step.padEnd(18)} [${(ASKS[step] ?? ["?"])[0]}] ${(ASKS[step] ?? ["", "(not described in ASKS)"])[1]}`);
      console.log(`  in one run:\n    ${gate}`);
      // Which questions the change owes, by kind: four instruments asking one
      // question is the failure this prints against.
      const kinds = new Map();
      for (const k of [...steps.map((st) => (ASKS[st] ?? ["?"])[0]), ...rules.flatMap((r) => r.arms.filter((a) => !a.if).map((a) => a.kind))]) kinds.set(k, (kinds.get(k) ?? 0) + 1);
      console.log(`\n  owed, by what they ask: ${[...kinds].map(([k, n]) => `${n} ${k}`).join(", ")}`);
      const compiler = rules.some((r) => ["lowering", "the C backend", "the LLVM backend", "the JVM backend", "the frontend or the snapshot schema", "the C runtime"].includes(r.name));
      if (compiler && !rules.some((r) => r.arms.some((a) => a.kind === "answers" && !a.if && /<before> <after>/.test(a.run)))) {
        console.log("  NOTE: nothing owed here compares what programs answer across the change; counts rise with unsoundness too");
      }
      if (argv.includes("--run")) {
        console.log(`\n  running them in ${selectorTree()}\n`);
        /** @type {NodeJS.ProcessEnv} */
        const env = { ...process.env, NTS_GATE_STEPS: runSteps.join(" ") };
        delete env.NTS_INTEROP_PROJECTS;
        delete env.NTS_DOCTEST_CRATES;
        delete env.NTS_TOOLING_FILES;
        delete env.NTS_TOOLING_DEFERRED;
        if (Array.isArray(projects)) env.NTS_INTEROP_PROJECTS = projects.join(" ");
        if (docCrates.length) env.NTS_DOCTEST_CRATES = docCrates.join(" ");
        if (toolingFiles) env.NTS_TOOLING_FILES = toolingFiles.join("\n");
        const run = spawnSync("sh", ["tooling/gate/all.sh"], { cwd: selectorTree(), stdio: "inherit", env });
        const left = rules.flatMap((r) => r.arms).length;
        console.log(`\n  gate steps: ${run.status === 0 ? "green" : `FAILED (exit ${run.status ?? run.signal})`}; ${left} arm(s) above are still yours`);
        process.exit(run.status === 0 ? 0 : 1);
      }
    };
  });
  render?.();
}

// Run as a command; imported (owed.test.mjs), it only exports.
if (IS_COMMAND) main();
