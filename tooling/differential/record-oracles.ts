import {oracleCommandOptions} from '../gate/oracle-entry-options.ts';
import {CARGO_OWNER} from '../gate/cargo.ts';
import {gitArguments} from "../gate/git-arguments/main.ts";
import {childTemporary,oracleToolchainLocation} from '../gate/host-environment.ts';
// Explicit recording only. Plans come from the checker's actual population;
// a partial oracle can never publish a smaller promise.
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { homedir, setPriority } from "node:os";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";
import {prepareOracles,preparedOracle,OracleCompileBudgetError,ORACLE_COMPILE_MEMORY_BYTES,type OraclePreparation} from "./oracle-batch.ts";
import { admitJob } from "../gate/job-admission.ts";
import { JOB_ENV } from "../gate/live-admission.ts";
import {withPreparedOracle} from '../gate/canonical-environment.ts';
import {isCommandExit} from './command-entry/main.ts';
import {oracleIdentity} from "./oracle-services.ts";
import {oracleExecution,oracleLoaderReady,closeOracleExecution,finishOracleSnapshot} from "./oracle-emit.ts";
import {COMPILE_CPU_BOUND_SECONDS} from "../gate/active-command.ts";
import {runOracleCommand,runOraclePlanner,oracleExecutionLimits,type OracleLimits,type OraclePlannerLimits} from "./oracle-execution.ts";
import {OracleBudgetError} from "./oracle-budget.ts";
import {type OracleBudget} from "./oracle-runtime.ts";
import {CaseBudgetError,publishPressure,publishToolingFailure,ToolingInstrumentError} from '../gate/step-result.ts';
import {installationRuntimeContent} from '../inputs/dependency-inputs.ts';
import {launchMarkerOf} from '../bench/launch-marker.ts';

import { GENERATOR, classifyBudget, fixtureOf, generatedBenchmarkProject, parseLegacyTable, readRecords, recordPath, writeRecords,
  type BudgetRevision, type MarginBudget, type ProgramAnswer, type RecordedBudget, type RecordedDomain, type Populations, type OracleRow as Row, type OracleTable as Table } from "./oracle-records.ts";
type Plan = { version: number; backend: string; source: string; source_digest: string; entry: string; seed: null;
  tsconfig?: string;
  source_exports?: string[];
  input_domain?: RecordedDomain;
  repository_root?: string;
  generator_version: number; generator_digest: string; case_key: string; case_count: number;
  cases: string[]; signature: unknown[]; driver: string };
/**
 * What planning found: the populations planned, the planners that failed (a
 * hold, with what each said), and the entries whose planner ran past its CPU
 * bound on a backend, which planned nothing there (a plan budget).
 */
type Manifest = { version: number; plans: Plan[]; failures: { config: string; backend: string; error: string }[];
  unplanned?: { config: string; source: string; backend: string; budget: OracleBudget & { phase: "plan" }; repository_root: string }[] };
const digest = (value: string) => createHash("sha256").update(value).digest("hex");
const json = (path: string) => JSON.parse(readFileSync(path, "utf8"));
function atomic(path: string, value: unknown) {
  mkdirSync(dirname(path), { recursive: true });
  const temporary = `${path}.${process.pid}.tmp`;
  writeFileSync(temporary, JSON.stringify(value, null, 2) + "\n");
  renameSync(temporary, path);
}
export function writeTable(path: string, table: Table) {
  const rows = [...table.rows].sort((a, b) => `${a.source}\0${a.signature}`.localeCompare(`${b.source}\0${b.signature}`, "en"));
  mkdirSync(dirname(path), { recursive: true });
  const temporary = `${path}.${process.pid}.tmp`;
  const header = JSON.stringify({ version: 1, generator_version: table.generator_version, generator_digest: table.generator_digest, seed: table.seed });
  const unplanned = table.unplanned?.length ? ',"unplanned":' + JSON.stringify([...table.unplanned].sort((a, b) => a.source.localeCompare(b.source, "en"))) : "";
  writeFileSync(temporary, header.slice(0, -1) + ',"rows":[\n' + rows.map(row => JSON.stringify({ ...row, keys: Object.fromEntries(Object.entries(row.keys).sort(([a], [b]) => a.localeCompare(b, "en"))) })).join(",\n") + "\n]" + unplanned + "}\n");
  renameSync(temporary, path);
}
export function canonicalDriver(plan: Plan): string {
  const root = plan.repository_root ?? (plan.entry.endsWith("/" + plan.source) ? plan.entry.slice(0, -plan.source.length - 1) : undefined);
  let text = plan.driver;
  if (root) {
    // Only this invocation's repository prefix is logicalised. Code and
    // outside inputs remain part of the digest; author worktree paths do not.
    for (const prefix of [pathToFileURL(root + "/").href, root + "/"]) text = text.split(prefix).join("nts-repository:///");
  }
  return text;
}
function identity(plan: Plan) {
  return { source: plan.source, signature: digest(JSON.stringify([plan.signature, plan.cases])),
    keys: { [plan.backend]: plan.case_key }, cases_sha256: digest(JSON.stringify(plan.cases)),
    driver_sha256: digest(canonicalDriver(plan) + JSON.stringify(oracleIdentity(oracleToolchainLocation()))) };
}
function populations(cases: string[]): Populations {
  const grouped = new Map<string, string[]>();
  for (const one of cases) {
    const name = /^(\S+) \d+ /.exec(one)?.[1];
    if (!name) throw new Error("invalid generated case identity");
    const group = grouped.get(name) ?? [];
    group.push(one);
    grouped.set(name, group);
  }
  return Object.fromEntries([...grouped].sort(([a], [b]) => a.localeCompare(b, "en"))
    .map(([name, values]) => [name, { count: values.length, cases_sha256: digest(JSON.stringify(values)) }]));
}
function constraints(domain: RecordedDomain | undefined, name: string): string | undefined {
  const parameters = domain?.declaration.functions[name];
  if (!parameters) return undefined;
  return JSON.stringify(Object.entries(parameters).sort(([a], [b]) => a.localeCompare(b, "en"))
    .map(([parameter, value]) => [parameter, { min: value.min ?? null, max: value.max ?? null,
      integer: value.integer ?? false, allowNaN: value.allowNaN ?? false }]));
}
export function completeRows(text: string, expected: number): string[] {
  const lines = text.trimEnd().split("\n");
  if (lines.pop() !== `done ${expected}` || lines.length !== expected) {
    throw new Error(`oracle not measured: expected all ${expected} rows and done`);
  }
  return lines;
}
export function validateSourcePlan(plan: Plan): void {
  if (plan.version === 1) return;
  if (plan.version !== 2 || !Array.isArray(plan.source_exports) ||
      plan.source_exports.some(name => typeof name !== "string" || !name) ||
      new Set(plan.source_exports).size !== plan.source_exports.length) {
    throw new Error("invalid source export inventory in oracle plan");
  }
  const expected = new Set(plan.source_exports);
  const reached = new Set<string>();
  for (const row of plan.cases) {
    const name = row.slice(0, row.indexOf(" "));
    if (!expected.has(name)) throw new Error(`oracle plan has an undeclared export ${name}`);
    reached.add(name);
  }
  for (const name of expected) {
    if (!reached.has(name)) throw new Error(`oracle plan lost or emptied source export ${name}`);
  }
}

