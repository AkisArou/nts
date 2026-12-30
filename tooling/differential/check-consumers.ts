import {oracleCommandOptions} from '../gate/oracle-entry-options.ts';
import {CaseBudgetError} from '../gate/step-result.ts';
import {withPreparedOracle} from '../gate/canonical-environment.ts';
import {runAsCommand} from './command-entry/main.ts';
// Batch owners count completed comparisons before publishing incomplete work.
import {existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync} from "node:fs";
import {availableParallelism, homedir} from "node:os";
import {dirname, join, relative, resolve} from "node:path";
import {dataDirectory} from "../gate/reader-inputs/main.ts";
import {fileURLToPath} from "node:url";
import assert from "node:assert/strict";
import {openProgramOracleResults} from './oracle-results.ts';
import {oracleRecipeIdentity} from './oracle-runtime.ts';
import {withToken} from "../gate/tokens.mjs";
import {ToolingInstrumentError} from "../gate/step-result.ts";
import {checkFailurePolicy,pendingRun,reportCheckFailure} from "./check-report.ts";
import {comparisonFailureFrame, incompleteComparison, withinScopedFailures} from "./comparison-failures.ts";
import {runConsumer} from "./check-command.ts";
import type {CheckConsumer, DecodedCheck} from "./check-report-types.ts";
import {pendingContradiction, recordPath} from "./oracle-records.ts";
import {pendingLine} from "../records/pending.ts";
import {readFileSync} from "node:fs";
import {LAUNCH_DECLINES,disagreementReason,programDisagreements,type ProgramDisagreement} from "../gate/verdict-policy.ts";
import {launchMarkerOf} from "../bench/launch-marker.ts";
import {declineText,launchColumns,launchesAccounted,launchFailure} from "./launch-agree.ts";
import {parseRunRecord,pendingRuns,runsRecord,type RunBackend} from "../bench/run-outcomes.ts";
import {finishBenchmarks,type RunPlan} from "../bench/run-recording.ts";

type Mode = "programs" | "rc" | "benchmarks" | "launches" | "compiled-web";
type Entry = {name: string; project: string; consumer: CheckConsumer; backend?: string; fixture?: string};
type Completed = {entry: Entry; record: DecodedCheck; disposition: number};
type Incomplete = {entry: Entry; error: unknown};
const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const PROGRAMS=relative(ROOT,fileURLToPath(dataDirectory(new URL("../../tests/programs/",import.meta.url))));
const BENCHMARKS=relative(ROOT,fileURLToPath(dataDirectory(new URL("../../benchmarks/cases/",import.meta.url))));
const COMPILED_WEB=relative(ROOT,fileURLToPath(dataDirectory(new URL("../conformance/web-platform/compiled/",import.meta.url))));

function entries(mode: Mode, only: string | undefined, scratch: string): Entry[] {
  const references=mode==='benchmarks'&&process.env.NTS_PROGRAM_ORACLE
    ?openProgramOracleResults(JSON.parse(process.env.NTS_PROGRAM_ORACLE),oracleRecipeIdentity()):undefined;
  if (mode === "compiled-web") return ["jvm", "c", "llvm"].map(backend => ({name: backend, backend,
    project: join(COMPILED_WEB,"tsconfig.json"), consumer: "program"}));
  // Each launch row's whole program on every backend: the row, as its marker's
  // owner reads it, is the case; its column, the backend.
  if (mode === "launches") return launchColumns(entries("benchmarks", only, scratch), only,
    entry => launchMarkerOf(ROOT, join(entry.fixture!, "case.ts")) !== null);
  const benchmarks = mode === "benchmarks", area = benchmarks ? BENCHMARKS : PROGRAMS;
  const result: Entry[] = [];
  for (const directory of readdirSync(join(ROOT, area), {withFileTypes: true}).sort((a, b) => a.name.localeCompare(b.name))) {
    if (!directory.isDirectory() || (only && only !== directory.name)) continue;
    const name = directory.name, fixture = join(area, name);
    let project = join(fixture, "tsconfig.json");
    if (benchmarks) {
      if (!existsSync(join(ROOT, fixture, "case.ts"))) continue;
      if(references&&existsSync(join(ROOT,recordPath(fixture))))project=references.project(fixture);
      else if (!existsSync(join(ROOT, project))) {
        project = join(scratch, `${name}.tsconfig.json`);
        writeFileSync(project, JSON.stringify({extends: fileURLToPath(new URL("../../tsconfig.fixtures.json",import.meta.url)), include: [join(ROOT, fixture, "case.ts")]}));
      }
    } else if (!existsSync(join(ROOT, project))) continue;
    result.push({name, project, fixture, consumer: benchmarks ? "benchmark" : ["invalid", "unsupported"].includes(name) ? "refusal" : "program"});
  }
  if (only) assert.equal(result.length, 1, `unknown check fixture ${only}`);
  assert.ok(result.length > 0, "check corpus contains no projects");
  return result;
}

