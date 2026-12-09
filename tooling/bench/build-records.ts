import {gitArguments} from "../gate/git-arguments/main.ts";
import {runAsCommand} from "../differential/command-entry/main.ts";
import {publishUserManagerFault} from "../differential/command-entry/host-state-receipt.ts";
import {UserManagerError} from "../gate/user-manager.ts";
/** Compile-only benchmark observations. This command never executes a workload. */
import assert,{AssertionError} from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { availableParallelism, homedir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import {fileURLToPath} from "node:url";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { closeMemoryRun, memoryRun } from "../census/worker-memory.ts";
import type { Backend } from "../census/typescript-record.ts";
import { provenanceOf } from "../conformance/pin.ts";
import { admitJob, type JobAdmission, type JobRequest } from "../gate/job-admission.ts";
import { CommandNotMeasuredError } from "../gate/active-command.ts";
import { failureIdentityFrame } from "../gate/failure-identity.ts";
import { ToolingInstrumentError, publishToolingFailure } from "../gate/step-result.ts";
import { acceptedChange, type TransitionWord } from "../conformance/outcome-transition.ts";
import { acceptedLine, pendingLine } from "../records/pending.ts";
import { compileEnvironment, compileKey, observeCompile, projectFor } from "./compile-producer.ts";
import { benchmarkCases, benchmarkIdentities } from "./case-inputs.ts";
import { runCells } from "./run-cells.ts";
import { checkCountAcceptanceDrivers } from "./count-driver-identity.ts";
import { benchmarkInventory, benchmarkKey, compareBenchmarkOutcome, mergeBenchmarkRecord, parseBenchmarkOutcome, parseBenchmarkRecord, requireBenchmarkScopes,
  serializeBenchmarkRecord, type BenchmarkOutcome, type BenchmarkRecord, type BenchmarkRow } from "./outcomes.ts";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const COMPILE_RECORDS={
  c:fileInput(new URL("../../results/benchmarks/c/outcomes.tsv",import.meta.url)),
  llvm:fileInput(new URL("../../results/benchmarks/llvm/outcomes.tsv",import.meta.url)),
  jvm:fileInput(new URL("../../results/benchmarks/jvm/outcomes.tsv",import.meta.url)),
};
const BACKENDS = ["c", "llvm", "jvm"] as const;
/**
 * Each compile's own kernel cap: the one its rows were recorded under, a
 * limit and never a reservation. compile-producer.ts takes it from
 * NTS_GATE_STEP_MEMORY_BYTES, and stays as it is, because it is the compile
 * key and would move every recorded row's driver.
 */
export const COMPILE_CAP_BYTES = 6 * 2 ** 30;
/** The compiles at once outside a gate, unless --jobs says otherwise: the census's width. */
export const DEFAULT_LANES = Math.min(8, availableParallelism());
const hash = (value: string | Uint8Array) => createHash("sha256").update(value).digest("hex");

/** Measured compile cells against their rows: what the ratchet does not accept fails; what it accepts is listed. */
interface CompileChange {
  backend: Backend;
  path: string;
  word: TransitionWord;
  before: BenchmarkOutcome;
  after: BenchmarkOutcome;
}
export interface CompileComparison { changed: CompileChange[]; accepted: { row: BenchmarkRow; line: string }[] }

/** Hold measured cells to their recorded rows, in `file`. A cell with no row yet is pending: not compared here. */
export function checkCompileRecord(record: BenchmarkRecord, actual: BenchmarkRow[], file: string): CompileComparison {
  requireBenchmarkScopes(record, ["compile"]);
  const expected = record.rows.filter(row => row.scope === "compile");
  const pending = new Set(benchmarkInventory({ ...record, rows: expected }, actual).map(benchmarkKey));
  const byKey = new Map(expected.map(row => [benchmarkKey(row), row]));
  const result: CompileComparison = { changed: [], accepted: [] };
  for (const row of actual) {
    if (pending.has(benchmarkKey(row))) continue;
    const before = byKey.get(benchmarkKey(row))!.outcome, change = compareBenchmarkOutcome(before, row.outcome);
    if (!change.ok) result.changed.push({ backend: record.metadata.backend, path: row.path, word: change.word,
      before: parseBenchmarkOutcome(before), after: parseBenchmarkOutcome(row.outcome) });
    else if (acceptedChange(change)) result.accepted.push({ row, line: acceptedLine(change, row.path, file, JSON.stringify(before), JSON.stringify(row.outcome)) });
  }
  return result;
}

const compileRecordFile=(output:string,backend:Backend)=>join(output,backend,basename(fileURLToPath(COMPILE_RECORDS[backend])));

/** The same compile inventory governs cheap identity checks and measured runs. */
function compileInventories(backends:readonly Backend[],output:string,paths:readonly string[],identities:ReadonlyMap<string,string>,driver:string){
  const records=new Map<Backend,BenchmarkRecord>(),pending=new Map<Backend,Set<string>>();
  const cells=paths.map(path=>({path,scope:"compile" as const,source:identities.get(path)!,driver}));
  for(const backend of backends){
    const file=compileRecordFile(output,backend);
    assert.ok(existsSync(file),`no benchmark compile record: ${file}; run build-records.ts --record on main's official pin`);
    const record=parseBenchmarkRecord(readFileSync(file,"utf8"));
    assert.equal(record.metadata.backend,backend,"foreign benchmark backend");
    requireBenchmarkScopes(record,["compile"]);
    pending.set(backend,new Set(benchmarkInventory({...record,rows:record.rows.filter(row=>row.scope==="compile")},cells).map(row=>row.path)));
    records.set(backend,record);
  }
  return {records,pending};
}

/** Read identities only: no compiler binary, canonical compile environment,
 * admission, emit/link command or outcome observation participates. The
 * native count acceptances answer the same question of the count driver
 * (count-driver-identity.ts), which no row is counted to answer. */
async function checkCompileIdentities(backends:readonly Backend[],output:string):Promise<number>{
  const drivers=checkCountAcceptanceDrivers(ROOT);
  for(const problem of drivers.problems)console.error(`benchmark identities: ${problem}`);
  for(const note of drivers.stranded)console.log(`benchmark identities: ${note}`);
  const compile=await checkCompileRowIdentities(backends,output);
  return drivers.problems.length?1:compile;
}

async function checkCompileRowIdentities(backends:readonly Backend[],output:string):Promise<number>{
  const base=process.env.TMPDIR??join(homedir(),".cache/nts/benchmark-records");mkdirSync(base,{recursive:true});
  const scratch=mkdtempSync(join(base,"identities-"));
  try{
    const paths=benchmarkCases(ROOT),identities=await benchmarkIdentities(ROOT,paths,scratch),driver=compileKey(ROOT);
    const {records,pending}=compileInventories(backends,output,paths,identities,driver);
    let waiting=0;
    for(const backend of backends){
      for(const path of pending.get(backend)!){
        console.log(`${backend} ${pendingLine(path,relative(ROOT,compileRecordFile(output,backend)))}`);waiting++;
      }
    }
    console.log(`${paths.length} benchmark cases, ${backends.length} backends; ${[...records.values()].reduce((n,record)=>n+record.rows.filter(row=>row.scope==="compile").length,0)} current compile identities, ${waiting} pending; compiled nothing`);
    return 0;
  }catch(error){
    if(!(error instanceof AssertionError))throw error;
    console.error(`benchmark identities: ${error instanceof Error?error.message:String(error)}`);return 1;
  }finally{rmSync(scratch,{recursive:true,force:true});}
}

function publish(file: string, contents: string): void {
  mkdirSync(dirname(file), { recursive: true }); const temporary = `${file}.partial-${randomUUID()}`;
  try { writeFileSync(temporary, contents, { flag: "wx" }); renameSync(temporary, file); }
  finally { rmSync(temporary, { force: true }); }
}

/** One compile cell: a case on a backend. */
export interface CompileCell { path: string; backend: Backend }

/** The job `lanes` compiles at once are outside a gate: its peak goes to the key's history. */
export function recordsJob(lanes: number, what: string): JobRequest {
  return { key: "bench-compile-records", what: `${what} (${lanes} lane${lanes === 1 ? "" : "s"})` };
}

/**
 * `--record` writes every case's row from a clean pin of main. `--check` holds
 * each recorded row and reports a case with no row yet as pending, without
 * measuring it. `--record-pending` is the full check's writer, after landing:
 * from a clean pin it measures every case, holds the recorded ones, and on a
 * clean comparison writes the pending rows and the accepted changes, every other line byte
 * for byte. Each mode compiles up to `--jobs` cells at once (inside a gate,
 * the step's workers, each holding a token), and its rows and comparisons are
 * the same at any width.
 */
export async function runBuildRecords(args = process.argv.slice(2)): Promise<number> {
  const mode = args.shift(); assert.ok(mode === "--record" || mode === "--check" || mode === "--record-pending" || mode === "--check-identities", "usage: build-records.ts --record|--check|--record-pending|--check-identities [--backend c|llvm|jvm] [--jobs N] [--output directory] [case]");
  let backends: readonly Backend[] = BACKENDS, output = join(ROOT, "results/benchmarks"), only: string | undefined, jobs: number | undefined;
  while (args.length) {
    const flag = args.shift();
    if (flag === "--backend") { const value = args.shift(); assert.ok(BACKENDS.includes(value as Backend), "unknown benchmark backend"); backends = [value as Backend]; }
    else if (flag === "--output") { const value = args.shift(); assert.ok(value, "--output needs a directory"); output = resolve(value); }
    else if (flag === "--jobs") { assert.notEqual(mode,"--check-identities","identity checks do not run compile jobs"); const value = Number(args.shift()); assert.ok(Number.isSafeInteger(value) && value >= 1, "--jobs takes a whole number of at least 1"); jobs = value; }
    else { assert.ok(flag && !flag.startsWith("-") && !only && mode === "--check", `unknown benchmark argument: ${flag}`); only = flag; }
  }
  if(mode === "--check-identities")return checkCompileIdentities(backends,output);
  // How many compile at once: --jobs; else inside a gate, the step's workers,
  // each of which holds one of its tokens while it compiles; else the census's
  // width. Outside a gate no token is asked: the full check's records run is
  // at its low CPU weight.
  const width = jobs ?? (process.env.NTS_GATE_JOBS ? Number(process.env.NTS_GATE_JOBS) : DEFAULT_LANES);
  assert.ok(Number.isSafeInteger(width) && width >= 1, `the step's workers are a whole number of at least 1, not ${process.env.NTS_GATE_JOBS}`);
  const binary = resolve(process.env.NTS_BIN ?? join(ROOT, "target/release/nts"));
  assert.ok(existsSync(binary), `benchmark compiler missing: ${binary}; set NTS_BIN`);
  const compiler = hash(readFileSync(binary)), pin = provenanceOf(binary);
  let commit = execFileSync("git", gitArguments(["rev-parse", "HEAD"]), { cwd: ROOT, encoding: "utf8" }).trim();
  if (mode !== "--check") {
    assert.ok(pin?.clean && !pin.applied && /^[0-9a-f]{40}$/.test(pin.sha), `${mode} requires a clean, unpatched pin of main; build it with tooling/conformance/pin.ts`);
    assert.equal(pin.binary_sha256, compiler, `${mode} pin binary differs from its recorded bytes`);
    execFileSync("git", gitArguments(["merge-base", "--is-ancestor", pin.sha, "main"]), { cwd: ROOT, stdio: "pipe" }); commit = pin.sha;
  }
  const recordFile = (backend: Backend) => compileRecordFile(output,backend);
  const shown = (file: string) => { const local = relative(ROOT, file); return local.startsWith("..") || isAbsolute(local) ? file : local; };
  const base = process.env.TMPDIR ?? join(homedir(), ".cache/nts/benchmark-records"); mkdirSync(base, { recursive: true });
  const scratch = mkdtempSync(join(base, "compile-"));
  let reservation: JobAdmission | undefined;
  const changes: CompileChange[] = [];
  try {
    // Every compile under COMPILE_CAP_BYTES, in the benches step as in the
    // records writer, whatever the step's own census cap: so a check
    // reproduces what was recorded, in a fresh tree as in a warm one.
    process.env.NTS_GATE_STEP_MEMORY_BYTES = String(COMPILE_CAP_BYTES);
    const environment = compileEnvironment(process.env, scratch, binary);
    const all = benchmarkCases(ROOT), paths = only ? all.filter(path => path === `benchmarks/cases/${only}`) : all;
    assert.ok(paths.length > 0, `unknown benchmark case: ${only}`);
    const identities = await benchmarkIdentities(ROOT, all, scratch), driver = compileKey(ROOT);
    // Each case's project, written once before any compile reads it: its
    // backends compile at once.
    const projects = new Map(paths.map(path => [path, projectFor(ROOT, path, scratch)]));
    const {records,pending}=mode==="--record"?{records:new Map<Backend,BenchmarkRecord>(),pending:new Map<Backend,Set<string>>()}
      :compileInventories(backends,output,all,identities,driver);
    const actual=new Map<Backend,BenchmarkRow[]>(backends.map(backend=>[backend,[]]));
    const cell = (path: string, backend: Backend) => `${backend}\0${path}`;
    const cells: CompileCell[] = [], kept = new Map<string, BenchmarkRow>();
    for (const path of paths) for (const backend of backends) {
      // A case with no row yet is not measured at landing: the full check records it.
      if (mode === "--check" && pending.get(backend)!.has(path)) continue;
      // Nor is a recorded compile timeout. Compiling only, it cannot get worse,
      // and measuring it costs its whole bound on every check: ten such rows
      // held the full check's benches step past its own ceiling. The records
      // writer measures every case, so a timeout that improves is still written.
      const recorded = mode === "--check" ? records.get(backend)!.rows.find(row => row.path === path && row.scope === "compile") : undefined;
      if (recorded?.outcome.kind === "timeout") {
        kept.set(cell(path, backend), recorded);
        console.log(`${backend} ${path}: timeout, as recorded; a check does not measure it again`);
        continue;
      }
      cells.push({ path, backend });
    }
    // The longest compiles start first: every backend of a case whose compile
    // reached its CPU bound in some backend's record. Fed in path order, the
    // three compiles of the last such case started late and were the run's
    // whole tail.
    const slow = new Set([...records.values()].flatMap(record => record.rows.filter(row => row.scope === "compile" && row.outcome.kind === "timeout").map(row => row.path)));
    const order = [...cells.filter(one => slow.has(one.path)), ...cells.filter(one => !slow.has(one.path))];
    const lanes = Math.min(width, order.length), measured = new Map<string, BenchmarkOutcome>();
    if (lanes > 0) {
      // The compiles' memory, admitted once: the step's, inside one; alone,
      // a start of its own in the machine's line.
      reservation = await admitJob(recordsJob(lanes, `benchmark compile records (${mode})`), { report: message => console.error(message) });
      // Each compile on a lane of its own (worker-memory.ts), at
      // COMPILE_CAP_BYTES, under an aggregate that holds every lane's cap: a
      // compile meets no limit but its own, as it would alone.
      memoryRun(lanes * COMPILE_CAP_BYTES);
      const outcomes = await runCells(order, lanes, (one, lane) => observeCompile({ backend: one.backend, project: projects.get(one.path)!, output: join(scratch, `output-${lane}`),
        binary, root: ROOT, env: environment }), { ended: (one, outcome) => console.log(`${one.backend} ${one.path}: ${outcome.kind}`) });
      for (const [index, one] of order.entries()) measured.set(cell(one.path, one.backend), outcomes[index]!);
    }
    // The rows in the order one compile at a time keeps them, whatever order the compiles ended in.
    for (const path of paths) for (const backend of backends) {
      const recorded = kept.get(cell(path, backend)), outcome = measured.get(cell(path, backend));
      if (recorded) actual.get(backend)!.push(recorded);
      else if (outcome) actual.get(backend)!.push({ path, scope: "compile", source: identities.get(path)!, driver, outcome });
    }
    assert.equal(hash(readFileSync(binary)), compiler, "compiler bytes changed during recording");
    assert.equal(compileKey(ROOT), driver, "benchmark compile producer changed during recording");
    assert.deepEqual(await benchmarkIdentities(ROOT, all, scratch), identities, "benchmark sources changed during recording");
    let accepted = 0, waiting = 0;
    const updates = new Map<Backend, BenchmarkRow[]>();
    for (const backend of backends) {
      const rows = actual.get(backend)!;
      if (mode === "--record") {
        const contents = serializeBenchmarkRecord({ metadata: { version: 1, backend, commit, compiler: compiler.slice(0, 16), harness: driver.slice(0, 16), under: "benchmarks/cases", scopes: ["compile"] }, rows });
        publish(recordFile(backend), contents);
        continue;
      }
      const record = records.get(backend)!, unrecorded = pending.get(backend)!;
      const comparison = checkCompileRecord({ ...record, rows: record.rows.filter(row => paths.includes(row.path)) }, rows.filter(row => !unrecorded.has(row.path)), shown(recordFile(backend)));
      for (const {backend, word, path, before, after} of comparison.changed) {
        console.log(`${backend} ${word} ${path}: ${JSON.stringify(before)} -> ${JSON.stringify(after)}; re-record this outcome`);
      }
      for (const { line } of comparison.accepted) console.log(`${backend} ${line}`);
      const waits = paths.filter(path => unrecorded.has(path));
      for (const path of waits) console.log(`${backend} ${pendingLine(path, shown(recordFile(backend)))}`);
      changes.push(...comparison.changed);
      accepted += comparison.accepted.length; waiting += waits.length;
      updates.set(backend, [...rows.filter(row => unrecorded.has(row.path)), ...comparison.accepted.map(({ row }) => row)]);
    }
    if (mode === "--record-pending" && changes.length) console.log(`not recorded: ${changes.length} recorded outcome(s) changed; records are written only from a clean comparison`);
    else if (mode === "--record-pending") for (const [backend, rows] of updates) {
      if (!rows.length) continue;
      publish(recordFile(backend), mergeBenchmarkRecord(readFileSync(recordFile(backend), "utf8"), rows));
      console.log(`${backend} recorded ${rows.length} row(s) into ${shown(recordFile(backend))}`);
    }
    console.log(`${paths.length} benchmark cases, ${backends.length} backends, compile-only coverage; ${changes.length} changed outcomes, ${accepted} accepted, ${waiting} pending`);
  } finally {
    try { await closeMemoryRun(); }
    finally { reservation?.release(); try { await reservation?.closed; } finally { rmSync(scratch, { recursive: true, force: true }); } }
  }
  if (mode === "--check" && changes.length) {
    process.stdout.write(failureIdentityFrame("benches", changes.map(({backend, path, word, before, after}) =>
      [word, backend, path, JSON.stringify(before), JSON.stringify(after)])));
  }
  return changes.length ? 1 : 0;
}

runAsCommand(import.meta.url,async()=>{
  try { process.exitCode = await runBuildRecords(); }
  catch (error) {
    console.error(`benchmark NOT MEASURED: ${error instanceof Error ? error.message : String(error)}`);
    if (error instanceof UserManagerError) publishUserManagerFault(error);
    if (!(error instanceof CommandNotMeasuredError)) publishToolingFailure(error instanceof ToolingInstrumentError ? error : new ToolingInstrumentError("tooling-setup", String(error)));
    process.exitCode = 124;
  }
});