export function addRecord(table: Table, plan: Plan, cpu: number[], delivered: number): Table {
  validateSourcePlan(plan);
  if (table.version !== 1 || plan.cases.length !== plan.case_count || plan.seed !== null || delivered !== plan.case_count) throw new Error("invalid recording schema");
  if (cpu.length !== 2 || cpu.some(n => !Number.isFinite(n) || n < 0 || n * 2 > oracleExecutionLimits(plan.source).cpuSeconds)) throw new Error("CPU budget needs at least twice both measured runs");
  const previous = table.rows.filter(row => row.source === plan.source && row.keys[plan.backend]);
  const domain = plan.input_domain;
  if (domain !== undefined && (!/^[0-9a-f]{32}$/.test(domain.identity) || domain.declaration?.version !== 1 ||
    !domain.declaration.functions || Object.keys(domain.declaration.functions).length === 0 ||
    Object.values(domain.declaration.functions).some(parameters => Object.keys(parameters).length === 0 ||
      Object.values(parameters).some(parameter => typeof parameter.reason !== "string" || !parameter.reason.trim())))) {
    throw new Error("invalid recorded domain schema");
  }
  const population = populations(plan.cases);
  for (const row of previous) {
    if (row.populations === undefined) {
      if ((row.count ?? 0) > plan.case_count || ((row.count ?? 0) > 0 && domain !== undefined &&
        row.cases_sha256 !== digest(JSON.stringify(plan.cases)))) {
        throw new Error("refusing to lower legacy recorded coverage; first re-record its unchanged population to establish function coverage");
      }
      continue;
    }
    for (const [name, old] of Object.entries(row.populations)) {
      if (old.count > (population[name]?.count ?? 0) &&
        (population[name] === undefined || constraints(domain, name) === undefined ||
          constraints(domain, name) === constraints(row.input_domain, name))) {
        throw new Error(`refusing to lower recorded coverage for ${name} without a change to its workload domain`);
      }
    }
  }
  const id = identity(plan), old = table.rows.find(row => row.source === id.source && row.signature === id.signature);
  const row: Row = { kind: "measured", ...id, keys: { ...old?.keys, ...id.keys },
    count: delivered, complete: true, populations: population,
    ...(domain === undefined ? {} : { input_domain: domain }) };
  return withRow(table, plan, row);
}
/** The table with `row` in place of its population's row, under `plan`'s generator; its plan budgets stay as they are. */
function withRow(table: Table, plan: Plan, row: Row): Table {
  return { version: 1, generator_version: plan.generator_version, generator_digest: plan.generator_digest, seed: null,
    rows: [...table.rows.filter(old => old.source !== row.source || old.signature !== row.signature), row], ...(table.unplanned ? { unplanned: table.unplanned } : {}) };
}
/** No count is claimed when a case passed its own bound. A measured row
 * cannot get worse through a recording pass. */
let nodeRevision:string|undefined;
/** Installer code authenticates acquisition, but cannot change runtime behavior. */
export function budgetProducerIdentity(runtime:ReturnType<typeof oracleIdentity>,packageContent:string):string{
  const {dependencyRecipeSha256:_installer,...recipe}=runtime;
  return digest(JSON.stringify({version:2,recipe,packageContent}));
}
/** A budget's provenance, given its entry: the Node, the producer and the policy it was measured under. */
function budgetRevision(entry:string):BudgetRevision{
  return {entry,node:nodeRevision??=createHash('sha256').update(readFileSync(process.platform==='linux'?'/proc/self/exe':process.execPath)).digest('hex'),
    producer:budgetProducerIdentity(oracleIdentity(oracleToolchainLocation()),installationRuntimeContent(fileURLToPath(new URL('../..',import.meta.url)))),
    policy:digest(readFileSync(new URL('./oracle-execution-policy.ts',import.meta.url),'utf8')+JSON.stringify({compileCpu:COMPILE_CPU_BOUND_SECONDS,compileResident:ORACLE_COMPILE_MEMORY_BYTES}))};
}
export function oracleBudgetRevision(root:string,source:string){
  const domain=join(root,fixtureOf(source),'case.domains.json');
  return budgetRevision(digest(JSON.stringify([readFileSync(join(root,source),'utf8'),existsSync(domain)?readFileSync(domain,'utf8'):null])));
}
/** Every regular file under `directory`, by its path from `root`, in order. */
function fixtureFiles(root:string,directory:string):string[]{
  return readdirSync(directory,{withFileTypes:true}).flatMap(entry=>{
    const path=join(directory,entry.name);
    return entry.isDirectory()?fixtureFiles(root,path):entry.isFile()?[relative(root,path)]:[];
  }).sort();
}
/**
 * A plan budget's provenance. Its planner planned nothing, so no source is
 * known: its entry is the digest of every file of its fixture, all the
 * planner reads, so a change to any of them plans it again.
 */
