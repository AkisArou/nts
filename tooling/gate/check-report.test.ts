import {testEnvironment} from "./test-environment.ts";
import type { CheckCounts, CheckReport } from "../differential/check-report-types.ts";
type MeasuredReport = Omit<CheckReport, "status" | "version" | "counts" | "oracle"> & {
  status: string; version: number; counts: CheckCounts; oracle: NonNullable<CheckReport["oracle"]>;
};
import assert from "node:assert/strict";
import test from "node:test";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import {
  checkArguments, consumerExit, decodeCheck, formatFromHelp, Outcome, parseJsonReport, projectCheck,
} from "../differential/check-report.ts";

function report(status = "agrees", overrides: Partial<CheckCounts> = {}): MeasuredReport {
  return {
    version: 1, status,
    counts: {
      functions: 1, expected: 2, compared: 2, unavailable: 0,
      runtime_declined: 0, timeouts: 0, approximated: 0, disagreements: 0, aborts: 0,
      ...overrides,
    },
    oracle: { expected: 2, received: 2, complete: true },
    refusals: [], disagreements: [], aborts: [], error: null,
  };
}

test("structured fields decide agreement independently of surrounding prose", () => {
  const value = report("disagrees", { disagreements: 1 });
  value.disagreements.push({ compiled: "f 0 1", node: "f 0 2" });
  const decoded = decodeCheck("json-v1", 1, JSON.stringify(value), "agreed on every case\n");
  assert.equal(decoded.outcome, Outcome.DISAGREES);
  assert.deepEqual(decoded.answers, ["  nts  f 0 1", "  node f 0 2"]);
  assert.throws(() => decodeCheck("json-v1", 0, "checked 2 cases across 1 function(s)\nagreed on every case\n"));
  value.status = "agrees";
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify(value)), /contradicts/);
});

test("all unavailable bindings stay separate from a runtime-only total decline", () => {
  const unavailable = report("all_unavailable", { compared: 0, unavailable: 2 });
  const first = decodeCheck("json-v1", 0, JSON.stringify(unavailable));
  assert.equal(first.outcome, Outcome.UNAVAILABLE);
  assert.equal(first.checked, 0);
  assert.equal(first.expected, 2);
  assert.equal(first.unavailable, 2);
  const declined = report("all_declined", { compared: 0, runtime_declined: 2 });
  assert.equal(decodeCheck("json-v1", 1, JSON.stringify(declined)).outcome, Outcome.ALL_DECLINED);
  unavailable.counts.unavailable = 0;
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify(unavailable)), /contradicts/);
});

test("a missing population, malformed schema or incomplete oracle fails closed", () => {
  assert.throws(() => decodeCheck("json-v1", 0, ""));
  assert.throws(() => parseJsonReport({}.toString(), 0));
  const value = report();
  const { oracle: _oracle, ...missingOracle } = value;
  assert.throws(() => parseJsonReport(JSON.stringify(missingOracle), 0), /fields/);
  const version = { ...report(), version: 3 };
  assert.throws(() => parseJsonReport(JSON.stringify(version), 0), /version/);
  const incomplete = report();
  incomplete.oracle.received = 1;
  assert.throws(() => parseJsonReport(JSON.stringify(incomplete), 0), /completion/);
  const empty = report("not_measured", { expected: 0, compared: 0 });
  empty.oracle = { expected: 0, received: 0, complete: true };
  assert.throws(() => parseJsonReport(JSON.stringify(empty), 1), /empty population/);
});

