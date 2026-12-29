import {oracleCommandOptions} from '../gate/oracle-entry-options.ts';
import {withPreparedOracle} from '../gate/canonical-environment.ts';
import {oracleToolchainLocation,ownTemporary} from '../gate/host-environment.ts';
// Defects that neither `tests/programs/` nor `blockers/` can hold, each pinned to what
// it does today, re-measured against whatever compiler is current.
//
//   node tooling/conformance/outcomes-check.ts [name ...]
//   node tooling/conformance/outcomes-check.ts --record <name> [name ...]
//   NTS_BIN=<a pinned copy> node tooling/conformance/outcomes-check.ts
//   NTS_BIN=<main's pin> node tooling/conformance/outcomes-check.ts --record-pending
//
// **A record is a claim about main, so --record runs on main's binary**: built
// from a clean tree at a named commit, never a worktree carrying an unlanded
// change and never a shared tree with someone's edits in it. A pin gives
// stability, not provenance. Measure a change *against* the records from its
// own worktree; re-record only once the change is on main.
//
// **A fixture with no outcome.json yet is pending**: listed, not measured, and
// not a failure. The full check records it after landing with
// `--record-pending` (tooling/records/record-pending.ts), which from a clean
// pin measures every fixture, holds the recorded ones, and only when none
// needs a person writes the pending fixtures' records and those of the
// changes the ratchet accepts (FIXED, REFUSES NOW, LOUD NOW, REFUSES
// DIFFERENTLY). An outcome.json whose program is gone is STALE and fails: the
// change that deletes a fixture deletes its record.
//
// # Why a third fixture kind
//
// `tests/programs/` requires agreement with node, so a program that disagrees cannot
// be committed there without failing the gate for everyone. `blockers/` requires
// an `// expect:` line naming a refusal, so a program that refuses nothing has no
// line to write. In one night three lanes found nine defects that fit neither --
// a conditional calling the wrong function, invalid HIR twice, a cross-module
// `try` abort, lone surrogates, a closure capturing the wrong loop copy, two
// programs whose C does not compile, a runtime refusal that aborts -- and every
// one of them lived in a cache directory or a commit message. A report that is
// not run is a sentence, and sentences expire silently.
//
// # The fixture
//
//   tests/outcomes/<name>/
//     tsconfig.json   extends ../../../../tsconfig.fixtures.json
//     src/main.ts     the program; `// run: build` (default) or `// run: check`,
//                     and with `check`, optionally `// backend: jvm` (`llvm`)
//                     `// provider: rc` selects reference counting, and
//                     `// sanitizer: address` enables Clang ASan with no
//                     virtual-address cap: in build mode with
//                     detect_stack_use_after_return, in check mode (C only) as
//                     `NTS_SANITIZE=address`, a report stopping it by kind.
//                     `// sanitizer: function` checks C function type compatibility
//                     in build mode; only its stable defect kind is recorded.
//     outcome.json    what it did, written by --record, compared by default
//
// **`// backend:` is for a defect only one backend has.** `build` is `emit-c`
// by construction, and `check` ran whatever `NTS_BACKEND` the caller's shell
// happened to export -- so a JVM-only wrong answer (a `string[]` cast to
// `unknown[]` passes the JVM's `checkcast`, where C stops by name) had no
// fixture that could hold it. The line sets `NTS_BACKEND` for that fixture,
// and its absence now *unsets* it, so every other `check` record is measured
// on the default backend whatever the shell exports.
//
// # How a case is run -- recorded, because the two disagree about "declined"
//
//   build  `emit-c --main`, link, execute; the same text under node. The
//          program reports by calling `observe(label, String(value))` and then
//          `done()`, from `outcomes-harness.ts`, prepended to both runs: a
//          compiled program has nothing to print with, so the observations leave
//          as the message of an uncaught `Observed`, and node's preload prints
//          it in nts's own shape. A wrong answer is then two strings.
//
//          **Observations are reported only by `done()`.** `observe` collects;
//          nothing leaves until `done()` throws. So a program that aborts part
//          way reports *no* arm -- the controls observed before the abort
//          included -- and its record is the abort itself, so no control can
//          show the abort was specific to the defect arm. An aborting shape
//          therefore gets a fixture of its own rather than an arm in another,
//          where it would erase every arm beside it (a-repeat-too-long-aborts-
//          instead-of-throwing is its own record for that reason). Arms that
//          each produce a value can share one program, which is what lets one
//          run answer several hypotheses at once.
//   check  `nts check`, which differentially tests exported functions with
//          scalar arguments against node. Its summary and disagreement lines
//          are the record. **Its "declined" is not "agreed"**: an uncaught throw
//          lands there, and a probe of the callback-throw escape printed "17
//          cases declined ... agreed on every case" while the program aborted.
//          So a declined line is part of the record, never filtered.
//
// # Six categories, each one a way a defect has hidden before
//
//   wrong-answer    ran to the end and answered differently from node
//   invalid-hir     the verifier refused to emit; `emit-c` writes nothing, so
//                   anything reading output files scores it as "no refusals".
//                   Decided by the verifier's own line, never by the missing
//                   file: "wrote nothing" is also what a run that never
//                   happened looks like. One operator can move a program
//                   between this and `refused` -- a generic copy's `typeof v
//                   === "number"` arm was invalid HIR until c4f08a907, while
//                   `!== "string"` then `.length` refuses by name -- so a
//                   refusing variant is not evidence the family is handled
//   uncompilable-c  `emit-c` exited 0 and `cc` rejected what it wrote
//   compiler-crash  the compiler itself stopped: a panic, a stack overflow, an
//                   allocation it could not make, a signal. The record is the
//                   line that names the stop (`compilerStop`), never a refusal
//                   printed before it or the panic's location, which moves
//                   with any edit. This read NOT MEASURED until 2026-11-06, so
//                   no compiler crash could be pinned as a fixture
//   aborted         the program died without an uncaught throw -- a signal, a
//                   runtime refusal (`nts: refused: index 1 is outside [0, 1)`)
//   refused         a compile-time refusal: `blockers/` holds these, so a case
//                   that starts refusing is handed back, with its expect line.
//                   Under `build` the record also has `ran`: what the artefact
//                   did anyway. `emit-c` can exit 0 past a refusal, and an app
//                   whose top level called the refused function runs without
//                   that statement -- a silently different program, which a
//                   record that stopped at the refusal could not see
//   agrees          nts and node say the same: a regression guard
//
// # Verdicts, in the test262 step's vocabulary
//
// The categories are ordered agrees > refused > loud defect (invalid-hir,
// uncompilable-c, compiler-crash, aborted) > wrong-answer, the shared ratchet's
// order (outcome-transition.ts): a wrong answer is the worst because nothing
// reports it. Up the order is progress, down it a regression.
//
//   holds / reproduces   the record still describes the case
//   FIXED                it agrees with node now -- loud, because the fixture
//                        should move to `tests/programs/` or be re-recorded as a guard
//   REFUSES NOW          a defect refuses now: hand it to `blockers/` with the
//                        printed expect line
//   LOUD NOW             a wrong answer stops loudly now: an abort, a crash,
//                        invalid HIR or C that does not compile
//   REFUSES DIFFERENTLY  refused as before, for other reasons, or with its
//                        artefact running differently: a refusal is safe
//                        whatever its reasons, and lifting one exposes the next
//   REGRESSED            a guard that agreed stopped agreeing, or the case moved
//                        down the order: a refusal to a defect, a loud defect
//                        to a wrong answer
//   CHANGED              a defect still as loud or as silent, differently -- a
//                        person decides which way
//   ORACLE CHANGED       node's own answer moved; the record is stale, not nts
//   NOT MEASURED         the harness could not produce a verdict; never a pass
//
// **FIXED, REFUSES NOW, LOUD NOW and REFUSES DIFFERENTLY print and pass; the
// rest fail.** `tooling/gate/example-refusals` says why in its header -- "a
// gate that goes red when you fix something teaches people to stop fixing
// things" -- and `blockers-check` keeps the same rule, so three harnesses give
// one answer to "what happens when someone fixes this". The cost is the one
// that header also names: a stale record can let a regression back in
// unnoticed. So their count is in the summary line, `N fixed, M refusing now,
// K loud now, J refusing differently -- record pending`, where a run cannot be
// scrolled past it; `array-from-unsupported` sat stale for twelve days in a
// harness whose summary did not say so.
//
// **REGRESSED is written and has never been seen to fire.** Every other verdict
// was driven with a sabotaged record before this landed; REGRESSED needs nts to
// *disagree* with node on a program it agreed on, and that cannot be produced
// on demand from here. The first real one is its proof -- or its bug.