export function oracleUnplannedRevision(root:string,fixture:string):BudgetRevision{
  return budgetRevision(digest(JSON.stringify(fixtureFiles(root,join(root,fixture)).map(path=>[path,createHash('sha256').update(readFileSync(join(root,path))).digest('hex')]))));
}
/**
 * The table with `source`'s planner past its CPU bound on `backend`: the plan
 * budget of its fixture names that backend beside the others it names. An
 * unchanged budget keeps its original provenance, as a budget row does. A
 * population measured on that backend is refused as a regression, as a
 * budget row refuses one.
 */
export function addUnplanned(table:Table,root:string,source:string,backend:string,budget:OracleBudget&{phase:'plan'}):Table{
  const fixture=fixtureOf(source);
  if(table.rows.some(row=>row.source===source&&row.kind==='measured'&&row.keys[backend]))throw new CaseBudgetError(`REGRESSED oracle population: ${source} (${backend}) measured -> plan timeout`);
  const previous=table.unplanned?.find(one=>fixtureOf(one.source)===fixture),revision=oracleUnplannedRevision(root,fixture);
  const backends=[...new Set([...(previous?.source===source?previous.backends:[]),backend])].sort();
  const entry=previous?.source===source&&JSON.stringify(previous.revision)===JSON.stringify(revision)&&JSON.stringify(previous.budget)===JSON.stringify({...classifyBudget(budget),phase:'plan',outcome:'timeout'})?{...previous,backends}
    :{source,backends,budget:{...classifyBudget(budget),phase:'plan' as const,outcome:'timeout' as const},revision};
  return {...table,unplanned:[...(table.unplanned??[]).filter(one=>fixtureOf(one.source)!==fixture),entry].sort((a,b)=>a.source.localeCompare(b.source,'en'))};
}
/** The table with `source` planned on `backend` this time: its plan budget no longer names that backend, and goes when it names none. */
export function dropUnplanned(table:Table,source:string,backend:string):Table{
  if(!table.unplanned?.some(one=>one.source===source&&one.backends.includes(backend)))return table;
  const unplanned=table.unplanned.flatMap(one=>one.source!==source?[one]:one.backends.length===1?[]:[{...one,backends:one.backends.filter(name=>name!==backend)}]);
  const {unplanned:_previous,...rest}=table;
  return unplanned.length?{...rest,unplanned}:rest;
}
/**
 * The budget of runs that delivered every case within `bound` CPU seconds, but
 * at least one past the half of it a count needs: what each used, and no
 * count. A slower run could stop at the bound and lose cases.
 */
export function marginBudget(cpu:readonly number[],bound:number):MarginBudget{
  if(cpu.length!==2||cpu.some(seconds=>!Number.isFinite(seconds)||seconds<0||seconds>bound)||!cpu.some(seconds=>seconds*2>bound))
    throw new Error('not a margin measurement: two runs within the CPU bound, one past its half');
  const used=cpu.map(seconds=>Math.round(seconds*10)/10);
  return {phase:'execute',outcome:'margin',bound,signal:null,cpu_s:used,
    reason:`node used ${used[0]} and ${used[1]} s of its ${bound} s CPU bound; a count needs both runs within half of it (${bound/2} s)`};
}
export function addBudgetRecord(table:Table,plan:Plan,budget:RecordedBudget):Table{
  validateSourcePlan(plan);
  if(table.rows.some(row=>row.source===plan.source&&row.kind==='measured'&&row.keys[plan.backend]))throw new CaseBudgetError('REGRESSED oracle population: '+plan.source+' measured -> '+budget.outcome);
  let row:Row={...identity(plan),kind:'budget',budget:classifyBudget(budget),source_digest:plan.source_digest,revision:oracleBudgetRevision(plan.repository_root??process.cwd(),plan.source),
    ...(plan.input_domain?{input_domain:plan.input_domain}:{})};
  const previous=table.rows.find(one=>one.source===row.source&&one.signature===row.signature);
  row.keys={...previous?.keys,...row.keys};
  // An unchanged recorded defect keeps its original provenance.
  if(previous?.kind==='budget'&&JSON.stringify(previous.revision)===JSON.stringify(row.revision)&&JSON.stringify(previous.budget)===JSON.stringify(row.budget))row={...previous,keys:row.keys};
  return withRow(table,plan,row);
}

export function noOracleRecord(plan: Plan, reason: string): Row {
  validateSourcePlan(plan);
  if (plan.case_count !== 0 || plan.cases.length !== 0 || !plan.source_digest || !reason) throw new Error("no-oracle requires an explicit empty source identity and reason");
  return { kind: "no-oracle", ...identity(plan), source_digest: plan.source_digest, reason,
    ...(plan.input_domain === undefined ? {} : { input_domain: plan.input_domain }) };
}
/**
 * A whole program's row: a population of no cases, and what node answered for
 * it, identical in both measured runs (tooling/differential/src/whole_program.rs).
 */