function completedFailure(row: Completed, mode: Mode): boolean {
  // A compiled-axis probe requires an actual comparison in every column.
  if (mode === "launches") return launchFailure(row) !== undefined;
  return row.disposition === 1 || (mode === "compiled-web" && row.disposition !== 0);
}

/**
 * The reason a completed failure is allowed, if its fixture's entry allows it.
 * A name-only entry allows a completed wrong answer; a scoped one allows only
 * the failure identities it lists, as the examples step reads it
 * (`withinScopedFailures`), so its refusals pass and a wrong answer does not.
 */
function namedDisagreement(row: Completed, mode: Mode, backend: string, disagreements: Readonly<Record<string, ProgramDisagreement>>): string | undefined {
  if ((mode !== "programs" && mode !== "rc") || row.disposition !== 1 || !Object.hasOwn(disagreements, row.entry.name)) return undefined;
  const entry = disagreements[row.entry.name]!;
  const allowed = typeof entry === "string"
    ? row.record.first === "disagrees" && !row.record.timeout
    : withinScopedFailures(backend, row.entry.name, row.record, entry.failures);
  return allowed ? disagreementReason(entry) : undefined;
}

function summary(mode: Mode, backend: string, completed: Completed[], incomplete: Incomplete[], disagreements: Readonly<Record<string, ProgramDisagreement>>,log:(line:string)=>void): Completed[] {
  const agreed = completed.filter(row => row.disposition === 0 && row.entry.consumer !== "refusal").length;
  const bare = completed.filter(row => row.disposition === 2).length;
  const declined = completed.filter(row => row.disposition === 3).length;
  // No oracle record yet: not compared at landing, and not a failure.
  const pending = completed.filter(row => row.disposition === 4 && row.entry.fixture);
  const failed = completed.filter(row => completedFailure(row, mode));
  for (const row of failed) {
    const timeout = row.record.timeout;
    if (timeout) { log(`TIMEOUT  ${row.entry.name} (${timeout.stage}): ${timeout.reason}`); continue; }
    if (mode === "launches") { log(`DIS  ${row.entry.name} [${row.entry.backend}]: ${launchFailure(row)}`); for (const answer of row.record.answers) log(answer); continue; }
    log(`DIS  ${row.entry.name}: ${row.record.first}`);
    for (const answer of row.record.answers) log(answer);
    const reason = namedDisagreement(row, mode, backend, disagreements);
    if (reason) log(`  allowed disagreement ${row.entry.name}: ${reason}`);
  }
  for(const row of completed.filter(row=>row.disposition===5))log(`ORACLE BUDGET ${row.entry.name}: ${row.record.first}`);
  for (const row of incomplete) log(`${row.error instanceof CaseBudgetError?"ORACLE BUDGET":"NOT MEASURED"} ${row.entry.name}: ${row.error instanceof Error ? row.error.message : String(row.error)}`);
  if (mode === "compiled-web") {
    log(`  ${agreed} of ${completed.length} compiled Web-platform columns compared and agreed`);
  } else if (mode === "launches") {
    log(`  ${agreed} of ${completed.length} launch-row columns compared whole and agreed with node`);
    for (const row of completed.filter(row => LAUNCH_DECLINES[row.entry.name] !== undefined && !completedFailure(row, mode) && row.disposition !== 4))
      log(`  refused by name, as listed: ${row.entry.name} [${row.entry.backend}]: ${declineText(LAUNCH_DECLINES[row.entry.name]!)}`);
  } else {
    log(mode === "rc" ? `${agreed} of ${agreed + failed.length} pass under reference counting`
      : `${agreed} of ${agreed + failed.length} agree with node`);
  }
  if (bare) log(`  ${bare} compared nothing (no drivable source exports)`);
  for (const row of pending) {
    // What its compiled run decided alone, which no record can change.
    const run = pendingRun(row.record.report)?.run, declined = run ? run.runtime_declined + run.unavailable : 0;
    log(`  ${pendingLine(row.entry.fixture!, recordPath(row.entry.fixture!))}` +
      (declined ? `; its compiled run declined ${declined} of ${run!.expected} cases` : ""));
  }
  if (declined) log(`  ${declined} source populations measured, but no compiled bindings were available`);
  return failed.filter(row => !namedDisagreement(row, mode, backend, disagreements));
}