import { spawnSync } from "node:child_process";

import {prepareOracle} from "../differential/oracle-emit.ts";
import {oracleRecipeIdentity} from "../differential/oracle-runtime.ts";
import {removeOracleSnapshot} from "../differential/oracle-snapshot.ts";
import {CaseBudgetError,ToolingInstrumentError} from "../gate/step-result.ts";
import {CommandNotMeasuredError} from "../gate/active-process.ts";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {runConsumer as supervisedCheck} from "../differential/check-command.ts";
import {checkOutcome,validateStoredCheckOutcome} from "../differential/check-report.ts";

import { capped, linkCommand, withCachedObjects } from "../census/attempt262.ts";
import { compileSync, compileActive, serialRun, closeMemoryRun } from "../census/worker-memory.ts";
import { OUTCOMES as FIXTURES, OUTCOME_ORACLE_PRELOADS, outcomeSourceAssets, materialise as materialiseIn, nativeOutput, outcomeFixtures, runMode } from "./outcomes-project.ts";
import { acceptedChange } from "./outcome-transition.ts";
import { compilerExternalStop, compilerStop, compilerStopped } from "./compile-diagnostics.ts";
import { completedOutcome, judge, outcomeInventory, outcomeRecord, RECORD } from "./outcomes-verdict.ts";
import { provenanceOf } from "./pin.ts";
import { acceptedLine, pendingLine } from "../records/pending.ts";
import { beforeTerminalDiagnostic, nativeDecline, outputPrefixes } from "./output-prefix.ts";
import { exitCommand, isCommandExit, runAsCommand } from "../differential/command-entry/main.ts";
import {ownCensusScratch} from '../census/census-scratch.ts';
import {openProgramOracleResults} from '../differential/oracle-results.ts';
import {OUTCOME_CONTROLS,OUTCOME_REFUSAL_CONTROL} from '../differential/program-oracles.ts';
import {observeOutcomeNode} from './outcomes-oracle.ts';
import {assignOwnedValues} from "../gate/environment-values.ts";
import {publishRun,recordRunError,runEvidence} from "./terminal-verdict.ts";