export function addProgramRecord(table: Table, plan: Plan, cpu: number[], answer: ProgramAnswer): Table {
  validateSourcePlan(plan);
  if (table.version !== 1 || plan.case_count !== 0 || plan.cases.length !== 0 || plan.seed !== null || !plan.source_digest) throw new Error("a program row records a whole program: a population of no cases, with its source identity");
  if (cpu.length !== 2 || cpu.some(n => !Number.isFinite(n) || n < 0 || n * 2 > oracleExecutionLimits(plan.source).cpuSeconds)) throw new Error("CPU budget needs at least twice both measured runs");
  if (!/^[0-9a-f]{64}$/.test(answer.stdout_sha256) || !Number.isSafeInteger(answer.stdout_bytes) || answer.stdout_bytes < 0
    || !Number.isSafeInteger(answer.exit_code) || answer.exit_code < 0 || answer.exit_code > 255) throw new Error("invalid whole-program answer");
  const id = identity(plan), old = table.rows.find(row => row.source === id.source && row.signature === id.signature);
  if (old?.kind === "program" && old.source_digest === plan.source_digest
    && (old.stdout_sha256 !== answer.stdout_sha256 || old.stdout_bytes !== answer.stdout_bytes || old.exit_code !== answer.exit_code)) {
    throw new Error(`node answers ${plan.source} differently on ${plan.backend} than its recorded program row: one whole program has one answer`);
  }
  const row: Row = { kind: "program", ...id, keys: { ...old?.keys, ...id.keys }, source_digest: plan.source_digest,
    stdout_sha256: answer.stdout_sha256, stdout_bytes: answer.stdout_bytes, exit_code: answer.exit_code };
  return withRow(table, plan, row);
}
function addNoOracle(table: Table, plan: Plan, reason: string): Table {
  const row = noOracleRecord(plan, reason), old = table.rows.find(r => r.source === row.source && r.signature === row.signature);
  row.keys = { ...old?.keys, ...row.keys };
  return withRow(table, plan, row);
}
/**
 * Plan every fixture's population on each backend: its oracle-plan run, the
 * case's compile, held as a program-oracles worker holds it
 * (runOraclePlanner): its CPU bound on every process, and the shared activity
 * guard. Past its bound it planned nothing: a plan budget for the entry it
 * named first. A planner that fails, goes silent or runs away, or passes its
 * bound before it names its entry, is a failure with what it said, and the
 * recording holds on it.
 */
export async function planAll(binary: string, root: string, evidence: string, rc = false, only?: string, named?: string[], limits?: OraclePlannerLimits, env = process.env) {
  mkdirSync(evidence, { recursive: true });
  // The fixture each project plans, which the entry a plan budget names is one of.
  const fixtures = new Map<string, string>();
  const configs = named ? named.map(name => {
    const config = fixtureConfig(root, evidence, name);
    fixtures.set(config, relative(root, resolve(root, name.replace(/\/tsconfig\.json$/, ""))).replaceAll("\\", "/"));
    return config;
  }) : readdirSync(join(root, "tests/programs"), { withFileTypes: true })
    .filter(e => e.isDirectory() && !["invalid", "unsupported"].includes(e.name))
    .map(e => { const config = join(root, "tests/programs", e.name, "tsconfig.json"); fixtures.set(config, `tests/programs/${e.name}`); return config; }).filter(existsSync);
  for (const name of named ? [] : readdirSync(join(root, "benchmarks/cases"))) {
    const dir = join(root, "benchmarks/cases", name);
    if (!existsSync(join(dir, "case.ts"))) continue;
    if (existsSync(join(dir, "tsconfig.json"))) { configs.push(join(dir, "tsconfig.json")); fixtures.set(join(dir, "tsconfig.json"), `benchmarks/cases/${name}`); }
    else {
      const config = generatedBenchmarkProject(evidence, root, name);
      configs.push(config); fixtures.set(config, `benchmarks/cases/${name}`);
    }
  }
  if (only) {
    const selected = configs.filter(config => config === resolve(root, only));
    if (selected.length !== 1) throw new Error(`unknown project ${only}`);
    configs.splice(0, configs.length, ...selected);
  }
  const path = join(evidence, "plans.json");
  const manifest: Manifest & { completed?: { normal: number; rc: number }; binary_sha256?: string; config_list_digest?: string } = existsSync(path) ? json(path) : { version: 1, plans: [], failures: [] };
  const binaryHash = createHash("sha256").update(readFileSync(binary)).digest("hex");
  if (manifest.binary_sha256 && manifest.binary_sha256 !== binaryHash) throw new Error("plan compiler changed; use fresh evidence");
  manifest.binary_sha256 = binaryHash;
  const configHash = digest(JSON.stringify(configs.sort()));
  if (manifest.config_list_digest && manifest.config_list_digest !== configHash) throw new Error("project list changed; use fresh evidence");
  manifest.config_list_digest = configHash;
  manifest.completed ??= { normal: Math.floor((manifest.plans.length + manifest.failures.length + (manifest.unplanned?.length ?? 0)) / 4), rc: 0 };
  const mode = rc ? "rc" : "normal";
  const backends = rc ? ["c", "llvm"] : ["c", "llvm", "jvm"];
  const ordered = configs.sort();
  for (let at = manifest.completed[mode]; at < ordered.length; at++) {
    const config = ordered[at]!;
    // Two captures form one bounded phase, inside the recording's
    // reservation; backend order in the manifest stays deterministic.
    for (let first = 0; first < backends.length; first += 2) {
      const results = await Promise.all(backends.slice(first, first + 2).map(async (backend): Promise<{ backend: string; plan?: Plan; budget?: OracleBudget & { phase: "plan" }; source?: string; error?: string }> => {
        try {
          const planned = await runOraclePlanner(binary, [config], { cwd: root, env: { ...env, NTS_BACKEND: backend, NTS_CHECKERS: "1", NTS_RC: rc ? "1" : "0" }, limits });
          if ("plan" in planned) return { backend, plan: JSON.parse(planned.plan) as Plan };
          // A budget is for the entry its planner named before its bound.
          if (!planned.entry) return { backend, error: `oracle planner passed its CPU bound before it named its entry: ${planned.budget.reason}` };
          if (!planned.entry.source) return { backend, error: `oracle planner passed its CPU bound planning ${planned.entry.entry}, which is no fixture's entry: ${planned.budget.reason}` };
          return { backend, budget: planned.budget, source: planned.entry.source };
        } catch (error) {
          return { backend, error: String(error) };
        }
      }));
      for (const result of results) {
        if (result.plan) {
          const plan = result.plan;
          plan.repository_root = root;
          if (![1, 2].includes(plan.version) || !plan.source || plan.cases.length !== plan.case_count) throw new Error(`invalid plan for ${config}`);
          validateSourcePlan(plan);
          if (named && !named.some(name => plan.source.startsWith(relative(root, resolve(root, name.replace(/\/tsconfig\.json$/, ""))).replaceAll("\\", "/") + "/"))) throw new Error(`planner returned an unrequested source: ${plan.source}`);
          manifest.plans.push(plan);
          console.log("plan", result.backend, plan.source, plan.case_count);
        } else if (result.budget && result.source) {
          if (fixtureOf(result.source) !== fixtures.get(config)) throw new Error(`planner named another fixture's entry: ${result.source} for ${config}`);
          (manifest.unplanned ??= []).push({ config, source: result.source, backend: result.backend, budget: result.budget, repository_root: root });
          console.log("plan budget", result.backend, result.source, result.budget.reason);
        } else {
          manifest.failures.push({ config, backend: result.backend, error: result.error! });
          console.log("plan unavailable", result.backend, config, result.error!.split("\n", 1)[0]);
        }
      }
    }
    manifest.completed[mode] = at + 1;
    if ((at + 1) % 16 === 0 || at + 1 === ordered.length) atomic(path, manifest);
  }
}
/** How much of a failed child's stderr its failure file keeps: its end, where V8 and node say why a process stopped. */
export const STDERR_TAIL_BYTES = 4096;