/** bench-agree's record for one backend (tooling/bench/run-outcomes.ts): which benchmarks it holds, and which it has no row for. */
function runPlan(all: Entry[], recordPending: boolean, env:NodeJS.ProcessEnv,read:(path:string)=>string|undefined): RunPlan {
  const backend = (env.NTS_BACKEND ?? "jvm") as RunBackend, file = join(ROOT, runsRecord(backend));
  assert.ok(["c", "llvm", "jvm"].includes(backend), `unknown benchmark backend ${backend}`);
  const bytes=read(file), record=bytes===undefined?null:parseRunRecord(bytes);
  if (record) assert.equal(record.metadata.backend, backend, `${runsRecord(backend)} records another backend`);
  return {backend, file, record, pending: new Set(pendingRuns(record, all.map(entry => entry.fixture!))), recordPending};
}

type BatchOperations={
  env:NodeJS.ProcessEnv;
  entries:typeof entries;
  read:(path:string)=>string|undefined;
  exists:typeof existsSync;
  width:()=>number;
  /** One fixture's completed check: the batch reads its decoded record and the consumer's exit. */
  observe:(binary:string,entry:Entry,env:NodeJS.ProcessEnv)=>Promise<{record:DecodedCheck;exitCode:number}>;
  createScratch:()=>string;
  removeScratch:(scratch:string)=>void;
  log:(line:string)=>void;
  error:(line:string)=>void;
  disagreements?: typeof programDisagreements;
  write?: (plan:RunPlan,rows:Parameters<NonNullable<Parameters<typeof finishBenchmarks>[4]['write']>>[0])=>Promise<void>;
};
const localBatch:BatchOperations={
  env:process.env,entries,read:path=>existsSync(path)?readFileSync(path,'utf8'):undefined,exists:existsSync,width:availableParallelism,
  observe:(binary,entry,env)=>withToken(()=>runConsumer(binary,entry.project,entry.consumer,{cwd:ROOT,timeoutOutcome:true,env}),
    {project:entry.fixture??entry.project,backend:entry.backend??env.NTS_BACKEND??'c'}),
  createScratch(){
    const cache=join(homedir(),'.cache/nts-check-consumers');mkdirSync(cache,{recursive:true});
    return mkdtempSync(join(cache,'run-'));
  },
  removeScratch:scratch=>rmSync(scratch,{recursive:true,force:true}),log:console.log,error:console.error,
};