test("version two liveness is explicit and complete results retain their record identity", async () => {
  const {runCheck,runConsumer}=await import('../differential/check-command.ts');
  const {checkOutcome}=await import('../differential/check-report.ts');
  const complete = report();
  assert.deepEqual(checkOutcome('json-v1', 0, JSON.stringify({...complete,version:2,incomplete:[]})),
    checkOutcome('json-v1', 0, JSON.stringify(complete)));
  for (const kind of ['hung','runaway'] as const) {
    const value = {...report('not_measured',{compared:1,timeouts:1}),version:2,
      incomplete:[{kind,reason:'owned child stopped',case_index:1}]};
    const run = async (_binary: string,args: readonly string[]) => ({status:args[0]==='--help'?0:1,signal:null,
      out:'',stdout:args[0]==='--help'?'  check        compile, run, and compare against node (--json)\n':JSON.stringify(value),stderr:'',elapsedMs:0});
    const held = await runCheck('v2-fixture','project',{run,env:{}});
    assert.equal(held.incomplete?.kind,kind);
    const bad = {...value,incomplete:[{...value.incomplete[0],kind:'unknown'}]};
    assert.throws(()=>parseJsonReport(JSON.stringify(bad),1),/unknown supervisor/);
    value.status='disagrees';value.counts.disagreements=1;
    value.disagreements=[{compiled:'f 0 1',node:'f 0 2'}];
    const red = await runConsumer('v2-fixture','project','program',{run,env:{}});
    assert.equal(red.exitCode,1);assert.equal(red.incomplete,undefined);assert.equal(red.record.report?.incomplete?.[0]?.kind,kind);
    assert.match(red.record.first,/owned child stopped/);
  }
});

test("a pending source's supervisor stop is held as a recorded one's is, not judged", async () => {
  const {runCheck,runConsumer}=await import('../differential/check-command.ts');
  const stop = {kind: 'hung', reason: 'no activity for 300000 ms', case_index: 1};
  const pending = {version: 5, status: 'pending', counts: null, oracle: null,
    compiled: {functions: 1, expected: 29, unavailable: 0, runtime_declined: 0, timeouts: 1},
    refusals: [], disagreements: [], aborts: [] as string[], incomplete: [stop], error: null};
  // The control: the same stop on a recorded run.
  const recorded = {...report('not_measured', {compared: 1, timeouts: 1}), version: 2, incomplete: [stop]};
  for (const value of [recorded, pending]) {
    const run = async (_binary: string, args: readonly string[]) => ({status: args[0] === '--help' || value.status === 'pending' ? 0 : 1, signal: null,
      out: '', stdout: args[0] === '--help' ? '  check        compile, run, and compare against node (--json)\n' : JSON.stringify(value), stderr: '', elapsedMs: 0});
    const held = await runCheck('v5-fixture', 'project', {run, env: {}});
    assert.equal(held.record.outcome, Outcome.NOT_MEASURED, value.status);
    assert.equal(held.incomplete?.kind, 'hung', value.status);
    await assert.rejects(runConsumer('v5-fixture', 'project', 'program', {run, env: {}}), (error: Error & {kind?: string}) => error.kind === 'hung');
  }
  // A case past its CPU allowance (`runaway`) is a timeout verdict on the
  // gate's route, for a pending run as for its recorded control.
  for (const value of [{...recorded, incomplete: [{...stop, kind: 'runaway'}]}, {...pending, incomplete: [{...stop, kind: 'runaway'}]}]) {
    const run = async (_binary: string, args: readonly string[]) => ({status: args[0] === '--help' || value.status === 'pending' ? 0 : 1, signal: null,
      out: '', stdout: args[0] === '--help' ? '  check        compile, run, and compare against node (--json)\n' : JSON.stringify(value), stderr: '', elapsedMs: 0});
    const timed = await runCheck('v5-fixture', 'project', {run, env: {}, timeoutOutcome: true});
    assert.equal(timed.record.outcome, Outcome.TIMEOUT, value.status);
    assert.equal(timed.incomplete, undefined, value.status);
    assert.equal(consumerExit(timed.record, 'program'), 1, value.status);
  }
  // An abort completed beside the stop is the compiled run's verdict, as on a recorded run.
  const aborted = {...pending, aborts: ['nts: abort: invariant']};
  // A pending report exits 0: its status is pending, whatever the compiled run decided.
  const run = async (_binary: string, args: readonly string[]) => ({status: 0, signal: null,
    out: '', stdout: args[0] === '--help' ? '  check        compile, run, and compare against node (--json)\n' : JSON.stringify(aborted), stderr: '', elapsedMs: 0});
  const judged = await runCheck('v5-fixture', 'project', {run, env: {}});
  assert.equal(judged.record.outcome, Outcome.PENDING);
  assert.equal(judged.incomplete, undefined);
});