/**
 * An oracle run that failed, and the end of the failing child's stderr, which
 * its failure file keeps beside the failure's own words: a signal alone says
 * that a process stopped, not why.
 */
export class OracleRunFailure extends Error {
  readonly failure: Error;
  readonly stderrTail: string;
  constructor(failure: Error, stderrTail: string) {
    super(failure.message, { cause: failure });
    this.name = "OracleRunFailure";
    this.failure = failure;
    this.stderrTail = stderrTail;
  }
}

/** The end of a child's kept stderr, whole lines only, or "" when it said nothing. */
export function stderrTail(file: string, bytes = STDERR_TAIL_BYTES): string {
  if (!existsSync(file)) return "";
  const text = readFileSync(file, "utf8");
  if (text.length <= bytes) return text.trim();
  const end = text.slice(-bytes);
  return end.slice(end.indexOf("\n") + 1).trim();
}

/** What a failure file says: the failure, then the end of the failing child's stderr. */
export function failureText(failure: Error, tail: string): string {
  return tail ? `${failure.message}\n\nThe end of the child's stderr:\n${tail}\n` : `${failure.message}\n`;
}

/**
 * One arm's run of a driver's oracle, with its execution and what it printed
 * kept in `dir`. A run its oracle cannot vouch for measured nothing (`proven`
 * throws), one stopped at its own bound is that bound's budget, and any other
 * unfinished run measured nothing. Each failure carries the end of the
 * child's stderr.
 */
/**
 * One supervised oracle run, its evidence kept beside it. A per-call driver
 * must exit 0; a whole program's status is its answer (`anyStatus`), so only
 * a signal or a supervisor stop makes it unmeasured. Returns the exit status.
 */
export async function runOracleArm(dir: string, arm: number, command: string, args: string[],
  options: { source: string; env: NodeJS.ProcessEnv; limits?: OracleLimits; anyStatus?: boolean }, proven: () => void = () => {}): Promise<number> {
  const stderr = join(dir, `${arm}.stderr`);
  try {
    // The resident owner and CPU supervisor prove a case's budget stop.
    // An unproven signal never supplies a count, even after a done row.
    const execution = await runOracleCommand(command, args, options);
    atomic(join(dir, `${arm}.execution.json`), execution);
    writeFileSync(join(dir, `${arm}.stdout`), Buffer.from(execution.stdoutHex, "hex"));
    writeFileSync(stderr, Buffer.from(execution.stderrHex, "hex"));
    proven();
    if (execution.budget) throw new OracleBudgetError(execution.budget);
    const run = execution.run;
    if (run.error || run.hung || run.runaway || typeof run.status !== "number" || (!options.anyStatus && run.status !== 0)) throw new ToolingInstrumentError('tooling-setup', `oracle not measured: ${options.source}: ${run.hung ?? run.runaway ?? run.error ?? run.signal ?? run.status}`);
    return run.status;
  } catch (error) {
    throw new OracleRunFailure(error instanceof Error ? error : new Error(String(error)), stderrTail(stderr));
  }
}

/** One run of a plan's driver, as the recorder sees it. */
type Arm = { results: string; stdout: Buffer; status: number; cpu: number };
/**
 * Run `plan`'s driver twice, each under its own prepared image, with a CPU
 * stamp at every line it emits; `read` turns each run into its answer. A run
 * goes where the gate runs an oracle, anywhere in the job's mask: the margin
 * asks whether a slower run there could reach the bound, so a quiet fast core
 * would only make the recorder more optimistic than the gate, and what a
 * process used in CPU seconds needs no core to itself.
 */
async function measureArms(plan: Plan, evidence: string, identity: string, preparation: OraclePreparation[] | undefined, anyStatus: boolean): Promise<Arm[]> {
  const dir = join(evidence, identity);
  mkdirSync(dir, { recursive: true });
  const original = "function emit(line) { writeSync(resultsFd, line); }";
  if (!plan.driver.includes(original)) throw new Error("driver timing hook no longer matches");
  const driver = plan.driver.replace(original, 'const cpuFd = openSync(process.env.NTS_CPU_EVENTS,"w");\nfunction emit(line) { writeSync(resultsFd,line); const u=process.cpuUsage(); writeSync(cpuFd,JSON.stringify({line,cpu_us:u.user+u.system})+"\\n"); }');
  const script = join(dir, "driver.mjs");
  writeFileSync(script, driver);
  const arms: Arm[] = [];
  for (const arm of [0, 1]) {
    const results = join(dir, `${arm}.results`), timings = join(dir, `${arm}.cpu.jsonl`);
    writeFileSync(results, "");
    const selected=preparation?.[arm];
    const snapshotOwner=preparedOracle(selected,'oracle preparation');
    let prepared:ReturnType<typeof oracleExecution>|undefined;
    const finish=()=>{const result=finishOracleSnapshot(snapshotOwner);if(!result.ready)throw new ToolingInstrumentError('tooling-setup',result.why);};
    try{
    const oracle=prepared=oracleExecution(snapshotOwner,script);
    atomic(join(dir, `${arm}.oracle.json`), prepared);
    const env: NodeJS.ProcessEnv = { ...process.env, ...prepared.env, NTS_DIFF_RESULTS: results, NTS_CPU_EVENTS: timings, NO_COLOR: "1" };
    delete env.FORCE_COLOR; delete env.CLICOLOR_FORCE;
    const status = await runOracleArm(dir, arm, process.execPath, [...prepared.args, script], {source:plan.source,env,anyStatus}, () => {
      finish();
      const loader=oracleLoaderReady(oracle);
      if(!loader.ready)throw new Error(`oracle not measured: ${plan.source}: ${loader.why}`);
    });
    const stamps = readFileSync(timings, "utf8").trimEnd().split("\n").map(line => JSON.parse(line));
    arms.push({ results: readFileSync(results, "utf8"), stdout: readFileSync(join(dir, `${arm}.stdout`)), status, cpu: stamps.at(-1).cpu_us / 1e6 });
    }finally{try{finish();}finally{if(prepared)closeOracleExecution(prepared);}}
  }
  return arms;
}