/**
 * The root a refused program's record names: the one its **own** first cut
 * rests on, when it has cuts, else the first root printed. A fixture that
 * imports runtime code prints that code's refusals first -- an-init-hook-of-
 * one-parameter's record named `captureStackTrace`, in `internal/errors.ts`,
 * while what emptied the program was `AsyncHook#enable`'s refusal cutting its
 * three `createHook(...).enable()` statements. A cut names the function it
 * calls; that function's cascade line carries the root's text inline
 * ("`X` cannot be compiled because it calls `Y`, and <root>").
 */
export function rootOfTheProgram(said, roots, main) {
  const lines = said.split("\n").map((l) => l.trim());
  const reasons = new Map();
  for (const l of lines) {
    const m = /NTS1003 `([^`]+)` cannot be compiled because it calls `[^`]+`, and (.*?)(?: is not supported by this lowering yet)?$/.exec(l);
    if (m && !reasons.has(m[1])) reasons.set(m[1], m[2]);
  }
  for (const l of lines) {
    if (!l.startsWith(`${main}:`)) continue;
    const cut = /NTS1003 (?:this module-scope statement was dropped|the initializer of `[^`]+` was not compiled) because it calls `([^`]+)`/.exec(l);
    const reason = cut && reasons.get(cut[1]);
    const root = reason && roots.find((r) => r.raw === reason);
    if (root) return root;
  }
  return roots[0];
}

const evidence=runEvidence();
function finishOutcomes(cause?:unknown):never {
  const terminal=publishRun(evidence,process.env,cause);
  if(terminal.reason)console.log(terminal.reason);
  exitCommand(terminal.status);
}

runAsCommand(import.meta.url, async()=> {
try {
const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "../..");
const NTS = process.env.NTS_BIN ?? join(ROOT, "target/release/nts");
const CC = process.env.CC ?? "cc";
const {path:SCRATCH,cleanup:_cleanupScratch}=ownCensusScratch(closeMemoryRun);
const TOOLS = {
  nts: NTS,
  cc: CC,
  memoryCapKb: Number(process.env.NTS_CENSUS_MEMORY_CAP_KB ?? 6_000_000),
  objectCache: process.env.NTS_CENSUS_OBJECT_CACHE ?? join(homedir(), ".cache/nts/c-objects"),
};

const argv = process.argv.slice(2);
const recording = argv.includes("--record");
// The full check's writer: every fixture, recording the pending and improved ones.
const recordingPending = argv.includes("--record-pending");
const named = argv.filter((a) => !a.startsWith("--"));

if (!existsSync(NTS)) {
  throw new ToolingInstrumentError("tooling-setup",`no compiler at ${NTS}; set NTS_BIN`);
}
if (recordingPending) {
  const pin = provenanceOf(NTS);
  if (recording || named.length > 0 || !pin?.clean || pin.applied) {
    throw new ToolingInstrumentError("tooling-setup",`--record-pending writes claims about main: it takes no names, and ${NTS} must be a clean, unpatched pin of main (node tooling/conformance/pin.ts <rev>)`);
  }
}
await serialRun(TOOLS);
await withPreparedOracle(()=>{}, {entry:import.meta.url,ambient:true,owned:oracleCommandOptions(process.env,{CC:'text',NTS_BIN:'text',NTS_CENSUS_MEMORY_CAP_KB:'nonnegative',NTS_CENSUS_OBJECT_CACHE:'text',NTS_PROGRAM_ORACLE:'text'})});
const FINGERPRINT = createHash("sha256").update(readFileSync(NTS)).digest("hex").slice(0, 16);
mkdirSync(SCRATCH, { recursive: true });
ownTemporary(SCRATCH);


// --- one project in a scratch directory --------------------------------------

/** A fixture as a project under this run's scratch: see outcomes-project.ts. */
const reference=process.env.NTS_PROGRAM_ORACLE?openProgramOracleResults(JSON.parse(process.env.NTS_PROGRAM_ORACLE),oracleRecipeIdentity()):undefined;
const materialise = (name, sources, mode) => {
  if(reference){
    const project=reference.project('tests/outcomes/'+name);
    mkdirSync(nativeOutput(SCRATCH,dirname(project)),{recursive:true});
    return dirname(project);
  }
  removeOracleSnapshot(join(SCRATCH,name));
  const dir=materialiseIn(SCRATCH,name,sources,mode);
  mkdirSync(nativeOutput(SCRATCH,dir),{recursive:true});
  return dir;
};

const env = () => ({
  ...process.env,
  NTS_CHECKERS: "1",
});
const CASCADE = new Set(["NTS1003", "NTS1005"]);
const rootLine = (d) => `${d.code} ${d.raw}`;

/** Everything the build run observed, reduced to one category and one detail. */
async function runBuild(dir, options = { rc: false, address: false }) {
  const out = nativeOutput(SCRATCH, dir);
  const emit = compileSync(TOOLS, NTS, ["emit-c", join(dir, "tsconfig.json"), "--out", out, "--main", ...(options.rc ? ["--rc"] : [])], {
    encoding: "utf8",
    timeout: 180_000,
    maxBuffer: 64 * 1024 * 1024,
    env: env(),
  });
  if (emit.memoryKilled) return { category: "not-measured", nts: "the resident memory cap" };
  const said = `${emit.stdout ?? ""}${emit.stderr ?? ""}`;
  // A spawn failure and this harness's own timeout kill measure nothing; any
  // other stop is the compiler's, and the defect the fixture pins.
  if (emit.error || emit.signal === "SIGTERM") return { category: "not-measured", nts: `emit-c ${emit.signal ?? emit.error?.message}` };
  if (compilerExternalStop(emit.status, emit.signal)) return { category: "not-measured", nts: `emit-c ${compilerStop(said, emit.status, emit.signal)}` };
  if (compilerStopped(emit.status, emit.signal)) return { category: "compiler-crash", nts: compilerStop(said, emit.status, emit.signal) };
  const invalid = /^invalid HIR: (.*)$/m.exec(said);
  if (invalid) return { category: "invalid-hir", nts: `invalid HIR: ${invalid[1].trim()}` };
  const roots = rawRoots(said);
  if (roots.length > 0) {
    // **A refusal does not always stop the program.** `emit-c` exits 0 with a
    // refusal printed, and an app whose top level called the refused function
    // runs without that statement (`excise_from_initializer`). React's refused
    // `main` "printed nothing", exit 0. So a refused record also says what the
    // artefact did, and a program that runs past its refusal is compared
    // rather than filed.
    const ran = emit.status === 0 ? await buildAndRun(emit, out, options) : { category: "no artefact", nts: `emit-c exited ${emit.status}` };
    return { category: "refused", nts: rootLine(rootOfTheProgram(said, roots, join(dir, "src/main.ts"))), roots: roots.map(rootLine), ran: ran.category === "completed" || ran.category === "aborted" ? ran.nts : ran.category === "not-measured" ? null : `${ran.category}: ${ran.nts}`,
      printed: ran.printed, nativeDecline: ran.nativeDecline };
  }
  if (emit.status !== 0) return { category: "not-measured", nts: `emit-c exited ${emit.status}: ${said.trim().split("\n")[0]}` };
  return buildAndRun(emit, out, options);
}

/** Link what `emit-c` wrote into `out` and run it: completed, aborted or uncompilable-c. */
async function buildAndRun(emit, out, options) {
  const printed = linkCommand(emit.stdout ?? "");
  if (!printed) return { category: "not-measured", nts: "no link command in the emit output" };
  const tools = options.address || options.function ? { ...TOOLS, cc: "clang" } : TOOLS;
  // These flags enter the runtime-object cache key as well as the program
  // build: an unsanitized cached runtime cannot stand in for the ASan arm.
  const flags = options.address
    ? [...printed.filter((arg) => !/^-O/.test(arg)), "-O1", "-g", "-fsanitize=address", "-fno-inline", "-fno-omit-frame-pointer"]
    : options.function
      ? [...printed.filter((arg) => !/^-O/.test(arg)), "-O1", "-g", "-fsanitize=function", "-fno-sanitize-recover=function", "-fno-inline"]
      : printed;
  let args;
  try {
    ({ args } = await withCachedObjects(flags, out, tools));
  } catch (error) {
    if (error instanceof CommandNotMeasuredError || error instanceof ToolingInstrumentError) throw error;
    if (error.timeout) throw new CaseBudgetError(error.timeout);
    return { category: "uncompilable-c", nts: firstCError(`${error.stdout ?? ""}${error.stderr ?? ""}`) };
  }
  const link = spawnSync(tools.cc, args, { cwd: out, encoding: "utf8", timeout: 180_000 });
  if (link.signal) return { category: "not-measured", nts: `cc ${link.signal}` };
  if (link.status !== 0) return { category: "uncompilable-c", nts: firstCError(`${link.stdout}${link.stderr}`) };

  // ASan reserves a large shadow address space. The normal cap is retained
  // for emit-c; only the sanitized executable runs without that address cap.
  const runTools = options.address ? { ...tools, memoryCapKb: 0 } : tools;
  // `symbolize=0`: a verdict reads only ASan's `ERROR: AddressSanitizer: <kind>`
  // line, which comes before any frame, and symbolizing the frames spawns
  // llvm-symbolizer to load debug information -- under a gate's load the
  // self-check's deliberate fault took the run past its 30 s and the step read
  // NOT MEASURED ("the program timed out", 2026-10-16).
  const runEnv = options.address
    ? { ...env(), ASAN_OPTIONS: "detect_stack_use_after_return=1:detect_leaks=0:symbolize=0" }
    : env();
  const ran = spawnSync("sh", capped(runTools, join(out, "program"), []), { encoding: "utf8", timeout: 30_000, env: runEnv });
  if (ran.error?.code === "ETIMEDOUT" || ran.signal === "SIGTERM") return { category: "not-measured", nts: "the program timed out" };
  const addressError = /ERROR: AddressSanitizer: ([a-z-]+)/.exec(ran.stderr ?? "");
  if (options.address && addressError) return { category: "aborted", nts: `AddressSanitizer: ${addressError[1]}` };
  if (options.function && /runtime error: call to function .* through pointer to incorrect function type /.test(ran.stderr ?? "")) {
    return { category: "aborted", nts: "FunctionSanitizer: incorrect-function-type" };
  }
  const last = (ran.stderr ?? "").split("\n").filter((l) => l.startsWith("nts: "));
  const uncaught = last.find((l) => l.startsWith("nts: uncaught "));
  if (ran.signal || (ran.status !== 0 && !uncaught)) {
    return { category: "aborted", nts: `${ran.signal ?? `exit ${ran.status}`}${last[0] ? `; ${last[0]}` : ""}`,
      printed: { stdout: ran.stdout ?? "", stderr: beforeTerminalDiagnostic(ran.stderr ?? "", "decline") },
      nativeDecline: nativeDecline(ran.stderr ?? "") };
  }
  return { category: "completed", nts: `exit ${ran.status}${uncaught ? `; ${uncaught}` : ""}` };
}

/**
 * NTS and TS roots with their message as printed -- verbatim, because a hand-back needs the expect line.
 *
 * A call to an interface no class implements is refused as a cascade with no
 * root before it: the missing body is the reason. It is the root of a program
 * that has no other, or the refusal would read as a program that ran.
 */
function rawRoots(said) {
  const raw = [];
  const bodiless = [];
  for (const line of said.split("\n")) {
    const m = /^.*?:\d+:\d+:\s+(NTS\d{4})\s+(.*)$/.exec(line.trim()) ?? /^(?:\S+ )?(TS\d{4,5})\s+(.*)$/.exec(line.trim());
    if (!m) continue;
    const root = { code: m[1], raw: m[2].replace(/ is not supported by this lowering yet$/, "") };
    if (!CASCADE.has(m[1])) raw.push(root);
    else if (root.raw.includes("no class in this program implements it")) bodiless.push(root);
  }
  return raw.length > 0 ? raw : bodiless;
}

/**
 * `program.c:147:5: error: '__nts_v1' undeclared` -> `error: '__nts_vN'
 * undeclared`, and `'NtsObj_Iterable_15_'` -> `'NtsObj_Iterable_N_'`: a local's
 * number and a generated layout's are both where codegen reached, which any
 * unrelated type or statement moves. Every generated name lives in the
 * reserved `__nts_` namespace, so its digits are positions, never source.
 */
function firstCError(text) {
  const line = text.split("\n").find((l) => /\berror\b/.test(l)) ?? text.trim().split("\n")[0] ?? "";
  return line
    .replace(/^\S*?:\d+:\d+:\s*/, "")
    .replace(/\b__nts_\w+/g, (name) => name.replace(/\d+/g, "N"))
    .replace(/\bv\d+\b/g, "vN")
    .replace(/\b(NtsObj_[A-Za-z]\w*?)\d+(_?)(?![\w])/g, "$1N$2")
    .replace(/[‘’]/g, "'")
    .trim();
}

/** node on the same text: its exit and its uncaught line, in nts's shape. */
async function runNodeObservation(dir) {
  if(reference){
    const value=reference.forProject(join(dir,'tsconfig.json'));
    if(value.kind!=='observation')throw new ToolingInstrumentError('tooling-setup','outcome has no completed Node observation: '+dir);
    return value.observation;
  }
  const entry=join(dir,'src/main.ts'),owner=await prepareOracle({toolchain:oracleToolchainLocation(),entry,directory:join(dir,'oracle-emit'),
    preloads:[...OUTCOME_ORACLE_PRELOADS],sourceAssets:outcomeSourceAssets()});
  try{return observeOutcomeNode(owner,entry,dir);}finally{removeOracleSnapshot(dirname(owner.manifest));}
}

async function runNode(dir) { return (await runNodeObservation(dir)).result; }

/**
 * The backend a `check` fixture's text names with `// backend: <name>` on a
 * line of its own, or null. Only the name: the prose a fixture writes about a
 * backend ("// backend: Wasm stores a bigint as one v128 ...") selects none.
 */
const backendIn = (text) => /^\/\/\s*backend:\s*(jvm|llvm)\s*$/m.exec(text)?.[1] ?? null;
/** The backend a `check` fixture names, from its `src/main.ts`. */
const backendOf = (name) => backendIn(readFileSync(join(FIXTURES, name, "src/main.ts"), "utf8"));

/** `nts check`: the lines that decide, verbatim, declined ones included. */
async function runCheck(dir, backend, options) {
  const { NTS_BACKEND: _ambient, NTS_RC: _rc, NTS_SANITIZE: _sanitize, ...rest } = env();
  if (options.rc) rest.NTS_RC = "1";
  // The check builds its program under AddressSanitizer and runs it without an
  // address-space cap, which the sanitizer's shadow memory cannot start under
  // (`address_sanitized` in tooling/differential). A cap on `nts` would be
  // inherited by that program, so `nts` has no address-space cap, as build mode runs
  // its sanitized executable.
  if (options.address) rest.NTS_SANITIZE = "address";
  const tools = options.address ? { ...TOOLS, memoryCapKb: 0 } : TOOLS;
  const commandEnv=backend===null?rest:{...rest,NTS_BACKEND:backend};
  assignOwnedValues(commandEnv,{NTS_GATE_STEP_RESULT:undefined});
  const {format, result, incomplete, stopped} = await supervisedCheck(NTS, dir, "program", {
    env: commandEnv,
    run: (command, args, activity) => compileActive(tools, command, args, activity),
  });
  if(incomplete)throw incomplete;
  return {...checkOutcome(format, result.status, result.stdout, result.stderr),stopped};
}

function fixtureOptions(source) {
  const sanitizers = new Set([...source.matchAll(/^\/\/\s*sanitizer:\s*(address|function)\s*$/gm)].map((match) => match[1]));
  return {
    rc: /^\/\/\s*provider:\s*rc\s*$/m.test(source),
    address: sanitizers.size === 1 && sanitizers.has("address"),
    function: sanitizers.size === 1 && sanitizers.has("function"),
    sanitizerConflict: sanitizers.size > 1,
  };
}

function memoryOptions(name) {
  return fixtureOptions(readFileSync(join(FIXTURES, name, "src/main.ts"), "utf8"));
}

function sanitizerHold(mode, options) {
  if (options.sanitizerConflict) return { run: mode, category: "not-measured", nts: "conflicting fixture sanitizer directives", node: null };
  if (mode === "check" && options.function) return { run: mode, category: "not-measured", nts: "the fixture-local function sanitizer uses build mode", node: null };
  return null;
}

async function measure(name) {
  const mode = runMode(name);
  const options = memoryOptions(name);
  // A check reaches what build mode cannot -- a raising copy, which only a
  // caller of the exported function exercises -- so it takes the sanitizer
  // too; on the C backend, where the check links a native program.
  if (mode === "check" && options.address && backendOf(name) !== null) return { run: mode, category: "not-measured", nts: "the address sanitizer checks the C backend only", node: null };
  const sanitizerProblem = sanitizerHold(mode, options);
  if (sanitizerProblem) return sanitizerProblem;
  const dir = materialise(name, join(FIXTURES, name, "src"), mode);
  if (mode === "check") return { run: "check", ...await runCheck(dir, backendOf(name), options), node: null };
  const nts = await runBuild(dir, options);
  if ("ran" in nts && nts.ran === null) return { run: "build", category: "not-measured", nts: "a refused program's artefact could not be run to the end", node: null };
  if (nts.nativeDecline) {
    const node = await runNodeObservation(dir);
    if (!node.complete) return { run: "build", category: "not-measured", nts: `output oracle did not complete: ${node.result}`, node: null };
    if (!outputPrefixes(nts.printed, node.printed)) return { run: "build", category: "wrong-answer",
      nts: `${nts.nts}; output ${JSON.stringify(nts.printed)}`, node: `${node.result}; output ${JSON.stringify(node.printed)}` };
    return { run: "build", ...nts, node: node.result };
  }
  if (nts.category !== "completed") return { run: "build", ...nts, node: nts.category === "not-measured" ? null : await runNode(dir) };
  const node = await runNode(dir);
  return completedOutcome(nts.nts,node);
}

// --- self-checks, before any fixture counts ----------------------------------
//
// Each through `measure`'s own path. An agreeing program must come back
// `agrees`; the same program with node told a different story must not; a
// refused construct must come back `refused`, not "completed".

function selfCheckMeasurement<T extends {category:string;nts:string}>(result:T):T {
  if(result.category==="not-measured")throw new ToolingInstrumentError("tooling-setup",result.nts);
  return result;
}

async function selfCheck() {
  // `// backend:` names a backend on a line of its own and selects it; prose
  // about one selects nothing.
  for (const [text, want] of [
    ["// run: check\n// backend: llvm\n", "llvm"],
    ["// run: check\n// backend: jvm\n", "jvm"],
    ["// backend: Wasm stores a bigint as one v128 and refuses there.\n", null],
    ["// run: check\n", null],
  ]) {
    if (backendIn(text) !== want) return `\`// backend:\` in ${JSON.stringify(text)} read as ${backendIn(text)}, not ${want}`;
  }
  for (const tag of ["address", "function"]) {
    const options = fixtureOptions(`// sanitizer: ${tag}\n`);
    if (!options[tag] || options.sanitizerConflict || sanitizerHold("build", options)) return `single sanitizer ${tag} was not selected`;
  }
  const combined = fixtureOptions("// sanitizer: address\n// sanitizer: function\n");
  if (combined.address || combined.function || sanitizerHold("build", combined)?.category !== "not-measured") return "conflicting sanitizers were allowed to measure";
  const dir = join(SCRATCH, "self");
  const probe = async (text, compilerOptions?) => {
    if(reference){
      const control=OUTCOME_CONTROLS.find(control=>control.text===text&&JSON.stringify('options' in control?control.options:undefined)===JSON.stringify(compilerOptions));
      if(!control)throw Error('outcome self-check has no producer control');
      const d=dirname(reference.project('outcome-control/'+control.name));
      mkdirSync(nativeOutput(SCRATCH,d),{recursive:true});
      const nts=selfCheckMeasurement(await runBuild(d));
      return {nts,node:await runNode(d)};
    }
    removeOracleSnapshot(dir);
    mkdirSync(join(dir, "src"), { recursive: true });
    writeFileSync(join(dir, "src/main.ts"), text);
    if (compilerOptions) writeFileSync(join(dir, "tsconfig.json"), JSON.stringify({ compilerOptions }));
    const d = materialise("self-run", join(dir, "src"), "build");
    const nts = selfCheckMeasurement(await runBuild(d));
    return { nts, node: await runNode(d) };
  };
  // Exercise ASan's actual compile/cache/run path independently of the
  // compiler defect. Fixing escape analysis must not invalidate this oracle.
  if (measured.some((name) => memoryOptions(name).address)) {
    const out = join(SCRATCH, "self-asan");
    mkdirSync(out, { recursive: true });
    const asan = (source) => {
      writeFileSync(join(out, "program.c"), source);
      return buildAndRun({ stdout: "cc -std=c11 program.c -o program\n" }, out, { rc: false, address: true });
    };
    const safe = selfCheckMeasurement(await asan("int main(void) { return 0; }\n"));
    if (safe.category !== "completed" || safe.nts !== "exit 0") return `ASan control: ${JSON.stringify(safe)}`;
    const fault = selfCheckMeasurement(await asan("__attribute__((noinline)) static volatile int *returned(void) { volatile int value = 7; return &value; }\nint main(void) { return *returned(); }\n"));
    if (fault.category !== "aborted" || fault.nts !== "AddressSanitizer: stack-use-after-return") return `ASan fault: ${JSON.stringify(fault)}`;
  }
  if (measured.some((name) => memoryOptions(name).function)) {
    const out = join(SCRATCH, "self-function");
    mkdirSync(out, { recursive: true });
    const instrument = (source) => {
      writeFileSync(join(out, "program.c"), source);
      return buildAndRun({ stdout: "cc -std=c11 program.c -o program\n" }, out, { rc: false, address: false, function: true });
    };
    const safe = selfCheckMeasurement(await instrument("static int answer(void *p) { (void)p; return 7; }\nint main(void) { int (*volatile call)(void *) = answer; return call(0) == 7 ? 0 : 1; }\n"));
    if (safe.category !== "completed" || safe.nts !== "exit 0") return `function sanitizer control: ${JSON.stringify(safe)}`;
    const fault = selfCheckMeasurement(await instrument("static int answer(int *p) { (void)p; return 7; }\nint main(void) { int (*volatile call)(void *) = (int (*)(void *))answer; return call(0) == 7 ? 0 : 1; }\n"));
    if (fault.category !== "aborted" || fault.nts !== "FunctionSanitizer: incorrect-function-type") return `function sanitizer fault: ${JSON.stringify(fault)}`;
  }
  const control = await probe('observe("sum", String(1 + 2));\ndone();\n');
  if (control.nts.category !== "completed" || control.nts.nts !== control.node || !/Observed: sum=3;/.test(control.node)) {
    return `control: nts said ${JSON.stringify(control.nts)}, node said ${control.node}`;
  }
  const refused = await probe(OUTCOME_REFUSAL_CONTROL);
  if (refused.nts.category !== "refused") return `refusal arm came back ${refused.nts.category}: ${refused.nts.nts}`;
  // The refused call sits at the top level, so the artefact runs without it:
  // the harness must say so rather than stop at the refusal.
  const ran = "ran" in refused.nts ? refused.nts.ran : undefined;
  if (typeof ran !== "string" || !/^exit /.test(ran)) return `refusal arm's artefact was not run: ran=${ran}`;
  // A fixture's own compilerOptions reach the compiler: one read past the end,
  // with and without `noUncheckedIndexedAccess`. With it the read answers
  // `undefined`, as node does; without it the read is typed `number`, and the
  // compiled program cannot answer `undefined` there. When the copy dropped
  // the fixture's options, a defect that needs one was recorded as agreeing.
  const pastTheEnd = 'const xs = [1, 2];\nobserve("past the end", String(xs["ab".length]));\ndone();\n';
  const unchecked = await probe(pastTheEnd, { noUncheckedIndexedAccess: true });
  if (unchecked.nts.category !== "completed" || unchecked.nts.nts !== unchecked.node || !/past the end=undefined;/.test(unchecked.node)) {
    return `option arm: nts said ${JSON.stringify(unchecked.nts)}, node said ${unchecked.node}`;
  }
  const typed = await probe(pastTheEnd);
  if (typed.nts.category === "completed" && typed.nts.nts === typed.node) {
    return "a fixture's compilerOptions did not change what was compiled";
  }
  return null;
}

// --- the run ----------------------------------------------------------------------

const all = outcomeFixtures();
const chosen = named.length > 0 ? named : all;
const fixturePath = (name:string) => `tests/outcomes/${name}`;
if (chosen.length === 0) evidence.failures.push({kind:"outcome-inventory",subject:"tests/outcomes",reason:"no fixtures selected"});
for (const name of chosen) {
  if (!all.includes(name)) evidence.failures.push({kind:"outcome-inventory",subject:fixturePath(name),reason:"no fixture named"});
}
if(evidence.failures.length)finishOutcomes();
// Fixtures against their records: a pending one runs only to be recorded, and
// a stale one, a record whose program is gone, never runs.
const inventory = outcomeInventory(FIXTURES, chosen);
const unrecorded = new Set(inventory.pending), gone = new Set(inventory.stale);
const measured = chosen.filter((name) => !gone.has(name) && (recording || recordingPending || !unrecorded.has(name)));

if (!recording) {
  try {
    for (const name of chosen) {
      if (unrecorded.has(name)) continue;
      const record=JSON.parse(readFileSync(join(FIXTURES,name,RECORD),"utf8"));
      if(record.run==="check")validateStoredCheckOutcome(record);
    }
  } catch(error) {
    recordRunError(evidence,"invalid stored check outcome",error);
    finishOutcomes(error);
  }
}

console.log(`  compiler ${NTS} (sha256:${FINGERPRINT})`);
const broken = await selfCheck().catch(error => {
  recordRunError(evidence,"outcomes self-check",error);
  finishOutcomes(error);
});
if (broken) {
  evidence.failures.push({kind:"self-check",subject:"outcomes self-check",reason:broken});
  finishOutcomes();
}
console.log("  self-checks: control agrees with node, refusal arm refused and its artefact run, a fixture's options reach the compiler" +
  (measured.some((name) => memoryOptions(name).address) ? "; ASan control clean, use-after-return fault detected" : ""));

// The producer has already drained its SDK workers. This process retains
// only authenticated answers and materializes no oracle population.

let loud = 0;
const tally = new Map();
// --record-pending: the pending and improved fixtures' measurements, written
// only when no fixture needs a person.
const toRecord = new Map();
function writeRecord(name, now) {
  writeFileSync(join(FIXTURES, name, RECORD), `${JSON.stringify(outcomeRecord(now, FINGERPRINT), null, 2)}\n`);
  console.log(`  recorded      ${name}: ${now.category} -- ${now.nts}${now.ran !== undefined ? `; ran: ${now.ran}` : ""}${now.node ? `  (node: ${now.node})` : ""}`);
}
for (const name of inventory.stale) {
  console.log(`  STALE         ${name}: ${RECORD} has no src/main.ts -- the change that deletes a fixture deletes its record`);
  tally.set("STALE", (tally.get("STALE") ?? 0) + 1);
  evidence.failures.push({kind:"outcome-inventory",subject:fixturePath(name),reason:`${RECORD} has no src/main.ts`});
}
for (const name of chosen) {
  if (gone.has(name)) continue;
  if (!measured.includes(name)) {
    console.log(`  ${pendingLine(fixturePath(name), `${fixturePath(name)}/${RECORD}`)}`);
    tally.set("pending", (tally.get("pending") ?? 0) + 1);
    continue;
  }
  let now;
  try { now = await measure(name); }
  catch (error) {
    recordRunError(evidence,fixturePath(name),error);
    if(error instanceof CommandNotMeasuredError)continue;
    finishOutcomes(error);
  }
  if(now.stopped)recordRunError(evidence,fixturePath(name),now.stopped);
  if (recording || unrecorded.has(name)) {
    if (now.category === "not-measured") {
      console.log(`  NOT MEASURED  ${name}: ${now.nts} -- not recorded`);
      evidence.failures.push({kind:"outcome-comparison",subject:fixturePath(name),reason:now.nts});
      continue;
    }
    if (recording) writeRecord(name, now);
    else {
      toRecord.set(name, now);
      console.log(`  pending       ${name}: ${now.category} -- ${now.nts}`);
    }
    continue;
  }
  const was = JSON.parse(readFileSync(join(FIXTURES, name, RECORD), "utf8"));
  let verdict;
  try { verdict = judge(was, now); }
  catch(error) {
    recordRunError(evidence,`${fixturePath(name)} invalid stored check comparison`,error);
    finishOutcomes(error);
  }
  tally.set(verdict.word, (tally.get(verdict.word) ?? 0) + 1);
  if (!verdict.ok) evidence.failures.push({kind:"outcome-comparison",subject:fixturePath(name),reason:`${verdict.word}: ${verdict.why}`});
  if (verdict.loud) loud += 1;
  if (acceptedChange(verdict)) {
    if (recordingPending) toRecord.set(name, now);
    console.log(`  ${acceptedLine(verdict, fixturePath(name), `${fixturePath(name)}/${RECORD}`, `${was.category} (${was.nts})`, `${now.category} (${now.nts})`)}`);
  } else console.log(`  ${verdict.word.padEnd(14)}${name}: ${verdict.why}`);
}

const {failures,holds,instruments}=evidence;
let written = recording ? chosen.filter(name => !holds.some(hold => hold.path === fixturePath(name))) : [];
if (recordingPending && failures.length) console.log(`  not recorded: ${failures.length} fixture(s) need a person; records are written only when none does`);
else if (recordingPending && (holds.length||instruments.length)) console.log("  not recorded: some fixtures did not complete");
else if (recordingPending) {
  for (const [name, now] of toRecord) writeRecord(name, now);
  written = [...toRecord.keys()];
}

// **A recorded fixture is an input to `integrity`**, which reads every outcomes
// program, and one that pins a defect shows that defect's structural
// violations. Two fixtures landed without their integrity.known entries and
// turned `integrity` red on main for every lane (an-init-hook-of-one-
// parameter, a-teed-stream-read-back). So a record is not finished until
// integrity passes over it: run here, on the same pinned compiler, and any
// violation it does not already know is printed as owed.
if (written.length > 0) {
  const recorded = written.map(fixturePath);
  const check = spawnSync("node", [fileURLToPath(new URL("./integrity.ts", import.meta.url)), ...recorded], {
    cwd: ROOT,
    encoding: "utf8",
    env: { ...process.env, NTS_BIN: NTS },
    maxBuffer: 1 << 26,
  });
  const said = `${check.stdout ?? ""}${check.stderr ?? ""}`;
  if (check.status === 0) {
    console.log(`  integrity: clean over the recorded fixture(s)`);
  } else {
    const owed = said.split("\n").filter((l) => /^ {2}[a-z-]+ {2,}tests\/outcomes\//.test(l));
    console.log(`  integrity: the recorded fixture(s) owe ${owed.length} integrity.known entr${owed.length === 1 ? "y" : "ies"} -- add them in this commit`);
    for (const line of owed.slice(0, 20)) console.log(`  ${line.trim()}`);
    if (owed.length === 0) console.log(`  ${said.trim().split("\n").slice(-2).join(" / ")}`);
    if(check.status===1)evidence.failures.push({kind:"outcome-integrity",subject:recorded.join(", "),reason:said.trim()||"integrity exited 1"});
    else recordRunError(evidence,"recorded fixture integrity",check.error??Error(said.trim()||`exit ${check.status}`));
  }
}

console.log();
console.log(
  `  ${chosen.length} fixture(s)` +
    (recording ? " recorded" : `: ${[...tally].map(([w, n]) => `${n} ${w}`).join(", ")}`) +
    (loud > 0 ? `; ${tally.get("FIXED") ?? 0} fixed, ${tally.get("REFUSES NOW") ?? 0} refusing now, ${tally.get("LOUD NOW") ?? 0} loud now, ${tally.get("REFUSES DIFFERENTLY") ?? 0} refusing differently -- record pending` : "") +
    (recordingPending && written.length > 0 ? `; recorded ${written.length} pending or improved` : "") +
    (failures.length ? `; ${failures.length} need a person` : ""),
);
finishOutcomes();
} catch(error) {
  if(isCommandExit(error))throw error;
  recordRunError(evidence,"outcomes",error);
  finishOutcomes(error);
}
});