test("timeouts and unaccounted calls never become partial agreement", () => {
  const value = report("partial", { compared: 1, runtime_declined: 1 });
  assert.equal(decodeCheck("json-v1", 0, JSON.stringify(value)).outcome, Outcome.PARTIAL);
  value.counts.runtime_declined = 0;
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify(value)), /contradicts/);
  value.counts.timeouts = 1;
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify(value)), /contradicts/);
  value.status = "not_measured";
  assert.equal(decodeCheck("json-v1", 1, JSON.stringify(value)).outcome, Outcome.NOT_MEASURED);
});

test("failure stages and diagnostic codes determine their own categories", () => {
  const failure: { kind: string; source: string | null; message: string } = {
    kind: "backend_declined", source: null, message: "wording can change",
  };
  const value = {
    version: 1, status: "error", counts: null, oracle: null,
    refusals: [{ stage: "backend", code: "NTS4001", message: "unavailable shape" }],
    disagreements: [], aborts: [],
    error: failure,
  };
  assert.equal(decodeCheck("json-v1", 1, JSON.stringify(value)).outcome, Outcome.BACKEND_DECLINED);
  value.error.kind = "oracle_coverage";
  value.error.source = "benchmarks/cases/example/case.ts";
  const missing = decodeCheck("json-v1", 1, JSON.stringify(value));
  assert.equal(missing.outcome, Outcome.NOT_MEASURED);
  assert.equal(missing.missingPopulation, value.error.source);
  value.error.kind = "made_up";
  assert.throws(() => decodeCheck("json-v1", 1, JSON.stringify(value)), /failure kind/);
});

test("a source with no oracle record is pending: compared nothing, failed nothing", () => {
  const pending = { version: 2, status: "pending", counts: null, oracle: null, refusals: [] as { stage: string; code: string; message: string }[],
    disagreements: [], aborts: [], incomplete: [], error: null };
  const decoded = decodeCheck("json-v1", 0, JSON.stringify(pending));
  assert.equal(decoded.outcome, Outcome.PENDING);
  assert.equal(decoded.checked, 0);
  for (const consumer of ["program", "benchmark"] as const) assert.equal(consumerExit(decoded, consumer), 4, "pending is neither agreement nor failure");
  assert.equal(consumerExit(decoded, "refusal"), 1, "a refusal fixture with no record must still refuse");
  pending.refusals.push({ stage: "lowering", code: "NTS1001", message: "a refused shape" });
  assert.equal(consumerExit(decodeCheck("json-v1", 0, JSON.stringify(pending)), "refusal"), 0);
  assert.throws(() => decodeCheck("json-v1", 1, JSON.stringify(pending)), /contradicts/, "pending exits 0");
  for (const claim of [{ counts: report().counts }, { oracle: report().oracle }, { aborts: ["stopped"] }]) {
    assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify({ ...pending, ...claim })), "a pending check claims no measurement");
  }
});

test("a pending source's compiled run is decoded at version 5 and judged without node", () => {
  const compiled = {functions: 2, expected: 58, unavailable: 0, runtime_declined: 7, timeouts: 0};
  const pending = {version: 5, status: "pending", counts: null, oracle: null, compiled,
    refusals: [], disagreements: [], aborts: [] as string[], incomplete: [], error: null};
  const decoded = decodeCheck("json-v1", 0, JSON.stringify(pending));
  assert.equal(decoded.outcome, Outcome.PENDING);
  assert.equal(decoded.checked + decoded.expected + decoded.declined, 0, "a pending run claims no comparison counts");
  assert.deepEqual(decoded.report?.compiled, compiled);
  assert.equal(consumerExit(decoded, "program"), 4, "declines alone leave a pending program pending");
  const aborted = decodeCheck("json-v1", 0, JSON.stringify({...pending, aborts: ["nts: abort"]}));
  assert.equal(consumerExit(aborted, "program"), 1, "C examples and rc judge a completed compiled abort");
  assert.equal(consumerExit(aborted, "benchmark"), 4, "benchmark recording keeps its pending disposition");
  assert.equal(consumerExit(decodeCheck("json-v1", 0, JSON.stringify({...pending, aborts: ["nts: abort"],
    compiled: {...compiled, timeouts: 1}})), "program"), 1, "an abort beside a timed-out case");
  assert.equal(consumerExit(decodeCheck("json-v1", 0, JSON.stringify({...pending,
    compiled: {...compiled, runtime_declined: 58}})), "program"), 1, "every case declined");
  // A stop alone decodes as a recorded stop does: not measured.
  const stopped = decodeCheck("json-v1", 0, JSON.stringify({...pending, compiled: {...compiled, timeouts: 1}}));
  assert.equal(stopped.outcome, Outcome.NOT_MEASURED);
  assert.equal(stopped.timeouts, 1);
  assert.throws(() => consumerExit(stopped, "program"), /not measured/);
  // A pending whole program ran nothing, so it has no compiled run and no findings.
  assert.equal(decodeCheck("json-v1", 0, JSON.stringify({...pending, compiled: null})).report?.compiled, null);
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify({...pending, compiled: null, aborts: ["x"]})), /ran nothing/);
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify({...pending, compiled: {...compiled, runtime_declined: 59}})), /exceed/);
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify({...pending, disagreements: [{compiled: "a", node: "b"}]})), /compared nothing/);
  // Only a pending report carries a compiled run, and a version 5 report always names the field.
  const v1 = report();
  const measured = {...v1, version: 5, incomplete: [], compiled: null, counts: {...v1.counts, programs: 0}};
  assert.equal(decodeCheck("json-v1", 0, JSON.stringify(measured)).outcome, Outcome.AGREES);
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify({...measured, compiled})), /only a pending check/);
  const {compiled: _, ...unnamed} = measured;
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify(unnamed)), /fields/);
});