async function measureDriver(plan: Plan, evidence: string, identity: string, preparation?:OraclePreparation[]) {
  const arms = await measureArms(plan, evidence, identity, preparation, false);
  for (const arm of arms) if (arm.results !== arms[0]!.results) throw new Error(`unstable oracle: ${plan.source}`);
  return { cpu: arms.map(arm => arm.cpu), count: completeRows(arms[0]!.results, plan.case_count).length };
}

/**
 * A whole program's answer: what it printed and how it ended, the same in
 * both runs, with the driver's own `exit` line agreeing with the status.
 */
async function measureProgram(plan: Plan, evidence: string, identity: string, preparation?:OraclePreparation[]) {
  const arms = await measureArms(plan, evidence, identity, preparation, true);
  return { cpu: arms.map(arm => arm.cpu), answer: programAnswerOf(plan.source, arms) };
}

/** The one answer two runs of a whole program gave, or why it is not one. */
export function programAnswerOf(source: string, arms: readonly { results: string; stdout: Buffer; status: number }[]): ProgramAnswer {
  const answers = arms.map(arm => {
    if (arm.results.trimEnd().split("\n").at(-1) !== `exit ${arm.status}`) throw new Error(`oracle not measured: ${source}: the whole-program driver ended with status ${arm.status} but wrote ${JSON.stringify(arm.results)}`);
    return { stdout_sha256: createHash("sha256").update(arm.stdout).digest("hex"), stdout_bytes: arm.stdout.length, exit_code: arm.status };
  });
  if (answers.length !== 2 || JSON.stringify(answers[0]) !== JSON.stringify(answers[1])) throw new Error(`unstable oracle: ${source}: a whole program answered differently in its two runs`);
  return answers[0]!;
}
export async function recordAll(evidence: string, output: string, measure = measureDriver, measureWhole = measureProgram) {
  const manifest = json(join(evidence, "plans.json")) as Manifest;
  let table: Table = existsSync(output) ? json(output) : { version: 1, rows: [] };
  const measured = new Map<string, { cpu: number[]; count: number }>();
  const programs = new Map<string, { cpu: number[]; answer: ProgramAnswer }>();
  const failed = new Map<string, Error>();
  const exceptions = new Set<string>();
  const findings: { source: string; backend: string; driver_sha256: string; outcome: 'timeout'|'memory-cap'|'margin'|'not-measured'; error: string; detail: string }[] = [];
  let preparations:Record<string,OraclePreparation>|undefined;
  if(measure===measureDriver){
    const exempt=(plan:Plan)=>table.rows.some(row=>row.kind==="no-oracle"&&row.source===plan.source&&row.keys[plan.backend]===plan.case_key&&row.source_digest===plan.source_digest&&plan.case_count===0);
    const unique=new Map(manifest.plans.filter(plan=>!exempt(plan)).map(plan=>[digest(plan.driver),plan]));
    const requests=[...unique].flatMap(([identity,plan])=>[0,1].map(arm=>({key:identity+':'+arm,options:{entry:plan.entry,project:plan.tsconfig,directory:join(evidence,identity,`${arm}.emit`)}})));
    preparations=await prepareOracles(requests,{directory:join(evidence,'preparation'),toolchain:oracleToolchainLocation(),workers:1,env:process.env,memoryBytes:ORACLE_COMPILE_MEMORY_BYTES,report:message=>console.error(message)});
  }
  for (const plan of manifest.plans) {
    const identity = digest(plan.driver);
    const exception = table.rows.find(row => row.kind === "no-oracle" && row.source === plan.source && row.keys[plan.backend] === plan.case_key && row.source_digest === plan.source_digest && plan.case_count === 0);
    if (exception) { exceptions.add(identity); console.log("no-oracle", plan.source, exception.reason); continue; }
    let measurement = measured.get(identity), margin: MarginBudget | undefined;
    try {
      if (failed.has(identity)) throw failed.get(identity);
      // A launch row (its launch.json, read whole by its one owner) is a whole
      // program by construction, whatever its metric: it plans no cases.
      if (launchMarkerOf(plan.repository_root ?? process.cwd(), plan.source) && plan.case_count !== 0) throw new Error(`oracle not measured: ${plan.source} plans ${plan.case_count} cases, but its launch.json makes it a launch row, whose case.ts is a whole program with no exported workload (tooling/bench/launch-marker.ts)`);
      // A population of no cases is a whole program: node's answer, the same
      // in both runs, is its record (tooling/differential/src/whole_program.rs).
      if (plan.case_count === 0) {
        let program = programs.get(identity);
        if (program === undefined) {
          program = await measureWhole(plan, evidence, identity, preparations?[preparations[identity+':0']!,preparations[identity+':1']!]:undefined);
          programs.set(identity, program);
        }
        const bound = oracleExecutionLimits(plan.source).cpuSeconds;
        if (program.cpu.some(seconds => seconds * 2 > bound)) margin = marginBudget(program.cpu, bound);
        else {
          table = addProgramRecord(table, plan, program.cpu, program.answer);
          console.log("program", plan.backend, plan.source, program.answer.exit_code, program.answer.stdout_bytes, program.cpu);
        }
      } else {
        if (measurement === undefined) {
          measurement = await measure(plan, evidence, identity, preparations?[preparations[identity+':0']!,preparations[identity+':1']!]:undefined);
          measured.set(identity, measurement);
        }
        // Every case delivered within the bound, but a run past half of it: a
        // margin row, which names what each run used and holds no count.
        const bound = oracleExecutionLimits(plan.source).cpuSeconds;
        if (measurement.count === plan.case_count && measurement.cpu.some(seconds => seconds * 2 > bound)) margin = marginBudget(measurement.cpu, bound);
        else {
          table = addRecord(table, plan, measurement.cpu, measurement.count);
          console.log("recorded", plan.backend, plan.source, measurement.count, measurement.cpu);
        }
      }
    } catch (error) {
      const run = error instanceof OracleRunFailure ? error : undefined;
      const failure = run ? run.failure : error instanceof Error ? error : new Error(String(error));
      const message = failure.message.split(/\r?\n/,1)[0]!.slice(0,280);
      const detail=join(evidence,identity,'failure.txt');
      if(!failed.has(identity)){mkdirSync(dirname(detail),{recursive:true});writeFileSync(detail,failureText(failure,run?.stderrTail??''));}
      failed.set(identity, failure);
      const budget=failure instanceof OracleBudgetError?failure.budget:failure instanceof OracleCompileBudgetError
        ?failure.budget:undefined;
      const outcome=budget?.outcome??'not-measured';
      if(budget)table=addBudgetRecord(table,plan,budget);
      findings.push({ source: plan.source, backend: plan.backend, driver_sha256: identity, outcome, error: message, detail });
      console.log(outcome==='not-measured'?'NOT MEASURED':outcome.toUpperCase(),plan.backend,plan.source,message,`(full error: ${detail})`);
    }
    // Outside the measurement's catch, as a budget is: a population measured
    // before is refused as a regression, never read as not measured.
    if (margin) {
      table = addBudgetRecord(table, plan, margin);
      findings.push({ source: plan.source, backend: plan.backend, driver_sha256: identity, outcome: "margin", error: margin.reason, detail: join(evidence, "measurement-summary.json") });
      console.log("MARGIN", plan.backend, plan.source, margin.reason);
    }
  }

  // A planner past its CPU bound planned nothing on that backend: its entry's
  // plan budget names the backend. A backend planned this time leaves it.
  for (const plan of manifest.plans) table = dropUnplanned(table, plan.source, plan.backend);
  for (const one of manifest.unplanned ?? []) {
    table = addUnplanned(table, one.repository_root, one.source, one.backend, one.budget);
    console.log("PLAN BUDGET", one.backend, one.source, one.budget.reason);
  }
  const summary = { complete_unique_drivers: measured.size, failed_unique_drivers: failed.size, unplanned: manifest.unplanned ?? [],
    recorded_populations: table.rows.filter(row => row.kind === "measured").length, recorded_programs: table.rows.filter(row => row.kind === "program").length, no_oracle_unique_drivers: exceptions.size,
    worst_node_cpu_s_to_done: Math.max(0, ...[...measured.values()].flatMap(m => m.cpu)), findings,
    preparation_failures: manifest.failures, measurements: Object.fromEntries(measured), programs: Object.fromEntries(programs) };
  const summaryPath=join(evidence,"measurement-summary.json");
  atomic(summaryPath, summary);
  const {findings:_findings,preparation_failures:_preparationFailures,measurements:_measurements,programs:_programs,unplanned:_unplanned,...counts}=summary;
  console.log(JSON.stringify({...counts,failed_populations:findings.length,preparation_failures:manifest.failures.length,plan_budgets:(manifest.unplanned??[]).length,summary:summaryPath}));
  if (findings.some(finding=>finding.outcome==='not-measured') || manifest.failures.length) throw new ToolingInstrumentError('tooling-setup',"recording incomplete; review every not-measured project before submitting; "+summaryPath);
  writeTable(output, table);
}