async function runPreparedBatch(mode: Mode, only: string | undefined, scratch: string, recordPending: boolean, io:BatchOperations): Promise<{status: number; frame?: string}> {
  const all = io.entries(mode, only, scratch), completed: Completed[] = [], incomplete: Incomplete[] = [];
  const plan = mode === "benchmarks" ? runPlan(all, recordPending,io.env,io.read) : null;
  // A benchmark with no row yet is not run at landing: the full check records it.
  const work = plan && !plan.recordPending ? all.filter(entry => !plan.pending.has(entry.fixture!)) : all;
  const binary = io.env.NTS_BIN ?? join(ROOT, "target/release/nts");
  // Only the owning batch publishes the final frame. Its children cannot
  // overwrite another child's evidence or hide a completed failure.
  const env = {...io.env}; delete env.NTS_GATE_STEP_RESULT;
  if (mode === "rc") env.NTS_RC = "1";
  if (mode === "benchmarks" && !env.NTS_BACKEND) env.NTS_BACKEND = "jvm";
  const jobs = mode === "compiled-web" ? 1 : Number(env.NTS_GATE_JOBS ?? Math.min(8, io.width()));
  assert.ok(Number.isSafeInteger(jobs) && jobs > 0, "check worker count must be a positive integer");
  let next = 0;
  await Promise.all(Array.from({length: Math.min(jobs, work.length)}, async () => {
    for (;;) {
      const entry = work[next++]; if (!entry) return;
      try {
        // A case past its bound is a recorded timeout, and the next case runs.
        const {record, exitCode} = await io.observe(binary,entry,entry.backend?{...env,NTS_BACKEND:entry.backend}:env);
        const contradiction = exitCode === 4 ? pendingContradiction(ROOT, entry.fixture,io.exists) : null;
        completed.push(contradiction ? {entry, record: {...record, first: contradiction}, disposition: 1} : {entry, record, disposition: exitCode});
      } catch (error) { incomplete.push({entry, error}); }
    }
  }));
  completed.sort((a, b) => a.entry.name.localeCompare(b.entry.name));
  incomplete.sort((a, b) => a.entry.name.localeCompare(b.entry.name));
  if (plan) return {status: await finishBenchmarks(plan, all, completed, incomplete, {binary,parentEnv:io.env,log:io.log,...(io.write?{write:rows=>io.write!(plan,rows)}:{})})};
  const backend = env.NTS_BACKEND ?? "c";
  const disagreements = (io.disagreements ?? programDisagreements)(backend);
  const failures = summary(mode, backend, completed, incomplete, disagreements,io.log);
  if (incomplete.length) {
    // Setup/pressure evidence retains its shared hold policy. With only
    // liveness failures, completed definite failures make the batch red.
    const chosen = incomplete.find(row => checkFailurePolicy(row.error, failures.length).disposition !== "verdict") ?? incomplete[0]!;
    return {status: reportCheckFailure(chosen.error, io.env, failures.length)};
  }
  if (failures.length) {
    const step = mode === "rc" ? "rc" : mode === "programs" ? "examples" : undefined;
    const frame = step && step === env.NTS_GATE_STEP && !only && !completed.some(row => incompleteComparison(row.record))
      ? comparisonFailureFrame(step, backend, failures.map(({entry, record}) => ({fixture: entry.fixture!, record})))
      : undefined;
    return {status: 1, frame};
  }
  const compared = completed.filter(row => (row.disposition === 0 && row.entry.consumer !== "refusal") || namedDisagreement(row, mode, backend, disagreements)).length;
  // A launch row with no record yet is compared once the full check records
  // it; a listed one is refused by name. Neither is a run that compared nothing.
  const accounted = mode === "launches" && launchesAccounted(completed);
  if (compared === 0 && !accounted) { io.log("  no example was compared, which is not agreement"); return {status: 1}; }
  return {status: 0};
}

export async function runBatch(mode: Mode, only?: string, recordPending = false,io=localBatch): Promise<number> {
  let scratch: string | undefined, result: Awaited<ReturnType<typeof runPreparedBatch>> = {status: 124};
  try {
    scratch=io.createScratch();
    result = await runPreparedBatch(mode, only, scratch, recordPending,io);
  } catch (error) {
    io.error(`check NOT MEASURED: ${error instanceof Error ? error.message : String(error)}`);
    result = {status: reportCheckFailure(error,io.env)};
  } finally {
    if (scratch) {
      try { io.removeScratch(scratch); }
      catch (error) {
        result = {status: reportCheckFailure(new ToolingInstrumentError("tooling-cleanup", `cannot remove check scratch ${scratch}: ${error instanceof Error ? error.message : String(error)}`, {cause: error}),io.env)};
      }
    }
  }
  if (result.frame) io.log(result.frame.slice(0, -1));
  return result.status;
}

runAsCommand(import.meta.url,async()=>{
  const [mode, ...rest] = process.argv.slice(2);
  const recordPending = mode === "benchmarks" && rest[0] === "--record-pending";
  if (recordPending) rest.shift();
  const [only, ...extra] = rest;
  const selected = (["programs", "rc", "benchmarks", "launches", "compiled-web"] as const).find(candidate => candidate === mode);
  if (!selected || extra.length || (recordPending && only)) {
    return reportCheckFailure(new Error("usage: check-consumers.ts programs|rc|launches|compiled-web [fixture] | benchmarks [--record-pending | fixture]"));
  } else {
    await withPreparedOracle(()=>{}, {entry:import.meta.url,ambient:true,owned:oracleCommandOptions(process.env,{NTS_BACKEND:'backend',NTS_BIN:'text',NTS_PROGRAM_ORACLE:'text'})});
    return runBatch(selected, only, recordPending);
  }
});