test("only an old compiler capability chooses legacy text decoding", () => {
  const legacy = "  check        compile, run, and compare against node\n";
  const modern = "  check        compile, run, and compare against node (--json)\n";
  assert.equal(formatFromHelp(0, legacy), "legacy");
  assert.equal(formatFromHelp(0, modern), "json-v1");
  assert.throws(() => formatFromHelp(1, modern), /capability/);
  assert.deepEqual(checkArguments("json-v1", "/project"), ["check", "/project", "--json"]);
  assert.deepEqual(checkArguments("legacy", "/project"), ["check", "/project"]);
  const text = "checked 2 cases across 1 function(s)\nagreed on every case\n";
  assert.equal(decodeCheck("legacy", 0, text).outcome, Outcome.AGREES);
  assert.throws(() => decodeCheck("json-v1", 0, text));
  assert.throws(() => decodeCheck(undefined, 0, text), /explicitly/);
});

test("the decoder CLI rejects an unknown consumer before invoking a compiler", () => {
  const result = spawnSync(process.execPath, [fileURLToPath(new URL("../differential/check-report/main.ts", import.meta.url)),
    "consume", "unknown", "/no/compiler/should/be/invoked", "/unused/project"], { encoding: "utf8", env: {...testEnvironment(), NTS_GATE_STEP_RESULT: ""} });
  assert.equal(result.status, 124);
  assert.match(result.stderr, /check NOT MEASURED: unknown check consumer/);
});

test("manual instruments use the explicit legacy decoder for old compiler fields", () => {
  const wrong = "checked 1 cases across 1 function(s)\n1 case(s) disagree between the compiled program and node\n" +
    "  nts  work at 0 returned old bits\n  node work at 0 returned other bits\n";
  assert.deepEqual(projectCheck(decodeCheck("legacy", 1, wrong), "compiled-answers"),
    [JSON.stringify("work at 0 returned old bits")]);
  const refused = "  not emitted: main.ts:1:1 NTS4009 old backend reason\nthe backend declined 1 function\n";
  assert.deepEqual(projectCheck(decodeCheck("legacy", 1, refused), "backend-refusals"),
    ["NTS4009 old backend reason"]);
  assert.throws(() => decodeCheck("json-v1", 1, wrong));
  assert.throws(() => decodeCheck("json-v1", 1, refused));
});