export function fixtureConfig(root: string, evidence: string, name: string): string {
  const directory = resolve(root, name.replace(/\/tsconfig\.json$/, ""));
  const logical = relative(root, directory).replaceAll("\\", "/");
  if (!/^(tests\/programs|benchmarks\/cases)\/[^/]+$/.test(logical)) throw new Error(`not a named fixture: ${name}`);
  const config = join(directory, "tsconfig.json");
  if (existsSync(config)) return config;
  if (!logical.startsWith("benchmarks/cases/") || !existsSync(join(directory, "case.ts"))) throw new Error(`missing fixture tsconfig: ${name}`);
  return generatedBenchmarkProject(evidence, root, logical.split("/").at(-1)!);
}

const ORACLE_ENTRY = {entry:import.meta.url};
const PLANNING_KEY = "record-oracles-plan";
const entryOptions = () => oracleCommandOptions(process.env,{CARGO_BUILD_JOBS:'integer',NTS_CPU_EVENTS:'text',NTS_ORACLE_PLAN_BIN:'text'});

async function planNamed(root: string, cache: string, evidence: string, names: string[], env: NodeJS.ProcessEnv) {
  let binary = env.NTS_ORACLE_PLAN_BIN;
  if (!binary) {
    // The build's temporary is its own: inside a canonical context, in the
    // run's registered temporary and registered there (childTemporary).
    const temporary = childTemporary({ ...env, CARGO_BUILD_JOBS: env.CARGO_BUILD_JOBS ?? "4" }, join(cache, "tmp"), "plan-build-");
    const build = spawnSync("sh", ["-c", 'ulimit -c 0; exec nice -n 19 taskset -c 0-3,6-31 "$1" "$2" build --profile nts-dev -p nts-differential --bin oracle-plan',"oracle-plan-build",process.execPath,CARGO_OWNER], {
      cwd: root, stdio: "inherit", env: temporary.env,
    });
    rmSync(temporary.dir, { recursive: true, force: true });
    if (build.status !== 0) throw new Error("building the fixture planner failed");
    binary = join(root, "target/nts-dev/oracle-plan");
  }
  await planAll(resolve(binary), root, evidence, false, undefined, names, undefined, env);
  await planAll(resolve(binary), root, evidence, true, undefined, names, undefined, env);
}