test('version 3 oracle budgets are loud typed case outcomes with no invented count',()=>{
  const budget={phase:'execute',outcome:'timeout',bound:60,signal:'SIGKILL',reason:'oracle timed out'};
  const value={version:3,status:'error',counts:null,oracle:null,refusals:[],disagreements:[],aborts:[],incomplete:[],error:{kind:'oracle_budget',source:'benchmarks/cases/private/case.ts',message:'ORACLE BUDGET: timeout at 60 CPU-s',budget:{recorded:true,value:budget}}};
  const decoded=decodeCheck('json-v1',1,JSON.stringify(value),'');
  assert.equal(decoded.outcome,Outcome.ORACLE_BUDGET);assert.equal(decoded.checked,0);assert.equal(decoded.report!.counts,null);
  assert.equal(consumerExit(decoded,'benchmark'),5,'known budget is neither agreement nor pending');
  assert.equal(consumerExit({...decoded,budget:{recorded:false,value:decoded.budget!.value}},'benchmark'),1,'a budget replacing a count is red');
  assert.throws(()=>parseJsonReport(JSON.stringify({...value,version:2}),1),/fields|revision/);
});

test('a planner past its bound answers a shared reference with a plan budget: recorded, it is retried; unrecorded, red',()=>{
  const budget={phase:'plan',outcome:'timeout',bound:600,signal:'SIGKILL',reason:'oracle planner timed out'};
  const value={version:3,status:'error',counts:null,oracle:null,refusals:[],disagreements:[],aborts:[],incomplete:[],error:{kind:'oracle_budget',source:'benchmarks/cases/private/case.ts',message:'ORACLE BUDGET: plan timeout at 600 CPU-s',budget:{recorded:true,value:budget}}};
  const decoded=decodeCheck('json-v1',1,JSON.stringify(value),'');
  assert.equal(decoded.outcome,Outcome.ORACLE_BUDGET);assert.deepEqual(decoded.budget,{recorded:true,value:budget});
  assert.equal(consumerExit(decoded,'benchmark'),5);
  assert.equal(consumerExit({...decoded,budget:{recorded:false,value:decoded.budget!.value}},'benchmark'),1);
  assert.throws(()=>parseJsonReport(JSON.stringify({...value,error:{...value.error,budget:{recorded:true,value:{...budget,phase:'link'}}}}),1),/invalid budget phase/);
});

test("version four counts a whole program: one comparison of a source with no case to call", () => {
  const whole = (status: string, changes: Partial<CheckCounts> = {}) => ({...report(status, {functions: 0, expected: 1, compared: 1, ...changes}),
    version: 4, incomplete: [], oracle: {expected: 1, received: 1, complete: true},
    counts: {programs: 1, functions: 0, expected: 1, compared: 1, unavailable: 0, runtime_declined: 0, timeouts: 0, approximated: 0, disagreements: 0, aborts: 0, ...changes}});
  const agreed = decodeCheck("json-v1", 0, JSON.stringify(whole("agrees")));
  assert.equal(agreed.outcome, Outcome.AGREES);
  assert.equal(agreed.report?.counts?.programs, 1);
  assert.equal(consumerExit(agreed, "benchmark"), 0);
  // The control: one line different is a disagreement, never agreement.
  const differs = whole("disagrees", {disagreements: 1});
  differs.disagreements.push({compiled: "output 1: TWO", node: "output 1: two"});
  assert.equal(decodeCheck("json-v1", 1, JSON.stringify(differs)).outcome, Outcome.DISAGREES);
  assert.equal(consumerExit(decodeCheck("json-v1", 1, JSON.stringify(differs)), "program"), 1);
  // A report that compared no whole program keeps the counts earlier versions recorded.
  const calls = {...report(), version: 4, incomplete: [], counts: {...report().counts, programs: 0}};
  assert.equal("programs" in decodeCheck("json-v1", 0, JSON.stringify(calls)).report!.counts!, false);
  const nothing = {...report("nothing", {functions: 0, expected: 0, compared: 0}), version: 4, incomplete: [],
    counts: {...report().counts, functions: 0, expected: 0, compared: 0, programs: 0}, oracle: {expected: 0, received: 0, complete: true}};
  assert.equal(decodeCheck("json-v1", 0, JSON.stringify(nothing)).outcome, Outcome.NOTHING);
  for (const counts of [{programs: 2}, {functions: 1}])
    assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify({...whole("agrees"), counts: {...whole("agrees").counts, ...counts}})));
  const old = {...report(), version: 2, incomplete: [], counts: {...report().counts, programs: 1}};
  assert.throws(() => decodeCheck("json-v1", 0, JSON.stringify(old)), /count fields/);
});