async function recordNamed(names: string[]) {
  setPriority(process.pid, 19);
  if (process.platform === "linux") {
    const mask = spawnSync("taskset", ["-pc", "0-3,6-31", String(process.pid)], { encoding: "utf8" });
    if (mask.status !== 0) throw new Error(`cannot restrict recorder affinity: ${mask.stderr}`);
  }
  const git = spawnSync("git", gitArguments(["rev-parse", "--show-toplevel"]), { encoding: "utf8" });
  if (git.status !== 0) throw new Error("record named fixtures from their repository checkout");
  const root = git.stdout.trim();
  const cache = join(homedir(), ".cache/nts-oracle-record");
  mkdirSync(cache, { recursive: true });
  const evidence = mkdtempSync(join(cache, "run-"));
  console.log(`oracle evidence: ${evidence}`);
  names = [...new Set(names)].sort();
  for (const name of names) fixtureConfig(root, evidence, name);
  const planning = await admitJob({ key: PLANNING_KEY, what: `record-oracles plan ${names.join(" ")}` });
  let prepared = process.env;
  try {
    await withPreparedOracle(async env => {
      await planNamed(root, cache, evidence, names, env);
      prepared = env;
    }, { ...ORACLE_ENTRY, admissionScope: "setup", owned: entryOptions() });
  } finally {
    try { planning.release(); } finally { await planning.closed; }
  }
  const manifest = json(join(evidence, "plans.json")) as Manifest, plans = manifest.plans;
  const selected = new Set(plans.map(plan => plan.source));
  // An entry whose planner ran past its bound planned no population: its plan budget publishes its fixture.
  const fixtures = new Set([...[...selected].map(fixtureOf), ...(manifest.unplanned ?? []).map(one => fixtureOf(one.source))]);
  const before = readRecords(root);
  const originalHeader = readFileSync(join(root, GENERATOR));
  const original = new Map([...fixtures].map(fixture => {
    const path = join(root, recordPath(fixture));
    return [fixture, existsSync(path) ? readFileSync(path) : null] as const;
  }));
  // A flat file is a private interchange value in the evidence directory.
  // Only the selected fixture records are published to the authority.
  const stage = join(evidence, "recorded-table.json");
  writeTable(stage, before);
  const script = fileURLToPath(import.meta.url);
  // Recording takes its own place in the machine's line: it records answers,
  // counts and CPU seconds, none of which needs the measurement CPUs. Pass the
  // seal on without the expired planning token, preserving any live admission
  // from our caller.
  const measure = spawnSync(process.execPath, [fileURLToPath(new URL("../gate/admit.ts", import.meta.url)), "--key", "record-oracles",
    "--what", `record-oracles ${names.join(" ")}`, "--", process.execPath, script, "record", evidence, stage], {
    cwd: root, stdio: "inherit", env: { ...prepared, [JOB_ENV]: process.env[JOB_ENV] },
  });
  if (measure.status !== 0) throw new Error(`recording refused; checked-in records unchanged; evidence: ${evidence}`);
  const identities = new Set(plans.map(plan => `${plan.source}\0${identity(plan).signature}`));
  if (!readFileSync(join(root, GENERATOR)).equals(originalHeader)) throw new Error(`generator header changed during recording; nothing published; evidence: ${evidence}`);
  for (const [fixture, bytes] of original) {
    const path = join(root, recordPath(fixture));
    if (bytes === null ? existsSync(path) : !existsSync(path) || !readFileSync(path).equals(bytes)) {
      throw new Error(`fixture record changed during recording: ${fixture}; nothing published; evidence: ${evidence}`);
    }
  }
  const recorded = parseLegacyTable(json(stage));
  const unplanned = [...(before.unplanned ?? []).filter(one => !fixtures.has(fixtureOf(one.source))), ...(recorded.unplanned ?? []).filter(one => fixtures.has(fixtureOf(one.source)))];
  const { unplanned: _recorded, ...header } = recorded;
  const result = { ...header, rows: [...before.rows.filter(row => !selected.has(row.source)), ...recorded.rows.filter(row => identities.has(`${row.source}\0${row.signature}`))],
    ...(unplanned.length ? { unplanned } : {}) };
  writeRecords(root, result, fixtures);
  console.log(`recorded ${names.length} named fixture(s), ${selected.size} source(s); evidence: ${evidence}`);
}
async function main() {
  const arguments_ = process.argv.slice(2);
  const [mode, first, second, third, fourth] = arguments_;
  const named = /^(tests\/programs|benchmarks\/cases)\//.test(mode ?? "");
  if (["plan", "plan-rc", "record"].includes(mode!)) {
    await withPreparedOracle(()=>{}, { ...ORACLE_ENTRY, ambient:true, admissionScope:"setup", owned:entryOptions() });
  }
  if (named) await recordNamed(arguments_);
  else if (["plan", "plan-rc"].includes(mode!) && first && second && third) {
    await admitJob({ key: PLANNING_KEY, what: `record-oracles ${mode}` });
    await planAll(resolve(first), resolve(second), resolve(third), mode === "plan-rc", fourth?.replace(/^--only=/, ""));
  }
  else if (mode === "no-oracle" && first && second && third && fourth) {
    const manifest = json(join(resolve(first), "plans.json")) as Manifest;
    const output = resolve(second), table: Table = existsSync(output) ? json(output) : { version: 1, rows: [] };
    const plans = manifest.plans.filter(plan => plan.source === third);
    if (!plans.length) throw new Error(`unknown fixture ${third}`);
    let updated = table;
    for (const plan of plans) updated = addNoOracle(updated, plan, fourth);
    writeTable(output, updated);
  }
  else if (mode === "record" && first && second) await recordAll(resolve(first), resolve(second));
  else throw new Error("usage: record-oracles.ts plan|plan-rc <oracle-plan binary> <fixture root> <evidence dir> [--only=<config>] | record <evidence dir> <count table> | no-oracle <evidence dir> <table> <source> <reason>");
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(error => { if(isCommandExit(error))throw error;if(error instanceof ToolingInstrumentError)publishToolingFailure(error);else publishPressure(error);console.error(error);process.exitCode=1; });
}
