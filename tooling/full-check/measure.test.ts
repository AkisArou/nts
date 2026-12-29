import {censusReport, recordedCensus} from "./census-log-fixture.ts";
import {generatedJavaScript} from '../gate/generated-javascript.ts';
// node --test tooling/full-check/measure.test.ts
//
// How a run's summary.json is read: a skip the policy accepts passes, a step
// that did not complete is held, a platform's programs left unrun hold their
// step unless the policy lets that platform stay unrun, and a summary of
// another commit or from a non-canonical environment vouches for nothing.
import assert from "node:assert/strict";
import type {SpawnSyncReturns} from "node:child_process";
import { existsSync,mkdirSync,mkdtempSync, readdirSync, readFileSync, readlinkSync, rmSync,symlinkSync,utimesSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { test,type TestContext } from "node:test";
import { toolingTimesReport } from "../gate/tooling-test-runner.ts";
import {rejectLiveTestEffects,suppliedHost} from "../gate/reject-live-test-effects.ts";
import { cachedCensusRevert, candidateDiskCapacity, measurementArguments, measurementUnit, candidateLedger, censusFailureIdentity, interopFailureIdentity, interopUnmeasuredSubjects, fullCheckBound, measurementResult, newMeasurement, pinnedGate, readFailureIdentities, readMeasuredRun, readSummary, readUnmeasuredSubjects, RUN_BOUND_FLOOR_S, runDiskCapacity, runMeasurementJob, TOOLING_RAW_LOG, toolingFailureIdentity, verdictOf, withBlockerSubjects, type Gate, type MeasurementRequest } from "./measure.ts";
import { aimedAt, type Probe } from "./culprit.ts";
import { assertReclaimHost,MACHINE_DISK_RECLAIM,MeasurementBound,measurementFailure,measuring,readMeasurementProgress,runLineWait,runResumeWait,scopeStatus, MEASUREMENT_HOLD, MEASUREMENT_INTERRUPTION, MEASUREMENT_INTERRUPTED_STATUS, MEASUREMENT_PROGRESS, MEASUREMENT_SETUP_HANG_MS, runKey, runLedger, type MeasurementProgress } from "./measure-command.ts";
import { admitLive,enterLine,gateRunEntry, leaveLine, LINE_ENV, readLine, startedGrowth, STARTED_VERSION, writeStarted, type AdmissionObservation, type StartedJob } from "../gate/live-admission.ts";
import { keyPeak, recordJobPeak } from "../gate/job-admission.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { historyFile, stepsGrowth } from "../gate/step-scheduling.ts";
import { standalonePolicy } from "../gate/canonical-environment.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { fixtureContract } from "../gate/verdict-contract-fixture.ts";
import { recordLandingFixture } from "../landing/verdict-fixture.ts";
import { verdictPath } from "../landing/verdict.ts";
import { Git } from "./git.ts";
import {EventEmitter} from "node:events";
import {PassThrough} from "node:stream";
import { dispatchCountCommand, fullCheckStatus, liveMeasurement, statusText } from "./service.ts";
import { selectController } from "./controller.ts";
import { emptyState, readCount, readState, writeState } from "./state.ts";
import { controllerRunReferences } from "./run-retention.ts";
import { childSlice, unitComponent } from "../gate/tooling-slice.ts";
import { OOM_SCORE, placeForOom, RANK_SLICES } from "../gate/ranks.ts";
import {scratchRepo} from "../landing/scratch-repo.ts";
import {testScratch} from "../gate/test-scratch.ts";
import {DiskCapacity,RECLAIM_AGAIN_MS,type TemporaryDiskWait} from "../gate/disk-capacity.ts";
import {GateResource} from '../gate/gate-resource.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {repository as observedRepository} from "./repository-observations-fixture.ts";
import {observeFilesystem, type ObservedCommand} from "./filesystem-observations-fixture.ts";
import {candidateCommand,type CandidateCommand} from '../landing/candidate-environment.ts';
import { writeOutcome } from "./background.ts";
import { stubUnits } from "./repository-fixture.ts";
import { interopFormats, interopLog } from "./culprit-history-fixture.ts";
import {copyModuleClosure} from "../gate/module-closure-fixture.ts";
import {fixtureInput} from "../gate/reader-inputs/main.ts";
import {fixtureToolingSlice} from "../gate/tooling-slice-fixture.ts";
import {startTestUnit,testUserManager} from "../gate/test-unit.ts";
import {waitFor} from "../gate/test-wait.ts";
import {layout} from "./layout.ts";
import {failureIdentityFrame,framedFailureEvidence} from "../gate/failure-identity.ts";
import type {DiskCensus} from "./disk-census.ts";

const COMMIT = "1234567890ab".padEnd(40, "c");

test("census revert observations survive runs and belong to one culprit", t => {
  const { root } = observeFilesystem(t);
  const retired = { files: ["unplaced/a.data"] };
  assert.deepEqual(cachedCensusRevert(root, COMMIT, () => retired), retired);
  assert.deepEqual(cachedCensusRevert(root, COMMIT, () => assert.fail("remeasured the same culprit")), retired);
  const earlier = "b".repeat(40);
  const unavailable = { files: [], unavailable: "parent predates the census writer" };
  assert.throws(() => cachedCensusRevert(root, earlier, () => { throw Error("interrupted"); }), /interrupted/);
  assert.deepEqual(cachedCensusRevert(root, earlier, () => unavailable), unavailable);
  assert.deepEqual(cachedCensusRevert(root, earlier, () => assert.fail("remeasured the pre-protocol culprit")), unavailable);
});

test("measurement adoption requires the exact request and a complete matching verdict", t => {
  const { root } = observeFilesystem(t);
  const units = stubUnits();
  const now = new Date("2026-11-29T08:00:00Z");
  const active = newMeasurement("nts-test-measurement", root, now, {
    controller: "a".repeat(40), commit: COMMIT, steps: ["tests"], label: "core", options: { rank: "culprit-search", reuseLanding: true },
  });
  const { job, request } = active;
  const run = join(root, "completed"), measurement = { commit: COMMIT, run, steps: { tests: "PASS" }, reasons: {}, verdict: "green" } as const;
  const gate: Gate = { steps: () => assert.fail("worker already has the steps"), run: () => measurement };
  assert.throws(() => runMeasurementJob(active, "b".repeat(40), gate), /does not match request/);
  const failed = measurementResult(active, units, now)!;
  assert.equal(failed.verdict, "held");
  assert.match(failed.reasons.tests!, /failed: Error: measurement controller code .* does not match request/);
  const mismatches: Partial<MeasurementRequest>[] = [
    { id: "leftover" }, { controller: "b".repeat(40) }, { commit: "e".repeat(40) },
    { steps: ["tooling"] }, { options: { rank: "full-check", reuseLanding: true } },
  ];
  for (const mismatch of mismatches) {
    writeOutcome(job.outcome, { status: 0, request: { ...request, ...mismatch }, measurement });
    const rejected = measurementResult(active, units, now)!;
    assert.equal(rejected.verdict, "held");
    assert.match(rejected.reasons.tests!, /outcome that does not match request/);
  }
  writeOutcome(job.outcome, { status: 0, request, measurement: { ...measurement, steps: {} } });
  assert.equal(measurementResult(active, units, now)?.verdict, "held");
  for (const body of ['{"version":1,', JSON.stringify({ version: 1, at: now.toISOString(), status: 1, request, failure: {} })]) {
    writeFileSync(job.outcome, body);
    const malformed = measurementResult(active, units, now)!;
    assert.equal(malformed.verdict, "held");
    assert.ok(malformed.reasons.tests!.includes(`malformed outcome ${job.outcome}`));
  }
  const interrupted = { commit: COMMIT, run, verdict: "interrupted", steps: {}, reasons: {}, reason: "measurement scope ended by signal SIGTERM" };
  writeOutcome(job.outcome, { status: 0, request, measurement: { ...interrupted, steps: { tests: "FAIL" } } });
  assert.equal(measurementResult(active, units, now)?.verdict, "held");
  writeOutcome(job.outcome, { status: 0, request, measurement: interrupted });
  assert.deepEqual(measurementResult(active, units, now), interrupted);
  const reportFailure = { ...measurement, verdict: "held", reason: "the run was interrupted: gate report: could not write summary.tsv: ENOSPC" } as const;
  writeOutcome(job.outcome, { status: 0, request, measurement: { ...reportFailure, verdict: "green" } });
  assert.deepEqual(measurementResult(active, units, now)?.steps, { tests: "HELD" });
  writeOutcome(job.outcome, { status: 0, request, measurement: reportFailure });
  assert.deepEqual(measurementResult(active, units, now), reportFailure);
  runMeasurementJob(active, request.controller, gate);
  assert.deepEqual(measurementResult(active, units, now), measurement);
});

test("an interrupted worker writes a v1 hold for fallback and is adopted at run scope", t => {
  const { root } = observeFilesystem(t), units = stubUnits();
  const now = new Date("2026-11-29T08:00:00Z");
  const active = newMeasurement("nts-test-measurement", root, now, {
    controller: "a".repeat(40), commit: COMMIT, steps: ["doctests"], label: "core", options: { rank: "full-check" },
  });
  const { job, request } = active;
  const reason = "measurement scope ended by signal SIGTERM";
  const interrupted = { commit: COMMIT, run: join(root, "completed"), verdict: "interrupted", steps: {}, reasons: {}, reason } as const;
  runMeasurementJob(active, request.controller, { steps: () => assert.fail("worker already has the steps"), run: () => interrupted });
  const receipt = JSON.parse(readFileSync(job.outcome, "utf8"));
  const recorded = {
    ...interrupted, interrupted: true, verdict: "held",
    steps: { doctests: "HELD" }, reasons: { doctests: `interrupted: ${reason}` },
  };
  assert.deepEqual(receipt, { version: 1, at: receipt.at, status: 0, request, measurement: recorded });
  assert.deepEqual(measurementResult(active, units, now), interrupted);

  for (const malformed of [{ interrupted: false }, { reason: "" }, { steps: {} }, { reasons: {} }, { verdict: "green" }]) {
    writeOutcome(job.outcome, { status: 0, request, measurement: { ...recorded, ...malformed } });
    const result = measurementResult(active, units, now)!;
    assert.equal(result.verdict, "held");
    assert.ok(result.reasons.doctests!.includes(`malformed outcome ${job.outcome}: invalid interruption`));
  }
});

test("measurement adoption validates optional step evidence before exposing it to probe consumers", t => {
  const { root } = observeFilesystem(t), units = stubUnits();
  const now = new Date("2026-11-29T08:00:00Z");
  const active = newMeasurement("nts-test-tooling-probe", root, now, {
    controller: "a".repeat(40), commit: COMMIT, steps: ["tooling"], label: "core-probe", options: { rank: "culprit-search", reuseLanding: true },
  });
  const { job, request } = active;
  const pass = { commit: COMMIT, run: join(root, "completed"), steps: { tooling: "PASS" }, reasons: {}, verdict: "green" };
  const fail = { ...pass, steps: { tooling: "FAIL" }, reasons: { tooling: "failed" }, verdict: "red" };
  const publish = (measurement: object) => writeOutcome(job.outcome, { status: 0, request, measurement });
  for (const [field, measurement] of [
    ["reused", { ...pass, reused: {} }], ["reused", { ...pass, reused: "tooling" }],
    ["reused", { ...pass, reused: [1] }], ["reused", { ...fail, reused: ["tooling"] }],
    ["failures", { ...fail, failures: [] }], ["failures", { ...fail, failures: { tooling: "broken.ts" } }],
    ["failures", { ...fail, failures: { tooling: [null] } }],
    ["reasons", { ...fail, reasons: { tooling: {} } }],
  ] as const) {
    publish(measurement);
    const result = measurementResult(active, units, now)!;
    assert.equal(result.verdict, "held");
    assert.ok(result.reasons.tooling!.includes(`malformed outcome ${job.outcome}: measurement.${field}`));
  }
  for (const measurement of [{ ...pass, reused: ["tooling"] }, { ...fail, failures: { tooling: ["broken.ts"] } }]) {
    publish(measurement);
    assert.deepEqual(measurementResult(active, units, now), measurement);
  }
});

function summary(root:string,value:unknown):string{
  const run=mkdtempSync(join(root,"summary-"));
  writeFileSync(join(run,"summary.json"),typeof value==="string"?value:JSON.stringify(value));
  return run;
}

const steps = [
  { name: "build", verdict: "PASS" },
  { name: "tests", verdict: "FAIL", reason: "exit 1" },
  { name: "on-device", verdict: "SKIPPED", reason: "SKIP: no device", accepted: true },
  { name: "dex", verdict: "SKIPPED", reason: "SKIP: no d8" },
  { name: "rc", verdict: "INSTRUMENT", reason: "memory pre-check" },
  { name: "llvm", verdict: "NOT RUN", reason: "build failed" },
];

test("the full check's run bounds: stalled three times the last canonical green wall, CPU three times its measured CPU",t=>{
  const baseline="build\t800\t1000\t1\ntests\t1200\t4000\t8\n";
  const {root}=observeFilesystem(t);
  const run=summary(root,{wall_s:1820.1,verdict:"green",identities:{commit:COMMIT},environment:{canonical:true},executed:["tests","build"]});
  const previous={commit:COMMIT,run,verdict:"green" as const,at:"",failed:[]};
  assert.deepEqual(fullCheckBound(previous,["build","tests"],baseline,24),{stall_s:5461,lifecycle_s:5461,cpu_s:21600},"no measured CPU: the summed baseline, at least fifteen minutes of the machine");
  const progress=(cpu_s:number,more:Partial<MeasurementProgress>={})=>writeFileSync(join(run,MEASUREMENT_PROGRESS),JSON.stringify({version:1,writer:{boot:"b",pid:1,start:"1"},live:false,
    updated_at:"",bounds:{stall_s:1,lifecycle_s:null,cpu_s:null},group:"/g",wall_s:1820,used_s:1800,stalled_s:20,cpu_s,cpu_lost_s:0,outside_s:0,waited_s:{},waiting:null,held:null,...more}));
  progress(30000);
  assert.deepEqual(fullCheckBound(previous,["build","tests"],baseline,24),{stall_s:5461,lifecycle_s:5461,cpu_s:90000},"the green run's measured CPU");
  progress(30000,{held:"held"});
  assert.equal(fullCheckBound(previous,["build","tests"],baseline,24).cpu_s,21600,"a held run measures nothing");
  progress(30000);
  assert.deepEqual(fullCheckBound({...previous,commit:"f".repeat(40)},["build","tests"],baseline,24),{stall_s:3600,lifecycle_s:3600,cpu_s:21600});
  assert.deepEqual(fullCheckBound(undefined,["build"],baseline,24),{stall_s:2400,lifecycle_s:2700,cpu_s:21600},"a cold release build fits the lifecycle bound of a run of short steps");
  assert.deepEqual(fullCheckBound(undefined,["build","tests"],baseline,2),{stall_s:3600,lifecycle_s:3600,cpu_s:15000});
  assert.deepEqual(fullCheckBound(undefined,["format"],baseline,24),{stall_s:900,lifecycle_s:2700,cpu_s:null},"a step with no baseline gives the CPU bound no basis");
  assert.deepEqual(fullCheckBound(previous,["build","tests","new-step"],baseline,24),{stall_s:3600,lifecycle_s:3600,cpu_s:null},"nor does a new step the last green run never ran");
  assert.equal(RUN_BOUND_FLOOR_S,15*60);
});

const GiB=2**30;
const identity={boot:"fixture",pid:1,start:"1"};

function observedMeasurement(stall_s:number,lifecycle_s:number|null=null,started=0){
  const bound=new MeasurementBound({stall_s,lifecycle_s,cpu_s:null},started);
  let held:string|null=null,now=started;
  return {
    sample(at:number,change:Partial<Parameters<MeasurementBound['observe']>[0]>={}){
      now=at;
      held=bound.observe({now,wallNow:now,cpu:{usageUsec:0,waitingUsec:0},wait:null,disk:null,
        ...(lifecycle_s===null?{}:{steps:{events:0,running:0}}),...change});
      return held;
    },
    progress(live=false){
      return bound.progress({live,held,rank:'full-check',group:'/full-check',updated_at:new Date(now).toISOString(),
        writer:{boot:'fixture',pid:1,start:'1'}})!;
    },
  };
}

test("a run of sleeping processes is held at its stall bound, with the bound and its measured progress, even beside a green summary",t=>{
  rejectLiveTestEffects(t);
  const run='/runs/core-sleeping';
  const m=observedMeasurement(2);
  assert.equal(m.sample(0),null);
  assert.equal(m.sample(1000),null);
  const held=m.sample(2000);
  assert.equal(held,"full check run made no progress outside waits for its stall bound of 2 s: in 2 s it ran 0.0 cpu-s, lost 0 s to higher-ranked CPU work and stalled 2 s");
  const files=new Map([
    [join(run,"summary.json"),JSON.stringify({identities:{commit:COMMIT},environment:{canonical:true},steps:[{name:"program-oracles",verdict:"PASS"}]})],
    [join(run,MEASUREMENT_HOLD),held!+"\n"],
  ]);
  const read=readSummary(run,COMMIT,["program-oracles"],undefined,path=>files.get(path)??null);
  assert.equal(read.steps["program-oracles"],"HELD");
  assert.equal(read.reasons["program-oracles"],held);
  assert.deepEqual([m.progress().live,m.progress().held,m.progress().stalled_s],[false,held,2]);
});

const disk:TemporaryDiskWait={id:'capture',pid:1,identity:'fixture',cgroup:'/full-check',path:'/runs/capture',
  bytes:GiB,what:'fixture capture',since:'1970-01-01T00:00:00.000Z',freeBytes:39.5*GiB,floorBytes:40*GiB,holders:[]};

function diskWaitStatus(run:string,progress:MeasurementProgress):string{
  return statusText(fullCheckStatus(emptyState(),{main:null,verified:null,unverified:null,landedAt:()=>"",controller:null,count:null,
    measurement:{run,progress},now:new Date(progress.updated_at)})).split("\n").find(line=>line.startsWith("measuring:"))!;
}

test("status renders a historical disk wait without observing its filesystem",t=>{
  const {root}=observeFilesystem(t),run=join(root,`core-${COMMIT.slice(0,12)}-historical`);
  mkdirSync(run);
  const m=observedMeasurement(8);
  m.sample(0,{disk});
  writeFileSync(join(run,MEASUREMENT_PROGRESS),JSON.stringify(m.progress(true)));
  const live=liveMeasurement(root,COMMIT,p=>measuring(p,()=>identity));
  assert.ok(live);
  // The fake filesystem refuses statfs and any access outside the receipt's namespace.
  assert.match(diskWaitStatus(live.run,live.progress),/filesystem unknown \(historical\), device unknown \(historical\); since 1970-01-01T00:00:00\.000Z; largest holders unmeasured/);
});

test("the full check logs overlapping candidate disk waits and publishes the hourly alarm",async t=>{
  const repo=scratchRepo(t,"full-check-disk-wait");
  const paths={...layout(repo.dir),tree:repo.root};
  const {slice}=fixtureToolingSlice(t);
  const unit="nts-test-1739-"+unitComponent("t");
  const history=join(repo.dir,"observations");
  const at="2026-12-21T01:33:00.000Z",clippyAt="2026-12-21T01:32:00.000Z",observed="2026-12-21T01:25:00.000Z";
  const space={freeBytes:19*GiB,freeInodes:2**20,mount:"/mnt/nts-data",
    mountIdentity:{id:"2",device:"259:3",aliases:["/mnt/nts-data"],descendants:[]}};
  const {NTS_DISK_CAPACITY:decoy,...owned}=ownMemory(history,{disk:space,
    clock:{kind:"fixed",now:0},wallClock:{kind:"fixed",now:Date.parse(at)}});
  const clippyHistory=join(repo.dir,"clippy-observations");
  const clippySpace={freeBytes:17*GiB,freeInodes:2**20,mount:"/",
    mountIdentity:{id:"1",device:"259:2",aliases:["/"],descendants:[]}};
  const clippyObservations=ownMemory(clippyHistory,{disk:clippySpace,wallClock:{kind:"fixed",now:Date.parse(clippyAt)}});
  const env={...repo.env,...owned,NTS_DISK_CAPACITY:decoy,NTS_TOOLING_SLICE:slice};
  const pin=process.versions.node,installations=join(repo.dir,"node"),node=join(installations,pin,"bin","node");
  mkdirSync(dirname(node),{recursive:true});
  symlinkSync(process.execPath,node);
  const census:DiskCensus={version:2,at:observed,notes:[],pending:[],filesystems:[
    {device:"259:2",mount:"/",complete:true,holders:[{path:"/root/holder",state:"measured",size:{at:observed,bytes:500*GiB}}]},
    // Measured in an earlier boot that numbered the data disk 259:8: the wait finds it by its floor anchor.
    {device:"259:8",mount:"/mnt/nts-data",complete:true,holders:[
      {path:"/scratch",state:"measured",size:{at:observed,bytes:385*GiB}},
      {path:"/full-check/target",state:"measured",size:{at:observed,bytes:32*GiB}},
    ]},
  ]};
  mkdirSync(paths.home,{recursive:true});
  writeFileSync(paths.diskCensus,JSON.stringify(census));
  copyModuleClosure([fixtureInput(new URL("../gate/canonical-environment.ts",import.meta.url),{dataNamespaces:{}})],repo.root);
  const commit=repo.commit({"tooling/gate/pinned.sh":`#!/bin/sh
if [ "$NTS_GATE_SETUP_ONLY" = 1 ]; then
  mkdir -p "$CARGO_TARGET_DIR"
else
  exec node "$NTS_GATE_TREE/disk-child.mjs"
fi
`},"disk wait candidate");
  const prefix=`wide-probe-${commit.slice(0,12)}-`;
  const startRust=join(repo.dir,"start-rust");
  writeState(paths.state,{...emptyState(),now:{doing:"probe",commit,since:clippyAt}});
  writeFileSync(join(repo.root,"disk-child.mjs"),generatedJavaScript(`
import {existsSync} from "node:fs";
import {join} from "node:path";
import {DiskCapacity} from ${JSON.stringify(new URL("../gate/disk-capacity.ts",import.meta.url).href)};
import {durableRecord} from ${JSON.stringify(new URL("../gate/durable-record.ts",import.meta.url).href)};
import {waitFor} from ${JSON.stringify(new URL("../gate/test-wait.ts",import.meta.url).href)};
const wait={everyMs:25,report:()=>{}};
const clippy=new DiskCapacity({env:{...${JSON.stringify(clippyObservations)},NTS_DISK_CAPACITY:process.env.NTS_DISK_CAPACITY}})
  .admit(join(process.env.CARGO_TARGET_DIR,"clippy"),"Clippy build",wait);
await waitFor("the parent observing the Clippy wait",()=>existsSync(${JSON.stringify(startRust)}));
await new DiskCapacity().admit(process.env.CARGO_TARGET_DIR,"rust-inputs Rust test build",wait);
await clippy;
durableRecord(join(process.env.NTS_GATE_RUN_DIR,"summary.json"),{
  identities:{commit:${JSON.stringify(commit)}},environment:{canonical:true},steps:[{name:"clippy",verdict:"PASS"},{name:"rust-inputs",verdict:"PASS"}],
});
`));
  const driver=join(repo.dir,"driver.mjs");
  writeFileSync(driver,generatedJavaScript(`
import {pinnedGate} from ${JSON.stringify(new URL("./measure.ts",import.meta.url).href)};
const paths=${JSON.stringify(paths)};
const gate=pinnedGate(paths,paths.tree,console.log,{owned:${JSON.stringify({...owned,NTS_TOOLING_SLICE:slice})},
  nodeInstallations:${JSON.stringify(installations)},pin:()=>${JSON.stringify(pin)}});
const result=gate.run(${JSON.stringify(commit)},["clippy","rust-inputs"],"wide-probe");
if(result.verdict!=="green") throw Error(JSON.stringify(result));
`));
  const child=startTestUnit(["--pipe","--wait","--collect","--unit="+unit,"--",process.execPath,driver],{env,cwd:repo.root});
  let run:string|undefined;
  const stopped=()=>{
    const stop=child.stopped();
    const log=run&&join(run,"full-check.log");
    return stop&&log&&existsSync(log)?stop+"\n"+readFileSync(log,"utf8"):stop;
  };
  try{
    await waitFor("the wide probe to create its own run folder",()=>{
      const name=existsSync(paths.runs)&&readdirSync(paths.runs).find(name=>name.startsWith(prefix));
      if(name)run=join(paths.runs,name);
      return !!run;
    },{stopped});
    assert.ok(run);
    const log=join(run,"full-check.log");
    const diskCapability=runDiskCapacity(run);
    const candidateEnv={...env,NTS_DISK_CAPACITY:diskCapability};
    const waits=()=>existsSync(diskCapability)?new DiskCapacity({env:candidateEnv,pool:null}).diskWaits():[];
    const clippy=()=>waits().find(wait=>wait.what==="Clippy build");
    const rust=()=>waits().find(wait=>wait.what==="rust-inputs Rust test build");
    const diskLines=()=>readFileSync(log,"utf8").split("\n").filter(line=>line.startsWith("full check disk wait:"));
    const current=()=>liveMeasurement(paths.runs,commit);
    await waitFor("the supervisor receipt to include the Clippy wait ID",()=>{
      const request=clippy();
      return !!request&&current()?.progress.disk?.id===request.id;
    },{stopped});
    const live=current();
    assert.ok(live?.progress.disk);
    const rootWait=live.progress.disk.id;
    const status=diskWaitStatus(run,live.progress);
    t.diagnostic(status);
    const rootEvidence=/Clippy build waits for disk: 17\.0 GiB free, below the 40\.0 GiB floor; filesystem \/, device 259:2; since 2026-12-21T01:32:00\.000Z; largest measured holders \/root\/holder 500\.0 GiB/;
    assert.match(status,rootEvidence);
    assert.match(diskLines()[0]!,rootEvidence);
    assert.equal(diskLines().length,1);
    writeFileSync(startRust,"");
    await waitFor("the child to publish the younger Rust wait",()=>!!rust(),{stopped});
    for (const tick of [6_000,12_000]) {
      const observedAt=Date.parse(at)+tick;
      ownMemory(history,{clock:{kind:"fixed",now:tick},wallClock:{kind:"fixed",now:observedAt}});
      await waitFor("the supervisor to sample both active waits",()=>
        current()?.progress.updated_at===new Date(observedAt).toISOString(),{stopped});
      assert.equal(clippy()?.id,rootWait);
      assert.ok(rust());
    }
    assert.equal(current()?.progress.disk?.id,rootWait,"the oldest wait still owns status");
    const rustEvidence=/rust-inputs Rust test build waits for disk: 19\.0 GiB free, below the 40\.0 GiB floor; filesystem \/mnt\/nts-data, device 259:3; since 2026-12-21T01:33:00\.000Z; largest measured holders \/scratch 385\.0 GiB \(as of 2026-12-21T01:25:00\.000Z\), \/full-check\/target 32\.0 GiB/;
    const observedLines=diskLines();
    t.diagnostic(observedLines.join("\n"));
    assert.equal(observedLines.length,2,"both wait IDs have a first observation while Clippy still owns status");
    assert.match(observedLines[1]!,rustEvidence);
    assert.doesNotMatch(observedLines[1]!,/\/root\/holder/);

    const survey=async (age:number)=>{
      const unused=()=>assert.fail("the hourly survey uses neither maintenance nor admission");
      const lines:string[]=[];
      const now=()=>new Date(Date.parse(clippyAt)+age);
      assert.equal(await dispatchCountCommand(["--count-survey"],{
        layout:paths,root:paths.controllerRun,env,now,log:line=>lines.push(line),
        surveyInput:now=>({now,cache:repo.dir,root:repo.root,shared:repo.root,main:commit,verified:null,
          plan:"",local:[],remote:[],pulls:[],issues:[],worktrees:[],slices:[],activeUnits:[]}),
        full:unused,upkeep:unused,owners:{units:stubUnits(),clock:unused},followController:unused,
        releaseBootstrapLock:unused,admit:unused,scope:unused,flock:unused,
      }),0);
      const record=readCount(paths.lightCount);
      assert.ok(record);
      const alarm=record.lines.find(line=>line.startsWith("full-check-disk-wait:"));
      assert.deepEqual(lines.filter(line=>line.includes("full-check-disk-wait:")),alarm?["  red: "+alarm]:[]);
      return {alarm,verdict:record.verdict};
    };
    const threshold=15*60_000;
    assert.equal((await survey(threshold-1)).alarm,undefined);
    const alarm=await survey(threshold);
    assert.equal(alarm.verdict,"FAIL");
    assert.ok(alarm.alarm);
    assert.ok(alarm.alarm.startsWith(`full-check-disk-wait: ${run}, 15 min;`));
    assert.match(alarm.alarm,rootEvidence);
    ownMemory(history,{disk:{...space,freeBytes:40*GiB}});
    await waitFor("the younger Rust wait to clear while Clippy still waits",()=>!rust()&&clippy()?.id===rootWait,{stopped});
    assert.equal(current()?.progress.disk?.id,rootWait);
    assert.equal(diskLines().length,2,"each wait ID was logged once");
    ownMemory(clippyHistory,{disk:{...clippySpace,freeBytes:40*GiB}});
    const result=await child.ended;
    assert.equal(result.status,0,result.stderr+"\n"+readFileSync(log,"utf8"));
    assert.equal(readMeasurementProgress(run)?.disk,null);
    assert.deepEqual(waits(),[]);
    assert.equal((await survey(threshold+60_000)).alarm,undefined);
  }finally{
    testUserManager("systemctl",["stop",unit+".service"],{env});
    await child.ended;
  }
});

test("the measurement worker reclaims only with a capability its controller names on its argv",t=>{
  const root=testScratch(t,"measurement-argv"),runs=join(root,"runs");
  const active=newMeasurement("nts-test-measurement",runs,new Date(0),{controller:"a".repeat(40),commit:COMMIT,steps:["build"],label:"core",options:{rank:"full-check"}});
  mkdirSync(dirname(active.job.outcome),{recursive:true});
  const file=join(dirname(active.job.outcome),"measurement.request.json");
  const machine=measurementUnit(root,active,"/opt/node",MACHINE_DISK_RECLAIM).command;
  assert.deepEqual(machine.slice(-2),["--disk-reclaim=machine",file]);
  assert.deepEqual(measurementArguments(machine.slice(-2)),{file,diskReclaim:"machine"});
  const none=measurementUnit(root,active,"/opt/node",null).command;
  assert.ok(!none.some(argument=>argument.startsWith("--disk-reclaim")),none.join(" "));
  assert.deepEqual(measurementArguments(none.slice(-1)),{file,diskReclaim:null});
  assert.throws(()=>measurementArguments(["--disk-reclaim=",file]),/measure\.ts needs/);
  assert.throws(()=>measurementArguments([]),/measure\.ts needs/);
});

test("the supervisor refuses the machine's pool under a fixture marker or supplied host observations, before observing anything",()=>{
  const refused=/full check core: the machine's disk pool cannot be reclaimed under supplied host observations; name a capability/;
  assert.throws(()=>assertReclaimHost(MACHINE_DISK_RECLAIM,{NTS_HOST_OBSERVATIONS:"/fixture/host.json"},"core"),refused);
  assert.throws(()=>assertReclaimHost(MACHINE_DISK_RECLAIM,{NTS_TEST_ENVIRONMENT:"1"},"core"),refused);
  assertReclaimHost(MACHINE_DISK_RECLAIM,{HOME:"/home/u"},"core");
  assertReclaimHost("/private/disk-capacity.json",{NTS_HOST_OBSERVATIONS:"/fixture/host.json"},"core");
  assertReclaimHost(undefined,{NTS_HOST_OBSERVATIONS:"/fixture/host.json"},"core");
});

for (const capability of ["pool","held","none"] as const) test(capability==="pool"
  ? "a full-check wait on the data anchor has the supervisor reclaim inside the private pool it was named, again after RECLAIM_AGAIN_MS, and report it"
  : capability==="held"
  ? "the supervisor's reclamation keeps what its supplied unit view shows a unit owns, and its wait names the owner"
  : "a measurement named no reclaim capability reclaims nothing while its candidate waits, and its wait says so",async t=>{
  const repo=scratchRepo(t,"full-check-disk-reclaim-"+capability);
  const paths={...layout(repo.dir),tree:repo.root};
  const {slice}=fixtureToolingSlice(t);
  const unit="nts-test-1786-"+capability+"-"+unitComponent("t");
  const history=join(repo.dir,"observations");
  const at="2026-12-24T07:56:57.000Z";
  const space={freeBytes:36*GiB,freeInodes:2**20,mount:"/mnt/nts-data",
    mountIdentity:{id:"2",device:"259:6",aliases:["/mnt/nts-data"],descendants:[]}};
  // The controller's private pool: one free, clean checkout holding an obsolete Cargo profile.
  const pool=join(repo.dir,"pool"),tree=join(pool,"1"),debug=join(tree,"target","debug");
  // The supplied unit view: empty, or a unit building in the checkout's target, which the manager
  // would report and the supervisor must honour without asking the account's manager.
  const builder="nts-fixture-build.service";
  const unitUsers={kind:"fixed" as const,units:capability==="held"?[{unit:builder,workingDirectory:join(tree,"target"),rootDirectory:"",commands:[]}]:[]};
  const {NTS_DISK_CAPACITY:own,...owned}=ownMemory(history,{disk:space,unitUsers,clock:{kind:"fixed",now:0},wallClock:{kind:"fixed",now:Date.parse(at)}});
  const policy=scratchRepo(t,"full-check-disk-reclaim-policy-"+capability);
  policy.commit({".gitignore":"target/\n","Cargo.toml":"[workspace]\n[profile.nts-dev]\ndebug=0\n"},"build policy");
  mkdirSync(pool);
  policy.git(["worktree","add","-q","--detach",tree,"main"]);
  const obsolete=()=>{
    mkdirSync(debug,{recursive:true});
    writeFileSync(join(tree,"target","CACHEDIR.TAG"),"Signature: 8a477f597d28d172789f06886806bc55\n");
    writeFileSync(join(debug,"built"),"obsolete output");
  };
  obsolete();
  writeFileSync(own!,JSON.stringify({version:1,pool:{dir:pool,root:policy.root}})+"\n");
  const env:NodeJS.ProcessEnv={...repo.env,...owned,NTS_TOOLING_SLICE:slice};
  const diskReclaim=capability==="none"?undefined:own!;
  const reclaimLog=join(pool,".disk-reclaim.log");
  const pin=process.versions.node,installations=join(repo.dir,"node"),node=join(installations,pin,"bin","node");
  mkdirSync(dirname(node),{recursive:true});
  symlinkSync(process.execPath,node);
  mkdirSync(paths.home,{recursive:true});
  writeFileSync(paths.diskCensus,JSON.stringify({version:2,at,notes:[],pending:[],filesystems:[
    {device:"259:8",mount:"/mnt/nts-data",complete:true,holders:[{path:"/scratch",state:"measured",size:{at,bytes:385*GiB}}]}]}));
  copyModuleClosure([fixtureInput(new URL("../gate/canonical-environment.ts",import.meta.url),{dataNamespaces:{}})],repo.root);
  const commit=repo.commit({"tooling/gate/pinned.sh":`#!/bin/sh
if [ "$NTS_GATE_SETUP_ONLY" = 1 ]; then
  mkdir -p "$CARGO_TARGET_DIR"
else
  exec node "$NTS_GATE_TREE/disk-child.mjs"
fi
`},"disk reclaim candidate");
  writeState(paths.state,{...emptyState(),now:{doing:"probe",commit,since:at}});
  writeFileSync(join(repo.root,"disk-child.mjs"),generatedJavaScript(`
import {join} from "node:path";
import {DiskCapacity} from ${JSON.stringify(new URL("../gate/disk-capacity.ts",import.meta.url).href)};
import {durableRecord} from ${JSON.stringify(new URL("../gate/durable-record.ts",import.meta.url).href)};
await new DiskCapacity().admit(process.env.CARGO_TARGET_DIR,"the release build",{everyMs:25,report:()=>{}});
durableRecord(join(process.env.NTS_GATE_RUN_DIR,"summary.json"),{
  identities:{commit:${JSON.stringify(commit)}},environment:{canonical:true},steps:[{name:"build",verdict:"PASS"}],
});
`));
  const driver=join(repo.dir,"driver.mjs");
  writeFileSync(driver,generatedJavaScript(`
import {pinnedGate} from ${JSON.stringify(new URL("./measure.ts",import.meta.url).href)};
const paths=${JSON.stringify(paths)};
const gate=pinnedGate(paths,paths.tree,console.log,{owned:${JSON.stringify({...owned,NTS_TOOLING_SLICE:slice})},
  nodeInstallations:${JSON.stringify(installations)},pin:()=>${JSON.stringify(pin)},diskReclaim:${JSON.stringify(diskReclaim)}});
const result=gate.run(${JSON.stringify(commit)},["build"],"wide-probe");
if(result.verdict!=="green") throw Error(JSON.stringify(result));
`));
  const prefix=`wide-probe-${commit.slice(0,12)}-`;
  const child=startTestUnit(["--pipe","--wait","--collect","--unit="+unit,"--",process.execPath,driver],{env,cwd:repo.root});
  let run:string|undefined;
  const stopped=()=>{
    const stop=child.stopped();
    const log=run&&join(run,"full-check.log");
    return stop&&log&&existsSync(log)?stop+"\n"+readFileSync(log,"utf8"):stop;
  };
  try{
    await waitFor("the wide probe to create its own run folder",()=>{
      const name=existsSync(paths.runs)&&readdirSync(paths.runs).find(name=>name.startsWith(prefix));
      if(name)run=join(paths.runs,name);
      return !!run;
    },{stopped});
    assert.ok(run);
    const log=join(run,"full-check.log");
    const current=()=>liveMeasurement(paths.runs,commit);
    const logged=()=>existsSync(log)?readFileSync(log,"utf8"):"";
    await waitFor("the supervisor to observe the candidate's wait",()=>!!current()?.progress.disk,{stopped});
    const first=current()!.progress.disk!;
    assert.equal(first.anchor,"/mnt/nts-data");
    assert.match(logged(),/full check disk wait: the release build waits for disk: 36\.0 GiB free, below the 40\.0 GiB floor; filesystem \/mnt\/nts-data, device 259:6; .*\/scratch 385\.0 GiB/);
    if(capability==="none"){
      assert.equal(first.reclamation,undefined);
      assert.equal(first.unreclaimed,"no reclaim capability");
      assert.match(logged(),/full check disk wait: the release build waits for disk: .*; no reclaim capability\n/);
      assert.doesNotMatch(logged(),/full check disk reclamation/);
      assert.ok(existsSync(join(debug,"built")),"a measurement without a capability reclaims nothing");
      assert.equal(existsSync(reclaimLog),false);
    }else if(capability==="held"){
      // The supplied view decides: the unit's working directory keeps the profile and the rest of its tree.
      assert.deepEqual(first.reclamation?.removed,[]);
      const kept=first.reclamation?.kept.find(row=>row.root===debug);
      assert.match(kept?.reason??"",new RegExp(`^unit ${builder.replace(/[.]/g,"\\.")} owns WorkingDirectory ${join(tree,"target")}`),JSON.stringify(first.reclamation));
      assert.ok(existsSync(join(debug,"built")),"a unit-owned profile stays");
      assert.match(logged(),new RegExp(`full check disk reclamation on /mnt/nts-data for the release build:\nDisk reclamation:\n(?:.*\n)*kept ${debug}: unit ${builder.replace(/[.]/g,"\\.")} owns WorkingDirectory`));
      assert.match(logged(),new RegExp(`full check disk wait: .*; reclaimed 0\\.0 GiB in 0 removal\\(s\\) at ${at.replace(/[.]/g,"\\.")}, kept \\d+: .*unit ${builder.replace(/[.]/g,"\\.")} owns`));
      assert.equal(existsSync(reclaimLog),false,"nothing was removed");
    }else{
      const removed=new RegExp(`full check disk reclamation on /mnt/nts-data for the release build:\nDisk reclamation:\nremoved ${debug}: obsolete-profile;`);
      assert.match(logged(),removed);
      assert.equal(existsSync(debug),false);
      // The obsolete profile goes first; the emptied checkout's build output follows while free stays below the high watermark.
      assert.deepEqual(first.reclamation?.removed[0] && [first.reclamation.removed[0].root,first.reclamation.removed[0].kind],[debug,"obsolete-profile"]);
      assert.ok(first.reclamation?.removed.every(row=>row.root===tree||row.root.startsWith(tree+"/")),JSON.stringify(first.reclamation));
      assert.equal(first.reclamation?.at,at);
      assert.match(logged(),new RegExp(`full check disk wait: .*; reclaimed \\d+\\.\\d GiB in ${first.reclamation?.removed.length} removal\\(s\\) at ${at.replace(/[.]/g,"\\.")}`));
      // Paced: new obsolete output stays until RECLAIM_AGAIN_MS has passed on the supervisor's clock.
      obsolete();
      const early=Date.parse(at)+6_000;
      ownMemory(history,{clock:{kind:"fixed",now:6_000},wallClock:{kind:"fixed",now:early}});
      await waitFor("the supervisor to sample at 6 s",()=>current()?.progress.updated_at===new Date(early).toISOString(),{stopped});
      assert.ok(existsSync(join(debug,"built")),"no second reclamation within RECLAIM_AGAIN_MS");
      assert.equal(current()?.progress.disk?.reclamation?.at,at);
      const again=Date.parse(at)+RECLAIM_AGAIN_MS;
      ownMemory(history,{clock:{kind:"fixed",now:RECLAIM_AGAIN_MS},wallClock:{kind:"fixed",now:again}});
      await waitFor("the supervisor to reclaim again after RECLAIM_AGAIN_MS",()=>current()?.progress.disk?.reclamation?.at===new Date(again).toISOString(),{stopped});
      assert.equal(existsSync(debug),false);
      assert.equal(logged().match(/full check disk reclamation on \/mnt\/nts-data/g)?.length,2);
      // Every removal it logged lies inside the private pool it was named.
      const removals=readFileSync(reclaimLog,"utf8").trim().split("\n").map(line=>JSON.parse(line) as {root:string});
      assert.ok(removals.every(row=>row.root===tree||row.root.startsWith(tree+"/")),JSON.stringify(removals));
      assert.equal(removals.filter(row=>row.root===debug).length,2);
    }
    ownMemory(history,{disk:{...space,freeBytes:40*GiB}});
    const result=await child.ended;
    assert.equal(result.status,0,result.stderr+"\n"+logged());
    assert.equal(readMeasurementProgress(run)?.disk,null);
  }finally{
    testUserManager("systemctl",["stop",unit+".service"],{env});
    await child.ended;
  }
});

test("a run whose temporary waits for disk is held at its stall bound, and its reason names the wait",t=>{
  rejectLiveTestEffects(t);
  const m=observedMeasurement(8);
  assert.equal(m.sample(0,{disk}),null);
  assert.equal(m.progress().wall_s,0);
  assert.equal(m.sample(7000,{disk}),null);
  const held=m.sample(8000,{disk}),progress=m.progress();
  assert.match(held!,/^full check run made no progress outside waits for its stall bound of 8 s: in 8 s it ran 0\.0 cpu-s, lost 0 s to higher-ranked CPU work and stalled 8 s; 8 s of its stall waiting for disk: fixture capture waits for disk: 39\.5 GiB free, below the 40\.0 GiB floor;/);
  assert.equal(progress.held,held);
  assert.equal(progress.disk_stalled_s,8);
  assert.equal(progress.disk?.what,"fixture capture");
  assert.equal(progress.waited_s.memory??0,0,"a disk wait spends the stall bound");
});

test("a run whose temporary has its disk is admitted at once, with no disk wait and no hold",t=>{
  rejectLiveTestEffects(t);
  const m=observedMeasurement(8);
  assert.equal(m.sample(0),null);
  assert.equal(m.sample(1000,{cpu:{usageUsec:1000000,waitingUsec:0}}),null);
  const progress=m.progress();
  assert.deepEqual([progress.disk,progress.disk_stalled_s,progress.held],[null,0,null]);
});

test("a run outranked for CPU by a weighted spinner, but progressing, is never held, however long past its stall and lifecycle bounds it runs",t=>{
  rejectLiveTestEffects(t);
  const m=observedMeasurement(2,2);
  assert.equal(m.sample(0),null);
  assert.equal(m.sample(8000,{cpu:{usageUsec:1000000,waitingUsec:7000000}}),null);
  const progress=m.progress();
  assert.deepEqual([progress.wall_s,progress.cpu_lost_s,progress.stalled_s,progress.outside_s,progress.held],[8,7,0,1,null]);

  // The same wall time and actual CPU with no runnable wait spends the stall bound.
  const sleeping=observedMeasurement(2,2);
  sleeping.sample(0);
  assert.match(sleeping.sample(8000,{cpu:{usageUsec:1000000,waitingUsec:0}})!,/stall bound of 2 s/);
});

test("a run whose step start waits in the line is not held, and the status names that start and since when",t=>{
  const {root}=observeFilesystem(t),runs=join(root,"runs"),run=join(runs,`core-${COMMIT.slice(0,12)}-current`);
  mkdirSync(run,{recursive:true});
  const m=observedMeasurement(3);
  const wait={kind:"memory" as const,id:"own",what:"step start of the full check's gate run",rank:"full-check" as const,since:"2026-11-19T10:00:00.000Z"};
  m.sample(0,{wait});
  assert.equal(m.sample(5000,{wait}),null);
  const progress=m.progress(true);
  assert.equal(progress.waited_s.memory,5);
  writeFileSync(join(run,MEASUREMENT_PROGRESS),JSON.stringify(progress));
  const live=liveMeasurement(runs,COMMIT,p=>measuring(p,()=>identity));
  assert.ok(live,"the live measurement is found by its commit");
  assert.equal(liveMeasurement(runs,COMMIT,p=>measuring(p,()=>({...identity,start:"reused"}))),null);
  assert.deepEqual([live.progress.waiting?.id,live.progress.waiting?.what],[wait.id,wait.what]);
  const status=fullCheckStatus(readState(join(root,"absent")),{main:null,verified:null,unverified:null,landedAt:()=>"",controller:null,count:null,
    measurement:live,now:new Date(live.progress.updated_at)});
  assert.match(statusText(status),new RegExp(`^measuring: ${run} \\(full-check rank\\): ran 0 cpu-s in 5 s, stalled 0 of 3 s, lost 0 s to higher-ranked CPU work, waited memory 5 s; `
    +`its step start of the full check's gate run \\(own\\) waits in its memory line since \\S+, 0 min$`,"m"));
  assert.doesNotMatch(statusText(status),/waits for disk/);
});

test("a run's wait in its own line says why it waits as its line decides it now, read anew at each sample, and a new wait replaces the old one",t=>{
  // core-1267d9908184-20261220T143046Z at 14:41:36Z (#1728): native-counts behind its run's running steps, tooling the largest.
  const {root}=observeFilesystem(t),own=join(root,"ledger"),group="/run-slice",GiB=2**30,me=identity;
  const gate="gate run /runs/core-1267d",tenth=(tenths:number)=>Math.round(tenths*GiB/10);
  const entry:StartedJob={version:STARTED_VERSION,id:"run",rank:"culprit-search",what:gate,key:null,owner:me,measure:{cgroup:group},peakBytes:null,toCome:0,since:"2026-12-20T14:30:59Z"};
  const steps=(tooling:number)=>stepsGrowth([{name:"tests",peak:tenth(111),charge:tenth(10)},{name:"program-oracles",peak:tenth(41),charge:tenth(3)},{name:"tooling",peak:tenth(tooling),charge:0}]);
  const inSlice=()=>group,live=()=>true;
  // The line's own figures beside the machine's: available memory and the landing's kept headroom.
  const seen=(available:number,kept=0)=>():AdmissionObservation=>({availableBytes:tenth(available),memoryFullAvg10:0,landingChargeBytes:null,landingP90Bytes:0,
    landingPeaks:{whole:0,legacy:0,wholeBytes:0,legacyBytes:0},landingProtectionBytes:tenth(kept),growth:startedGrowth(own,{cgroupCharge:()=>0,processCharge:()=>0,wallNow:()=>0},live)});
  assert.equal(runLineWait(own,group,seen(182),inSlice,live),null,"nothing waits");
  const leave=enterLine(own,{id:"native-counts",rank:"culprit-search",arrived:1,...me,what:`native-counts of ${gate}`});
  writeStarted(own,gateRunEntry(entry,steps(158),null,{}));
  const first=runLineWait(own,group,seen(182),inSlice,live)!;
  assert.deepEqual([first.id,first.reason],["native-counts",
    `-11.5 GiB of room (18.2 GiB available, 29.7 GiB still to come for 1 started job, most for ${gate} (29.7 GiB; its largest step: tooling, 15.8 GiB)) is below the 4.0 GiB start floor`]);
  assert.equal(runLineWait(own,"/another-slice",seen(182),inSlice,live),null,"a wait outside the run's slice is not its own");
  assert.equal(runLineWait(own,group,seen(400),inSlice,live)?.reason,undefined,"a reading the decision would start it at names no reason");
  const m=observedMeasurement(3600);
  m.sample(0,{wait:first});
  writeStarted(own,gateRunEntry(entry,steps(120),null,{}));
  m.sample(5000,{wait:runLineWait(own,group,seen(182),inSlice,live)});
  const progress=m.progress(true);
  assert.equal(progress.waiting?.observed_since,new Date(0).toISOString(),"the same wait keeps when it was first seen");
  const status=(waiting:MeasurementProgress)=>statusText(fullCheckStatus(readState(join(root,"absent")),{main:null,verified:null,unverified:null,landedAt:()=>"",controller:null,count:null,
    measurement:{run:"/runs/core-1267d",progress:waiting},now:new Date(65_000)}));
  assert.match(status(progress),new RegExp(`its native-counts of ${gate} \\(native-counts\\) waits in its memory line since 1970-01-01T00:00:00\\.000Z, 1 min: `
    +`-7\\.7 GiB of room \\(18\\.2 GiB available, 25\\.9 GiB still to come for 1 started job, most for ${gate} \\(25\\.9 GiB; its largest step: tooling, 12\\.0 GiB\\)\\) is below the 4\\.0 GiB start floor$`,"m"),
    "why it waits is the newest reading");
  // Controls: a wait the machine or the landing's headroom holds alone says so.
  // core-7dabfe3787f7-20261220T112238Z full-check.log:945: 2.6 GiB available, below the floor before any sibling is counted.
  m.sample(6000,{wait:runLineWait(own,group,seen(26),inSlice,live)});
  assert.match(status(m.progress(true)),/: -23\.3 GiB of room \(2\.6 GiB available, 25\.9 GiB still to come/);
  // Line 1357: the landing's kept headroom alone took all 13.6 GiB available.
  m.sample(7000,{wait:runLineWait(own,group,seen(136,159),inSlice,live)});
  assert.match(status(m.progress(true)),/: -28\.2 GiB of room \(13\.6 GiB available, 15\.9 GiB kept for the landing, 25\.9 GiB still to come/);
  writeStarted(own,{...entry,toCome:0});
  m.sample(8000,{wait:runLineWait(own,group,seen(26),inSlice,live)});
  assert.match(status(m.progress(true)),/1 min: 2\.6 GiB of room \(2\.6 GiB available\) is below the 4\.0 GiB start floor$/m,"with nothing still to come, the reason names no started job");
  // The step starts and the next one waits: the receipt names the new wait from when it was seen.
  leaveLine(leave);
  enterLine(own,{id:"gjs-c",rank:"culprit-search",arrived:2,...me,what:`gjs-c of ${gate}`});
  m.sample(10_000,{wait:runLineWait(own,group,seen(26),inSlice,live)});
  assert.deepEqual([m.progress(true).waiting?.id,m.progress(true).waiting?.observed_since],["gjs-c",new Date(10_000).toISOString()]);
});

test("a run's resume in the machine's line after its disk wait is a memory wait of the run: its bound is not spent by it, as a wait no line names spends it",t=>{
  // A 900 s stall bound, 890 s of it spent waiting for disk; the release build then resumes the run in the machine's line and waits 11 s for memory there.
  const {root}=observeFilesystem(t),machine=join(root,"machine"),me=identity,run="run-entry";
  const seen=(available:number)=>():AdmissionObservation=>({availableBytes:available*GiB,memoryFullAvg10:0,landingChargeBytes:null,landingP90Bytes:0,
    landingPeaks:{whole:0,legacy:0,wholeBytes:0,legacyBytes:0},landingProtectionBytes:0,growth:[]});
  const live=()=>true;
  assert.equal(runResumeWait(machine,run,seen(3),live),null,"nothing resumes the run");
  enterLine(machine,{id:"other",rank:"agent",arrived:1,...me,what:"an agent build"});
  assert.equal(runResumeWait(machine,run,seen(3),live),null,"another job's wait is not the run's");
  enterLine(machine,{id:"resume",rank:"culprit-search",arrived:1000,...me,what:"the release build, resuming full check run core",resumes:run});
  const resume=runResumeWait(machine,run,seen(3),live)!;
  assert.deepEqual([resume.kind,resume.id,resume.rank,resume.since,resume.reason],["memory","resume","culprit-search",new Date(1000).toISOString(),
    "3.0 GiB of room (3.0 GiB available) is below the 4.0 GiB start floor"]);
  const bounded=(wait:typeof resume|null)=>{
    const m=observedMeasurement(900);
    assert.equal(m.sample(0,{disk}),null);
    // The disk admits at 890 s: its record goes, and the resume (or nothing a line names) is what the run waits on.
    assert.equal(m.sample(890_000,{wait}),null);
    return {held:m.sample(901_000,{wait}),progress:m.progress()};
  };
  const resumed=bounded(resume);
  assert.equal(resumed.held,null,"the resume's memory wait is a wait");
  assert.deepEqual([resumed.progress.disk_stalled_s,resumed.progress.waited_s.memory],[890,11],"the disk wait keeps its own accounting");
  assert.match(bounded(null).held!,/stall bound of 900 s/,"control: the same 11 s that no line names spends the bound");
});

for (const lifecycle of [null, 12]) test(`the handoff diagnostic uses the live measurement's ${lifecycle === null ? "stall" : "lifecycle"} bound`, () => {
  const m = observedMeasurement(9, lifecycle);
  m.sample(0);
  const target = "f".repeat(40), bound = lifecycle ?? 9;
  const selection = {...selectController({main: COMMIT, verified: null}, null),
    handoff: {target, since: new Date(0).toISOString()}};
  const render = (age: number) => statusText(fullCheckStatus(emptyState(), {
    main: target, verified: null, unverified: null, landedAt: () => "", controller: {pid: 1, alive: true},
    count: null, selection, measurement: {run: "/fixture", progress: m.progress(true)}, now: new Date(age),
  }));
  assert.doesNotMatch(render(bound * 1000 - 1), /handoff exceeds/);
  assert.match(render(bound * 1000), new RegExp(`handoff exceeds the measurement inactivity bound \\(${bound} s\\)`));
});

for(const slow of [false,true])test(`a run holding memory at no CPU, none of its starts waiting, is held at its stall bound${slow?", however slowly it came to hold it":""}`,t=>{
  rejectLiveTestEffects(t);
  const started=slow?3000:0,m=observedMeasurement(2,null,started);
  assert.equal(m.sample(started,{wait:null}),null,"setup spends none of the bound");
  assert.equal(m.sample(started+1000,{wait:null}),null);
  assert.match(m.sample(started+2000,{wait:null})!,/^full check run made no progress outside waits for its stall bound of 2 s:/);
  assert.deepEqual([m.progress().stalled_s,m.progress().wall_s],[2,2]);
});

for(const rank of ["culprit-search","full-check"] as const)test(`a ${rank} measurement's processes are killed in its rank's turn, and its receipt names the rank`,t=>{
  rejectLiveTestEffects(t);
  let score=String(OOM_SCORE["full-check"]);
  placeForOom(rank,line=>assert.fail(line),{read:()=>score,write:value=>{score=value;}});
  assert.equal(Number(score),OOM_SCORE[rank]);
  const bound=new MeasurementBound({stall_s:30,lifecycle_s:null,cpu_s:null},0);
  bound.observe({now:0,wallNow:0,cpu:{usageUsec:0,waitingUsec:0},wait:null,disk:null});
  const progress=bound.progress({writer:identity,group:"/"+rank,rank,live:false,updated_at:"1970-01-01T00:00:00.000Z",held:null});
  assert.equal(progress?.rank,rank);
});

function observedScope(closeOnKill=false){
  let now=0,started=false,samples=0,killed=false,tick:(()=>void)|undefined;
  const events=new EventEmitter();
  const child=Object.assign(events,{kill:(signal?:number|NodeJS.Signals)=>{
    assert.equal(signal,"SIGKILL");killed=true;
    if(closeOnKill)events.emit("close",null,signal);
    return true;
  }});
  const ready=new PassThrough();
  const status=scopeStatus(child,ready,{
    now:()=>now,asked:0,expired:()=>false,onReady:()=>{started=true;},sample:()=>{samples++;},
    watch:poll=>{tick=poll;return ()=>{tick=undefined;};},
  });
  return {status,started:()=>started,samples:()=>samples,killed:()=>killed,
    advance:(ms:number)=>{now=ms;tick?.();},
    ready:()=>ready.write("r"),
    close:(code:number|null,signal:NodeJS.Signals|null)=>child.emit("close",code,signal)};
}

test("a scope that never brings the run's command into its slice holds the run at its setup bound, naming the stage, with nothing of the run measured",async t=>{
  rejectLiveTestEffects(t);
  const scope=observedScope(true);
  scope.advance(MEASUREMENT_SETUP_HANG_MS-1);
  assert.equal(scope.killed(),false);
  scope.advance(MEASUREMENT_SETUP_HANG_MS);
  await assert.rejects(scope.status,error=>{
    assert.match(measurementFailure("starting the run's scope nts-full-check-measure-fixture",error),
      /full check measurement setup, starting the run's scope nts-full-check-measure-fixture: HostStateError: the run's command did not reach its slice within 30 s/);
    return true;
  });
  scope.ready();
  assert.deepEqual([scope.started(),scope.samples(),scope.killed()],[false,0,true]);
});

test("an external signal before scope readiness still reaches the supervisor",async t=>{
  rejectLiveTestEffects(t);
  const scope=observedScope();
  scope.close(null,"SIGTERM");
  assert.deepEqual(await scope.status,{code:null,signal:"SIGTERM"});
  assert.deepEqual([scope.started(),scope.samples(),scope.killed()],[false,0,false]);
});

test("an ordinary exit before scope readiness still holds setup",async t=>{
  rejectLiveTestEffects(t);
  const scope=observedScope();
  scope.close(143,null);
  await assert.rejects(scope.status,/systemd-run ended \(exit 143\) before the run's command reached its slice/);
  assert.deepEqual([scope.started(),scope.samples(),scope.killed()],[false,0,false]);
});

for(const [what,code,signal] of [["exits 3",3,null],["is killed by a signal",null,"SIGKILL"]] as const)test(`a run whose command ${what} preserves how the scope ended`,async t=>{
  rejectLiveTestEffects(t);
  const scope=observedScope();
  scope.ready();
  assert.ok(scope.started());
  scope.close(code,signal);
  assert.deepEqual(await scope.status,{code,signal});
  assert.deepEqual([scope.samples(),scope.killed()],[1,false]);
});

test("a run that spins after its last step is held at its lifecycle bound, with no step progress named",t=>{
  rejectLiveTestEffects(t);
  const m=observedMeasurement(60,2);
  assert.equal(m.sample(0,{steps:{events:1,running:1}}),null);
  assert.equal(m.sample(1000,{steps:{events:2,running:0},cpu:{usageUsec:1000000,waitingUsec:0}}),null);
  assert.equal(m.sample(2000,{steps:{events:2,running:0},cpu:{usageUsec:2000000,waitingUsec:0}}),null);
  assert.match(m.sample(3000,{steps:{events:2,running:0},cpu:{usageUsec:3000000,waitingUsec:0}})!,
    /^full check run made no step progress for its lifecycle bound of 2 s: no step ran, started or finished for 2 s of its own time: in 3 s it ran 3\.0 cpu-s/);
  const progress=m.progress();
  assert.deepEqual([progress.outside_s,progress.stalled_s,progress.cpu_s],[2,0,3]);
});

type ObservedCandidate = {
  landingContract?: boolean;
  ranks?:string[];
  slice?:string;
  run?:(request:CandidateCommand, launcher:NodeJS.ProcessEnv, supervisor:readonly string[])=>number|SpawnSyncReturns<string>;
};

function spawnResult(status:number|null,stdout="",signal:NodeJS.Signals|null=null):SpawnSyncReturns<string>{
  return {pid:1,status,signal,stdout,stderr:"",output:[null,stdout,""]};
}

function observedGate(t:TestContext,parentSlice?:string, configuration:{bench?:boolean;skipTarget?:boolean;ownHistory?:boolean}={}){
  const repo=observedRepository(t), installed=join(repo.root,"installed"),lines:string[]=[];
  const landingHome=join(repo.root,"landing-receipts");
  const paths=configuration.bench?{...repo.layout,tree:repo.layout.bench,target:repo.layout.benchTarget}:repo.layout;
  const controller=configuration.bench?paths.controllerRun:repo.dir;
  mkdirSync(controller,{recursive:true});
  const owned=configuration.ownHistory?ownMemory(join(repo.root,"observations")):undefined;
  const launches:{kind:"setup"|"ranks"|"slice-name"|"run";commit:string;node?:string;request?:CandidateCommand;parent?:string;supervisor?:readonly string[];env?:NodeJS.ProcessEnv}[]=[];
  const variants=new Map<string,ObservedCandidate&{node:string}>();
  let at="";
  const launch=(node:string,args:readonly string[],options:{input?:string;stdio?:unknown[];env?:NodeJS.ProcessEnv})=>{
    if(args[0]==="--version")return spawnResult(0,"v"+node.split("/").at(-3)+"\n");
    const request=JSON.parse(options.input!) as CandidateCommand;
    assert.equal(request.tree,paths.tree);
    assert.equal(typeof options.stdio?.[8],"number","the open tree lock reaches the candidate");
    assert.equal(GateResource.tryAcquire(paths.tree+".lock"),null,"the tree lock is still held");
    if(request.command.includes("--input-type=module")){
      const ranks=request.command[3]?.includes("PRIORITIES")??false;
      const parent=ranks?undefined:(JSON.parse(request.command.at(-2)!) as {NTS_TOOLING_SLICE:string}).NTS_TOOLING_SLICE;
      launches.push({kind:ranks?"ranks":"slice-name",commit:at,node,request,parent,env:options.env});
      const receipt=request.command.at(-1)!;
      mkdirSync(dirname(receipt),{recursive:true});
      const variant=variants.get(at);
      writeFileSync(receipt,ranks?JSON.stringify(variant?.ranks??["full-check","culprit-search"]):
        variant?.slice??childSlice(parent,"run"+"a".repeat(32)));
      return spawnResult(0);
    }
    if(request.command[1]===join(paths.tree,"tooling/gate/verdict-contract.ts")){
      writeFileSync(request.command.at(-1)!,JSON.stringify(fixtureContract()));
      return spawnResult(0);
    }
    launches.push({kind:"run",commit:at,node,request,supervisor:args,env:options.env});
    assert.equal(request.command.at(-1),at);
    const outcome=variants.get(at)?.run?.(request,options.env!,args)??0;
    const completed=typeof outcome==="number"?spawnResult(outcome):outcome;
    const report=join(request.run,"summary.json");
    if(completed.status!==null&&completed.status!==124&&completed.signal===null&&!existsSync(report)){
      const selected=request.owned.NTS_GATE_STEPS?.split(" ")??[];
      writeFileSync(report,JSON.stringify({
        identities:{commit:at},environment:{canonical:true},executed:selected,
        steps:selected.map(name=>({name,verdict:completed.status===0?"PASS":"FAIL"})),
      }));
    }
    return completed;
  };
  repo.absent.add("/.cargo/config");
  repo.absent.add("/.cargo/config.toml");
  const queries: Record<string, ObservedCommand> = {
    rustup(_exe,args){assert.deepEqual(args,["override","list"]);return spawnResult(0,"no overrides\n");},
    git(_exe,args,options){
      assert.equal(options.cwd,paths.tree);
      const request=["rev-parse","--verify","--end-of-options",`${at}^{tree}`];
      assert.deepEqual(args,gitArguments(request));
      return spawnResult(0,repo.git.run(request));
    },
  };
  for(const [command,observe] of Object.entries(queries))repo.commands.set(command,observe);
  repo.commands.set("sh",(_exe,args,options)=>{
    at=args[1]!;
    assert.equal(args[0],join(controller,"tooling/gate/pinned.sh"));
    assert.equal(options.env?.NTS_GATE_SETUP_ONLY,"1");
    assert.equal(typeof options.stdio?.[8],"number");
    launches.push({kind:"setup",commit:at});
    if(!configuration.skipTarget)mkdirSync(options.env!.CARGO_TARGET_DIR!,{recursive:true});
    for(const module of ["tooling/gate/ranks.ts","tooling/gate/tooling-slice.ts","tooling/gate/run-lifecycle.ts"]){
      mkdirSync(dirname(join(paths.tree,module)),{recursive:true});
      writeFileSync(join(paths.tree,module),"provided");
    }
    if(variants.get(at)?.landingContract)writeFileSync(join(paths.tree,"tooling/gate/verdict-contract.ts"),"provided");
    return spawnResult(0);
  });
  const host=suppliedHost({machineWidth:()=>24,now:()=>0,wallNow:()=>1_790_000_000_000});
  const gate=pinnedGate(paths,controller,line=>lines.push(line),{host,owned,landingHome,verdictStore:{read:readFileSync},nodeInstallations:installed,
    pin:(_root,commit)=>variants.get(commit!)!.node,
    env:{HOME:repo.root,CARGO_HOME:join(repo.root,"cargo"),RUSTUP_HOME:join(repo.root,"rustup"),NTS_TOOLING_SLICE:parentSlice},
  });
  return {
    gate,lines,paths,launches,controller,owned,landingHome,
    add(version:string,options:ObservedCandidate&{available?:boolean}={}){
      const commit=repo.commit({".tool-versions":"nodejs "+version+"\n"},"candidate "+variants.size);
      variants.set(commit,{node:version,...options});
      const node=join(installed,version,"bin/node");
      repo.commands.set(node,options.available===false?()=>spawnResult(1):launch);
      return {node,commit};
    },
  };
}

test("the full check launches each measured commit with its pin, including historical commits",async t=>{
  const launcherSlice=childSlice(RANK_SLICES.agent,"t00000000");
  const f=observedGate(t,launcherSlice);
  const old=f.add("99.1.0"),next=f.add("99.2.0"),missing=f.add("99.3.0",{available:false});
  for(const {node,commit} of [old,next]){
    const result=f.gate.run(commit,["tooling"],"pin");
    assert.equal(result.verdict,"green",JSON.stringify(result.reasons));
    assert.deepEqual(f.launches.filter(row=>row.commit===commit).map(row=>[row.kind,row.node]),[["setup",undefined],["slice-name",node],["run",node]]);
  }
  const unavailable=f.gate.run(missing.commit,["tooling"],"missing");
  assert.equal(unavailable.verdict,"held");
  assert.match(unavailable.reasons.tooling!,/asdf install nodejs 99\.3\.0/);
  const historical=f.gate.run(old.commit,["tooling"],"historical-reuse-fallback",undefined,{reuseLanding:true});
  assert.equal(historical.verdict,"green",JSON.stringify(historical.reasons));
  assert.deepEqual(historical.steps,{tooling:"PASS"},"a historical candidate without a portable contract executes the requested check");
  assert.equal(f.launches.at(-1)?.request?.owned.NTS_MEMORY_PRIORITY,"full-check");
  const assertPlacement=(from:number,parent:string,rank:string,tooling?:string)=>{
    const [naming,run]=f.launches.slice(from).filter(row=>row.kind==="slice-name"||row.kind==="run");
    assert.equal(naming?.parent,parent);
    const slice=childSlice(parent,"run"+"a".repeat(32));
    assert.equal(run?.request?.owned.NTS_TOOLING_SLICE,slice,"the candidate's historical name reaches the runner");
    assert.equal(run?.request?.owned.NTS_MEMORY_PRIORITY,rank);
    assert.equal(run?.request?.owned.NTS_TOOLING_FILES,tooling);
    assert.deepEqual(run?.supervisor?.slice(5,7),[slice,rank],"the measurement supervisor receives the same slice and rank");
  };
  for(const rank of ["culprit-search","full-check"] as const){
    await t.test(`a ${rank} run stays in the enclosing tooling slice`,()=>{
      const from=f.launches.length;
      const probe=f.gate.run(next.commit,["tooling"],rank==="culprit-search"?"core-probe":"core",undefined,
        rank==="culprit-search"?{rank}:undefined);
      assert.equal(probe.verdict,"green",JSON.stringify(probe.reasons));
      assertPlacement(from,launcherSlice,rank);
    });
  }
  const predates=f.add("99.2.0",{ranks:["full-check"]});
  const from=f.launches.length;
  const fallback=f.gate.run(predates.commit,["tooling"],"core-probe",undefined,{rank:"culprit-search"});
  assert.equal(fallback.verdict,"green",JSON.stringify(fallback.reasons));
  assertPlacement(from,launcherSlice,"full-check");
  assert.ok(f.lines.includes(`${predates.commit.slice(0,12)} predates the culprit-search rank; measuring it at full-check`));
  const narrowFrom=f.launches.length;
  const narrowed=f.gate.run(next.commit,["tooling"],"narrowed-probe",undefined,{rank:"culprit-search",tooling:["tooling/b.test.ts","tooling/a.test.ts"]});
  assert.equal(narrowed.verdict,"green",JSON.stringify(narrowed.reasons));
  assertPlacement(narrowFrom,launcherSlice,"culprit-search","tooling/a.test.ts\ntooling/b.test.ts");

  await t.test("a candidate naming an agent slice for a standalone culprit probe is held before measurement",subtest=>{
    const standalone=observedGate(subtest);
    const parent=RANK_SLICES["culprit-search"];
    const good=standalone.add("99.2.0");
    const placed=standalone.gate.run(good.commit,["tooling"],"standalone",undefined,{rank:"culprit-search"});
    assert.equal(placed.verdict,"green",JSON.stringify(placed.reasons));
    assert.equal(standalone.launches.find(row=>row.kind==="slice-name")?.parent,parent);
    assert.equal(standalone.launches.at(-1)?.request?.owned.NTS_TOOLING_SLICE,childSlice(parent,"run"+"a".repeat(32)));
    const wrongSlice=childSlice(RANK_SLICES.agent,"r00000000");
    const wrong=standalone.add("99.2.1",{slice:wrongSlice});
    const held=standalone.gate.run(wrong.commit,["tooling"],"wrong-parent",undefined,{rank:"culprit-search"});
    assert.equal(readFileSync(join(held.run,"tooling-slice"),"utf8"),wrongSlice);
    assert.equal(held.verdict,"held");
    assert.equal(held.reasons.tooling,`Error: measurement slice ${wrongSlice} must be a direct child of ${parent}`);
    assert.equal(standalone.launches.some(row=>row.commit===wrong.commit&&row.kind==="run"),false,
      "the measurement supervisor never starts");
    const grandchild=childSlice(childSlice(parent,"r00000000"),"r00000001");
    const tooDeep=standalone.add("99.2.2",{slice:grandchild});
    const heldGrandchild=standalone.gate.run(tooDeep.commit,["tooling"],"indirect-parent",undefined,{rank:"culprit-search"});
    assert.equal(heldGrandchild.reasons.tooling,`Error: measurement slice ${grandchild} must be a direct child of ${parent}`);
    assert.equal(standalone.launches.some(row=>row.commit===tooDeep.commit&&row.kind==="run"),false);
  });
});

function supervisorHistory(args:readonly string[], launcher:NodeJS.ProcessEnv, controller:string): NodeJS.ProcessEnv {
  const argument=args[8], grants=args[9]?.startsWith("--observations=")?JSON.parse(args[9].slice("--observations=".length)) as NodeJS.ProcessEnv:{};
  // The main control uses the supervisor's old module-relative history. The
  // supervisor names it in the line it admits the run in: the fixture's own,
  // standing for the machine's when the fixture grants none.
  return {NTS_GATE_COSTS_DIR:argument?.startsWith("--history=")
    ? argument.slice("--history=".length) : dirname(historyFile(launcher,controller)),
    [LINE_ENV]:grants[LINE_ENV]??join(controller,"supervisor-line")};
}

test("the nightly bench build persists its peak for the next admission from controller-run",t=>{
  const f=observedGate(t,undefined,{bench:true});
  // The run stands for the candidate's recorder, which decides whether a peak
  // is possible on the machine its own observations describe: the fixture's.
  const key=runKey("bench-build"), peak=12*GiB;
  const machine=hostObservations(ownMemory(join(f.controller,"bench-peak-observations")));
  const first=f.add("99.1.0",{run:(request, launcher, supervisor)=>{
    const env=supervisorHistory(supervisor,launcher,f.controller);
    const history=historyFile(env);
    assert.equal(keyPeak(key,env,machine),null);
    const warning=recordJobPeak(key,peak,env,machine);
    assert.equal(warning,undefined,`memory: ${key}'s peak is not in its history ${history}: ${warning}`);
    assert.equal(history,historyFile(request.owned));
    return 0;
  }});
  const firstRun=f.gate.run(first.commit,["build"],"bench-build");
  assert.equal(firstRun.verdict,"green",JSON.stringify(firstRun.reasons));
  const next=f.add("99.1.1",{run:(request, launcher, supervisor)=>{
    const history=supervisorHistory(supervisor,launcher,f.controller);
    assert.equal(historyFile(history),historyFile(request.owned));
    assert.equal(keyPeak(key,history,machine),peak);
    return 0;
  }});
  const nextRun=f.gate.run(next.commit,["build"],"bench-build");
  assert.equal(nextRun.verdict,"green",JSON.stringify(nextRun.reasons));
  assert.equal(existsSync(join(f.controller,"target")),false);
});

test("the history handoff leaves the candidate launcher's environment byte-identical",t=>{
  const f=observedGate(t,undefined,{bench:true,ownHistory:true});
  const {commit,node}=f.add("99.1.0");
  const run=f.gate.run(commit,["build"],"bench-build");
  assert.equal(run.verdict,"green",JSON.stringify(run.reasons));
  const supervised=f.launches.find(row=>row.kind==="run")!;
  const launcher=f.launches.find(row=>row.kind==="slice-name")!.env!;
  const direct=candidateCommand(node,supervised.request!,launcher,{},(_program,_args,options)=>
    spawnResult(0,JSON.stringify(options.env)));
  assert.equal(JSON.stringify(supervised.env),direct.stdout);
});

test("core, wide and probes admit against the same target history as their candidate", t=>{
  const f=observedGate(t);
  const {commit}=f.add("99.1.0",{run:(request, launcher, supervisor)=>{
    const history=historyFile(supervisorHistory(supervisor,launcher,f.controller));
    assert.equal(request.owned.CARGO_TARGET_DIR,f.paths.target);
    assert.equal(history,historyFile(request.owned));
    assert.ok(existsSync(dirname(history)));
    return 0;
  }});
  for(const label of ["core","wide","core-probe","wide-probe"]){
    const run=f.gate.run(commit,["build"],label);
    assert.equal(run.verdict,"green",JSON.stringify(run.reasons));
  }
});

test("the supervisor uses the history explicitly owned by its fixture",t=>{
  const f=observedGate(t,undefined,{ownHistory:true});
  const {commit}=f.add("99.1.0",{run:(request, launcher, supervisor)=>{
    assert.equal(request.owned.NTS_GATE_COSTS_DIR,f.owned!.NTS_GATE_COSTS_DIR);
    assert.equal(historyFile(supervisorHistory(supervisor,launcher,f.controller)),historyFile(request.owned));
    const observations=JSON.parse(supervisor[9]!.slice("--observations=".length)) as NodeJS.ProcessEnv;
    assert.equal(observations.NTS_HOST_OBSERVATIONS,f.owned!.NTS_HOST_OBSERVATIONS);
    assert.equal(observations.NTS_MEMORY_LEDGER,f.owned!.NTS_MEMORY_LEDGER);
    assert.equal(launcher.NTS_HOST_OBSERVATIONS,undefined);
    assert.equal(launcher.NTS_MEMORY_LEDGER,undefined);
    return 0;
  }});
  const run=f.gate.run(commit,["build"],"core");
  assert.equal(run.verdict,"green",JSON.stringify(run.reasons));
});

test("a missing bench target holds the build by name before starting the supervisor",t=>{
  const f=observedGate(t,undefined,{bench:true,skipTarget:true});
  const {commit}=f.add("99.1.0");
  const run=f.gate.run(commit,["build"],"bench-build");
  assert.equal(run.verdict,"held");
  assert.ok(run.reasons.build?.includes(`full check bench-build scheduling history ${join(f.paths.target,"gate-costs")}`),JSON.stringify(run.reasons));
  assert.match(run.reasons.build!,/ENOENT/);
  assert.equal(f.launches.some(row=>row.kind==="run"),false);
  assert.equal(existsSync(f.paths.target),false);
  assert.equal(existsSync(join(f.controller,"target")),false);
});

test("after a measured run, still under its gate-tree lock, the full check retains its target's incremental state and the verdict stands",t=>{
  const f=observedGate(t),profile=join(f.paths.target,"nts-dev"),unit=join(profile,"incremental/unit-0abc");
  const {commit}=f.add("99.1.0",{run:()=>{
    for(const name of ["s-a-b-c","s-d-e-f"])mkdirSync(join(unit,name),{recursive:true});
    for(const name of ["s-a-b.lock","s-d-e.lock"])writeFileSync(join(unit,name),"");
    writeFileSync(join(profile,".cargo-lock"),"");
    utimesSync(join(unit,"s-a-b-c"),new Date(1700000000),new Date(1700000000));
    return 0;
  }});
  const result=f.gate.run(commit,["tooling"],"retention");
  assert.equal(result.verdict,"green",JSON.stringify(result.reasons)+"\n"+f.lines.join("\n"));
  assert.deepEqual(readdirSync(unit).sort(),["s-d-e-f","s-d-e.lock"]);
  assert.ok(f.lines.some(line=>line.startsWith(`incremental retention ${profile}: retained: kept 1 crate dirs, removed 0 and 1 older sessions`)),f.lines.join("\n"));
  assert.ok(f.lines.includes(`incremental retention ${join(f.paths.target,"clippy","debug")}: absent`));
  const lock=GateResource.tryAcquire(f.paths.tree+".lock");assert.ok(lock);lock.close();
});

test('red full-check runs retain their verdict and request a standalone candidate with its own ledger',t=>{
  const f=observedGate(t),completed:string[]=[];
  for(const label of ["core","core-probe","wide"]){
    const {node,commit}=f.add("99.1.0",{run:request=>{
      assert.equal(request.tree,f.paths.tree);
      assert.equal(request.owned.NTS_MEMORY_LEDGER,runLedger(request.run));
      completed.push(request.run);
      return 1;
    }});
    const result=f.gate.run(commit,["tooling"],label);
    assert.equal(result.verdict,"red",JSON.stringify(result.reasons)+"\n"+f.lines.join("\n"));
    assert.equal(f.launches.at(-1)?.node,node);
    assert.ok(f.launches.at(-1)?.request?.run.includes(label));
    assert.equal(f.launches.at(-1)?.request?.standalone,true,"the measured version creates its own canonical environment");
  }
  assert.equal(new Set(completed).size,3);
});

test("full-check measurements declare the native count protocol independently of the base", t => {
  const f = observedGate(t);
  const { commit } = f.add("99.1.0");
  for (const [label, steps, base, expected] of [
    ["count-seed", ["native-counts"], "seed", ["1", "seed"]],
    ["core", ["tooling", "native-counts"], "/store/base", ["1", "/store/base"]],
    ["core-probe", ["native-counts"], undefined, ["1", undefined]],
    ["wide", ["tooling"], "/store/base", [undefined, undefined]],
  ] as const) {
    f.gate.run(commit, steps, label, undefined, { countBase: base });
    const launch = f.launches.at(-1);
    assert.equal(launch?.kind, "run");
    const owned = launch?.request?.owned;
    assert.deepEqual([owned?.NTS_COUNT_PROTOCOL, owned?.NTS_COUNT_BASE], expected);
    const command = launch?.request?.command;
    if (label === "count-seed") {
      assert.deepEqual(command?.slice(1), [join(f.controller, "tooling/gate/pinned.sh"), "--environment-ready", "--count-seed", commit]);
      assert.equal(launch?.request?.tree, f.paths.tree);
      assert.equal(owned?.NTS_BIN, join(f.paths.target, "release/nts"));
    } else {
      assert.deepEqual(command?.slice(1), [join(f.controller, "tooling/gate/pinned.sh"), "--environment-ready", commit]);
    }
  }
});

test("a mixed probe uses the controller gate for counts and the candidate gate for tooling", t => {
  const f = observedGate(t);
  const { commit } = f.add("99.1.0", { run: request => {
    const step = request.owned.NTS_GATE_STEPS!;
    writeFileSync(join(request.run, step + ".log"), step + "\n");
    if (step === "tooling") writeFileSync(join(request.run, TOOLING_RAW_LOG), "raw failure evidence\n");
    return step === "native-counts" ? 1 : 0;
  } });
  const controller = f.add("99.1.0").commit;
  const steps = ["tooling", "native-counts"];
  const countSnapshot = "b".repeat(64);
  const result = f.gate.run(commit, steps, "core-probe", undefined, { countController: controller, countBase: "/store/base", countSnapshot });
  assert.deepEqual(result.steps, { tooling: "PASS", "native-counts": "FAIL" }, f.lines.join("\n"));
  const launches = f.launches.filter(call => call.kind === "run");
  assert.deepEqual(launches.map(call => call.request!.command.slice(2)), [
    ["--environment-ready", commit],
    ["--environment-ready", "--count-probe", join(f.controller, "tooling/bench/native-counts.ts"), countSnapshot, commit],
  ]);
  assert.deepEqual(launches.map(call => call.request!.owned.NTS_GATE_STEPS), steps);
  assert.equal(launches[1]!.request!.command[1], join(f.controller, "tooling/gate/pinned.sh"));
  const state = emptyState();
  state.probes.push({ step: "tooling", run: result.run, key: "mixed", verdict: "green", at: "2026-11-06T12:00:00Z" });
  const retained = dirname(result.run);
  assert.deepEqual([...controllerRunReferences(state, f.paths.runs).keys()], [basename(retained)]);
  assert.equal(dirname(launches[0]!.request!.run), retained);
  assert.equal(launches[1]!.request!.run, retained);
  for (const [file, text] of [["tooling.log", "tooling\n"], ["native-counts.log", "native-counts\n"], [TOOLING_RAW_LOG, "raw failure evidence\n"]]) {
    const path = resolve(result.run, readlinkSync(join(result.run, file!)));
    assert.ok(path.startsWith(retained + "/"));
    assert.equal(readFileSync(path, "utf8"), text);
  }
  for (const call of launches) assert.ok(existsSync(join(call.request!.run, "summary.json")));
});

for (const mode of ["missing", "complete", "partial", "unmeasured", "malformed", "full-step"] as const) {
  test(`landing blockers reuse respects fixture coverage (${mode})`, t => {
    const f = observedGate(t), kept = "cascade-with-no-root", other = "export-alias-identity";
    const sidecar = "blockers-fixtures.log";
    const keptRow = `  guard ok    ${kept}\n`, otherRow = `  FIXED       ${other}: no longer refuses\n`;
    const complete = keptRow + otherRow + "  2 fixture(s), 1 as expected, 1 needing a person\n";
    const { commit } = f.add("99.1.0", { landingContract: true, run: request => {
      assert.equal(request.owned.NTS_GATE_STEPS, "blockers");
      writeFileSync(join(request.run, sidecar), complete);
      return 0;
    } });
    const tree = new Git(f.controller).run(["rev-parse", `${commit}^{tree}`]);
    const source = join(f.landingHome, "landing", commit);
    if (mode === "complete" || mode === "partial" || mode === "unmeasured") {
      mkdirSync(source, { recursive: true });
      const evidence = mode === "partial" ? keptRow + `  reproduces  ${other}-extra\n  2 fixture(s), 2 as expected, 0 needing a person\n`
        : mode === "unmeasured" ? complete.replace("FIXED", "DID NOT LINK") : complete;
      writeFileSync(join(source, sidecar), evidence);
    }
    const receipt = recordLandingFixture(f.landingHome, commit, tree, ["blockers", "tests"]);
    if (mode === "complete") {
      assert.deepEqual(receipt.steps[0]!.blockerFixtures, [[kept, "guard ok"], [other, "FIXED"]]);
    }
    if (mode === "malformed") {
      receipt.steps[0]!.blockerFixtures = [[kept, "guard ok"], [other, "FIXED"], [other, "FIXED"]];
      writeFileSync(verdictPath(f.landingHome, commit), JSON.stringify(receipt));
    }
    rmSync(source, { recursive: true });

    const names = [kept, other], steps = ["blockers", "tests"];
    const result = f.gate.run(commit, steps, "core-probe", undefined,
      { reuseLanding: true, ...(mode === "full-step" ? {} : { blockers: names }) });
    assert.deepEqual(result.steps, { blockers: "PASS", tests: "PASS" }, [...Object.values(result.reasons), ...f.lines].join("\n"));
    const reuseBlockers = mode === "complete" || mode === "full-step";
    assert.deepEqual(result.reused, reuseBlockers ? steps : ["tests"]);
    assert.equal(f.launches.filter(call => call.kind === "run").length, reuseBlockers ? 0 : 1);
    if (mode === "full-step") {
      assert.equal(existsSync(join(result.run, sidecar)), false);
    } else {
      const observed = withBlockerSubjects({ base: commit, reverts: [], steps, run: result.run, verdict: "green", failed: [] });
      assert.deepEqual(observed.failures?.blockers, []);
      assert.equal(aimedAt(observed, { blockers: names }).verdict, "green");
    }
  });
}

test("a mixed blocker and native-count probe retains the candidate fixture evidence", t => {
  const f = observedGate(t), sidecar = "blockers-fixtures.log";
  const target = "a-namespace-ambient-ordinary-keys-require-matching-suppliers", skipped = "export-alias-identity";
  const log = `  reproduces  ${target}\n  NO OUTPUT   ${skipped}: emit-c wrote no program.c\n  2 fixture(s), 1 as expected, 1 needing a person\n`;
  const { commit } = f.add("99.1.0", { run: request => {
    if (request.owned.NTS_GATE_STEPS !== "blockers") return 0;
    writeFileSync(join(request.run, "blockers.log"), "blockers red\n");
    writeFileSync(join(request.run, sidecar), log);
    return 1;
  } });
  const controller = f.add("99.1.0").commit, steps = ["blockers", "native-counts"];
  const result = f.gate.run(commit, steps, "core-probe", undefined,
    { countController: controller, countBase: "/store/base", countSnapshot: "b".repeat(64) });
  assert.deepEqual(result.steps, { blockers: "FAIL", "native-counts": "PASS" });
  const targets = { blockers: [target] };
  const probe: Probe = { base: commit, run: result.run, reverts: [], steps, verdict: "red", failed: ["blockers"] };
  const linked = join(result.run, sidecar), original = join(dirname(result.run), "candidate", sidecar);
  assert.equal(resolve(result.run, readlinkSync(linked)), original);
  // The fixture filesystem exposes the link itself. Supply its followed bytes to the reader.
  rmSync(linked);
  writeFileSync(linked, readFileSync(original));
  assert.equal(aimedAt(withBlockerSubjects(probe), targets).verdict, "green");

  rmSync(linked);
  const saved = readMeasuredRun(result.run, commit, steps, { status: 1, signal: null });
  assert.equal(saved.verdict, "red");
  assert.equal(aimedAt(withBlockerSubjects({ ...probe, run: saved.run }), targets).verdict, "green", "the older combined receipt retains its candidate child");
  assert.equal(aimedAt(withBlockerSubjects(probe), { blockers: [skipped] }).verdict, "skip");

  rmSync(dirname(original), { recursive: true });
  assert.equal(aimedAt(withBlockerSubjects(probe), targets).verdict, "skip");
  assert.equal(aimedAt(withBlockerSubjects({ ...probe, verdict: "green", failed: [] }), targets).verdict, "skip");
});

test("a mixed probe retains the candidate report hold beside its count rows", t => {
  const f = observedGate(t);
  const interrupted = "gate report: could not write summary.tsv: ENOSPC: no space left on device";
  const { commit } = f.add("99.1.0", { run: request => {
    if (request.owned.NTS_GATE_STEPS !== "tooling") return 0;
    writeFileSync(join(request.run, "summary.json"), JSON.stringify({ verdict: "red", interrupted,
      identities: { commit }, environment: { canonical: true }, steps: [{ name: "tooling", verdict: "PASS" }] }));
    return 1;
  } });
  const controller = f.add("99.1.0").commit;
  const result = f.gate.run(commit, ["tooling", "native-counts"], "core-probe", undefined,
    { countController: controller, countBase: "/store/base", countSnapshot: "b".repeat(64) });
  const candidate = f.launches.find(call => call.kind === "run" && call.request?.owned.NTS_GATE_STEPS === "tooling")!.request!;
  assert.deepEqual(result, { commit, run: candidate.run, verdict: "held", reason: `the run was interrupted: ${interrupted}`,
    steps: { tooling: "PASS", "native-counts": "PASS" }, reasons: {} });
});

test('the real pinned wrapper preserves the tree lock across candidate environment creation and consumes its handoff',t=>{
  const repo=scratchRepo(t,"full-check-pinned-handoff"),run=join(repo.env.HOME!,".cache/run");
  const tree=join(repo.dir,"gate-tree"),target=join(repo.dir,"target"),lockFile=tree+".lock";
  const environmentSeen=join(repo.dir,"environment-seen"),wrapperSeen=join(repo.dir,"wrapper-seen");
  const lockModule=JSON.stringify(new URL("../gate/gate-resource.ts",import.meta.url).href);
  const lockCheck=generatedJavaScript(`import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
import {GateResource} from ${lockModule};
assert.equal(GateResource.tryAcquire(${JSON.stringify(lockFile)}),null,'the caller owns the same tree lock');\n`);
  const canonical=lockCheck+generatedJavaScript(`export function gateEnvironment(launcher,options){
  assert.equal(launcher.NTS_GATE_LOCK_FD,'8');
  writeFileSync(${JSON.stringify(environmentSeen)},'prepared while locked');
  return {env:{...launcher,...options.owned,NTS_GATE_ENV_CONTEXT:'observed candidate context'},temporary:{}};
}\n`);
  const linker=lockCheck+generatedJavaScript(`assert.equal(process.env.NTS_GATE_LOCK_FD,undefined,'pinned.sh consumes the marker before its children');
writeFileSync(${JSON.stringify(wrapperSeen)},'consumed while locked');\n`);
  const commit=repo.commit({
    "tooling/gate/pinned.sh":readFileSync(new URL("../gate/pinned.sh",import.meta.url),"utf8"),
    "tooling/gate/canonical-environment.ts":canonical,
    "tooling/gate/affinity/main.ts":"",
    "tooling/inputs/linker.ts":linker,
  },"minimal pinned handoff");
  const lock=GateResource.tryAcquire(lockFile);
  assert.ok(lock);
  try{
    const result=candidateCommand(process.execPath,{
      tree:repo.root,run,standalone:true,owned:{...ownMemory(join(repo.dir,"observations")),
        NTS_GATE_TREE:tree,NTS_GATE_TARGET:target,NTS_GATE_SETUP_ONLY:"1"},
      command:["sh",join(repo.root,"tooling/gate/pinned.sh"),"--environment-ready",commit],
    },{...repo.env,PATH:dirname(process.execPath)+":"+repo.env.PATH},{treeLock:lock.fd});
    assert.equal(result.status,0,result.stdout+String(result.stderr));
    assert.equal(readFileSync(environmentSeen,"utf8"),"prepared while locked");
    assert.equal(readFileSync(wrapperSeen,"utf8"),"consumed while locked");
    assert.equal(GateResource.tryAcquire(lockFile),null,"the parent retains ownership until it closes");
  }finally{lock.close();}
  const released=GateResource.tryAcquire(lockFile);
  assert.ok(released,"the fixture returns the tree lock");
  released.close();
});

test('the current pinned parent refuses historical configuration and releases its tree lock',t=>{
  const f=observedGate(t),marker=join(f.paths.home,"historical-completed"),config=join(f.paths.home,".cargo/config.toml");
  const {commit}=f.add("99.1.0",{run:()=>{
    writeFileSync(config,"");
    writeFileSync(marker,"drained");
    return 0;
  }});
  mkdirSync(dirname(config),{recursive:true});
  writeFileSync(config,"");
  const before=f.gate.run(commit,["tooling"],"before");
  assert.equal(before.verdict,"held");assert.ok(before.reasons.tooling?.includes(config));
  assert.equal(existsSync(marker),false);rmSync(config);
  const after=f.gate.run(commit,["tooling"],"after");
  assert.equal(readFileSync(marker,"utf8"),"drained");assert.equal(after.verdict,"held");
  assert.ok(after.reasons.tooling?.includes(config),JSON.stringify(after.reasons));
  const lock=GateResource.tryAcquire(f.paths.tree+".lock");assert.ok(lock,"a post-drain refusal releases the pinned tree lock");lock.close();
});

test("each step's verdict, as the full check reads it", t => {
  const {root}=observeFilesystem(t);
  const run = summary(root, { verdict: "red", identities: { commit: COMMIT.slice(0, 12) }, environment: { canonical: true }, steps });
  const read = readSummary(run, COMMIT, [...steps.map(s => s.name), "missing"]);
  assert.deepEqual(read.steps, { build: "PASS", tests: "FAIL", "on-device": "PASS", dex: "HELD", rc: "HELD", llvm: "HELD", missing: "HELD" });
  assert.equal(read.reasons.tests, "FAIL: exit 1");
  assert.equal(read.reasons.missing, "not in the summary");
  assert.equal(verdictOf(read.steps), "red");
  assert.equal(verdictOf({ build: "PASS", rc: "HELD" }), "held");
  assert.equal(verdictOf({ build: "PASS", "on-device": "PASS" }), "green");
});

test("a disk-full only a step's own output claimed is red in the full check, while one an errno reported holds", t => {
  // As run.mjs writes them: tests failed and printed the strerror text
  // (diskFullFromOutput); records' command entry published an ENOSPC errno.
  const {root}=observeFilesystem(t);
  const run = summary(root, { identities: { commit: COMMIT }, environment: { canonical: true }, steps: [
    { name: "tests", verdict: "INSTRUMENT", reason: "disk full (ENOSPC) by its own output; exit 1",
      instrument: { kind: "disk-full", verdict: "INSTRUMENT", reason: "disk full (ENOSPC) by its own output; exit 1", evidence: "output", failed: { verdict: "FAIL", reason: "exit 1" } } },
    { name: "records", verdict: "INSTRUMENT", reason: "disk full (ENOSPC): write", instrument: { kind: "disk-full", verdict: "INSTRUMENT", reason: "disk full (ENOSPC): write" } },
  ] });
  const read = readSummary(run, COMMIT, ["tests", "records"]);
  assert.deepEqual(read.steps, { tests: "FAIL", records: "HELD" });
  assert.equal(read.reasons.tests, "FAIL: disk full (ENOSPC) by its own output; exit 1");
  assert.equal(read.reasons.records, "INSTRUMENT: disk full (ENOSPC): write");
  assert.equal(verdictOf(read.steps), "red", "measured again before any culprit is named, never held for ever");
});

test("a summary that cannot vouch for the commit holds every step", t => {
  const {root}=observeFilesystem(t);
  const other = summary(root, { identities: { commit: "ffffffffffff" }, environment: { canonical: true }, steps });
  assert.deepEqual(new Set(Object.values(readSummary(other, COMMIT, ["build"]).steps)), new Set(["HELD"]));
  const experiment = summary(root, { identities: { commit: COMMIT }, environment: { canonical: false }, steps });
  assert.equal(readSummary(experiment, COMMIT, ["build"]).reasons.build, "the run was not in the canonical environment");
  const broken = summary(root, "{ not json");
  assert.match(readSummary(broken, COMMIT, ["build"]).reasons.build!, /^unreadable summary/);
  assert.equal(readSummary(join(broken, "absent"), COMMIT, ["build"]).reasons.build, "the run wrote no summary");
});

test("a platform's programs left unrun pass while the policy lets it stay unrun, and hold their step when it does not", t => {
  const {root}=observeFilesystem(t);
  const run = summary(root, { verdict: "green", identities: { commit: COMMIT }, environment: { canonical: true },
    steps: [{ name: "interop", verdict: "PASS" }, { name: "examples", verdict: "PASS" }] });
  const macos = "macos-hello      skipped: SKIP macos-hello: not run -- no Mac reachable (tooling/apple/vm.md)";
  const windows = "winui-hello      skipped: SKIP winui-hello: no Windows SDK";
  writeFileSync(join(run, "interop.log"), `  linux-hello      ok\n  ${macos}\n  ${windows}\n  16 built and ran, 2 skipped\n`);
  // The same line in a step that runs no platform's programs says nothing of them.
  writeFileSync(join(run, "examples.log"), `${macos}\n`);
  const both = ["interop", "examples"];
  assert.deepEqual(readSummary(run, COMMIT, both), { steps: { interop: "PASS", examples: "PASS" }, reasons: {} }, "both platforms may stay unrun today");
  const narrower = readSummary(run, COMMIT, both, { platforms: ["windows"], policy: "a narrower policy" });
  assert.deepEqual(narrower.steps, { interop: "HELD", examples: "PASS" });
  assert.equal(narrower.reasons.interop, `apple programs did not run, and a narrower policy lets only windows stay unrun: ${macos}`);
  const none = readSummary(run, COMMIT, both, { platforms: [], policy: "a policy" });
  assert.equal(none.reasons.interop, [macos, windows].map((line, i) => `${["apple", "windows"][i]} programs did not run, and a policy lets no platform stay unrun: ${line}`).join("; "));
  assert.equal(verdictOf(none.steps), "held");
});


test('an interrupted pinned measurement names its cause and releases its tree lock',t=>{
  const f=observedGate(t);
  const {commit}=f.add("99.1.0",{run:()=>spawnResult(null,"","SIGTERM")});
  const result=f.gate.run(commit,["tooling"],"interrupted");
  assert.equal(result.verdict,"interrupted");
  assert.deepEqual(result.steps,{});
  assert.equal(result.reason,"measurement command ended by signal SIGTERM");
  const lock=GateResource.tryAcquire(f.paths.tree+".lock");assert.ok(lock,"synchronous launch releases its tree lock");lock.close();
});

test('an interruption supersedes partial step failures, and a real cleanup refusal still holds',t=>{
  const {root}=observeFilesystem(t);
  const run=summary(root,{identities:{commit:COMMIT},environment:{canonical:true},steps:[{name:"tests",verdict:"FAIL"}]});
  const reason="measurement scope ended by signal SIGTERM";
  writeFileSync(join(run,MEASUREMENT_INTERRUPTION),reason+"\n");
  assert.deepEqual(readMeasuredRun(run,COMMIT,["tests"],{status:MEASUREMENT_INTERRUPTED_STATUS,signal:null}),
    {commit:COMMIT,run,verdict:"interrupted",steps:{},reasons:{},reason});
  const refusal="full check measurement cleanup: could not stop slice: Operation refused";
  writeFileSync(join(run,MEASUREMENT_HOLD),refusal+"\n");
  for(const exit of [{status:124,signal:"SIGTERM"},{status:null,signal:"SIGTERM"},{status:143,signal:null},
    {status:MEASUREMENT_INTERRUPTED_STATUS,signal:null}] as const){
    assert.deepEqual(readMeasuredRun(run,COMMIT,["tests"],exit),
      {commit:COMMIT,run,verdict:"held",steps:{tests:"HELD"},reasons:{tests:refusal}});
  }
});

test('ordinary numeric 130 and 143 exits leave step adjudication to the summary',t=>{
  const {root}=observeFilesystem(t);
  const run=summary(root,{identities:{commit:COMMIT},environment:{canonical:true},steps:[{name:"tests",verdict:"FAIL"}]});
  for(const status of [130,143])assert.equal(readMeasuredRun(run,COMMIT,["tests"],{status,signal:null}).verdict,"red");
});

test("a required gate report write holds the full check with its measured passing row", t => {
  const { root } = observeFilesystem(t);
  const interrupted = "gate report: could not write summary.tsv: ENOSPC: no space left on device";
  const run = summary(root, { verdict: "red", interrupted, identities: { commit: COMMIT }, environment: { canonical: true },
    steps: [{ name: "rustfmt", verdict: "PASS" }] });
  assert.deepEqual(readMeasuredRun(run, COMMIT, ["rustfmt"], { status: 1, signal: null }), {
    commit: COMMIT, run, verdict: "held", reason: `the run was interrupted: ${interrupted}`, steps: { rustfmt: "PASS" }, reasons: {},
  });
});

test('a pinned measurement that reaches its run bound without a hold receipt is held',t=>{
  const f=observedGate(t);
  const {commit}=f.add("99.1.0",{run:()=>124});
  const result=f.gate.run(commit,["tooling"],"run-bound");
  assert.equal(result.verdict,"held");
  assert.deepEqual(result.steps,{tooling:"HELD"});
  assert.equal(result.reasons.tooling,"full check run stopped at its run bound, and its hold receipt could not be written");
  const lock=GateResource.tryAcquire(f.paths.tree+".lock");assert.ok(lock,"synchronous launch releases its tree lock");lock.close();
});

const censusDetails = censusReport;

test("census failure identity retains complete verdict detail, independent of order and progress", () => {
  const a = "test/split/separator-undef.js: pass -> no-verdict (crash)", b = "test/other.js: pass -> refused";
  const expected = [JSON.stringify(["REGRESSED", a]), JSON.stringify(["REGRESSED", b])].sort();
  assert.deepEqual(censusFailureIdentity(censusDetails([a, b])), expected);
  assert.deepEqual(censusFailureIdentity("progress 40/40\n" + censusDetails([b, a]) + "\nworker time 200 s"), expected);
  assert.notDeepEqual(censusFailureIdentity(censusDetails([a], "CHANGED")), censusFailureIdentity(censusDetails([a])));
  assert.notDeepEqual(censusFailureIdentity(censusDetails([a.replace("crash", "refused")])) , censusFailureIdentity(censusDetails([a])));
});

test("a held directory completes its comparison without supplying a failure identity", () => {
  const held=censusDetails([]).replace(/^  NOT RECONCILED:.*$/m,"  held by the command supervisor");
  const regression="test/staging/sm/Array/sort_native_string_nan.js: pass -> fail (threw Test262Error)";
  assert.equal(censusFailureIdentity(held),undefined);
  assert.deepEqual(censusFailureIdentity(held+"\n"+censusDetails([regression])),[JSON.stringify(["REGRESSED",regression])]);
});

test("census failure identity refuses truncated, missing and unrelated failure detail", () => {
  const complete = censusDetails(["test/a.js: pass -> no-verdict (crash)"]);
  for (const text of ["exit 1", "", complete.replace("1  REGRESSED", "21  REGRESSED"),
    complete.replace("test/a.js: pass -> no-verdict (crash)", "... 1 more"),
    complete.slice(0, complete.indexOf("  NOT RECONCILED:")),
    complete.replace("         0  CHANGED\n", ""),
    complete + "\n  NOT RECONCILED: the exclusion audit failed"]) {
    assert.equal(censusFailureIdentity(text), undefined, text);
  }
});

test("failed measurement summaries expose case identity to the production probe adapter", t => {
  const {root}=observeFilesystem(t);
  const run = summary(root, { identities: { commit: COMMIT }, environment: { canonical: true },
    steps: [{ name: "test262-llvm", verdict: "FAIL", reason: "exit 1" }] });
  const log = censusDetails(["test/split/separator-undef.js: pass -> no-verdict (crash)"]);
  writeFileSync(join(run, "test262-llvm.log"), log);
  assert.deepEqual(readSummary(run, COMMIT, ["test262-llvm"]).failures, { "test262-llvm": censusFailureIdentity(log) });
});


test("the real recorded-C census filter preserves failure identities, failure status and the measurement count guard", t => {
  rejectLiveTestEffects(t);
  for (const category of ["REGRESSED", "CHANGED", "MISSING"]) {
    const raw = censusReport(["test/split/separator-undef.js: pass -> no-verdict (crash)"], category);
    const filtered = recordedCensus(t, raw);
    assert.equal(filtered.status, 1, filtered.stdout + filtered.stderr);
    assert.match(filtered.stdout, /^  against results\/fixture.tsv:$/m);
    assert.doesNotMatch(filtered.stdout, /census start:/);
    const identity = censusFailureIdentity(raw); assert.ok(identity);
    assert.deepEqual(censusFailureIdentity(filtered.stdout), identity, `${category}: raw and actual filtered identities agree`);
  }
  const green = "  pass-count: 1\n  negatives-accepted: 0\n  reconciled\n";
  assert.equal(recordedCensus(t, green, 0).status, 0, "measured passing control");
  const missing = recordedCensus(t, green.replace("  pass-count: 1\n", ""), 0);
  assert.equal(missing.status, 1);
  assert.match(missing.stdout, /no pass-count line: the run measured nothing/);
});

test("the controller admits a measured run in the memory line at its rank before anything of it starts, behind a higher-ranked waiter",async t=>{
  const {root}=observeFilesystem(t),ledger=join(root,"ledger"),run=join(root,"run");
  const rank="culprit-search",what=`full check run ${run}`,reports:string[]=[];
  let now=0,landingAlive=true,started=false;
  const host=suppliedHost({now:()=>now,wallNow:()=>now,cgroupText:()=> "oom_kill 0\n",cgroupPressure:()=>{
    const line={totalUsec:now,avg10:0},pressure={some:line,full:line};
    return {identity:"retained",resources:{cpu:pressure,memory:pressure,io:pressure}};
  }});
  const alive=(who:{pid:number})=>who.pid===1||landingAlive;
  enterLine(ledger,{id:"landing",rank:"landing",arrived:0,...identity,pid:2,what:"a landing"});
  const admitted=await admitLive({
    rank,what,dir:ledger,host,self:identity,alive,id:"measured",report:line=>reports.push(line),
    observe:()=>({availableBytes:32*GiB,memoryFullAvg10:0,landingChargeBytes:null,landingP90Bytes:0,landingPeaks:{whole:0,legacy:0,wholeBytes:0,legacyBytes:0},landingProtectionBytes:0,growth:[]}),
    wait:async()=>{
      assert.deepEqual(readLine(ledger,alive).map(row=>row.rank),["landing","culprit-search"]);
      assert.equal(started,false);
      assert.equal(existsSync(run),false,"nothing of the run starts while it waits");
      landingAlive=false;
      now=1000;
    },
  });
  mkdirSync(run);started=true;
  assert.equal(admitted.id,"measured");
  assert.equal(existsSync(run),true);
  assert.deepEqual(readLine(ledger,alive),[],"it left the line, and the dead landing's file went");
  const rows=readdirSync(join(ledger,"live")).flatMap(day=>readFileSync(join(ledger,"live",day),"utf8").trim().split("\n").map(line=>JSON.parse(line)));
  assert.deepEqual(rows.map(row=>row.kind),["start"],"it registers nothing in the machine's line: its growth is in its run folder's own");
  assert.deepEqual([rows[0]!.id,rows[0]!.rank,rows[0]!.what,rows[0]!.waited_s],["measured",rank,what,1]);
  assert.ok(reports.some(line=>line.includes("a landing")));
});

test("a measured candidate's steps wait in its run folder's own line, an owned value that keeps the run canonical",t=>{
  const run="/runs/core-probe";
  assert.equal(candidateLedger(undefined,run),runLedger(run));
  assert.equal(runLedger(run),"/runs/core-probe/ledger");
  assert.equal(candidateLedger({NTS_MEMORY_LEDGER:"/test/ledger"},run),"/test/ledger","a test's owned ledger stands");
  rejectLiveTestEffects(t);
  const owned={NTS_MEMORY_LEDGER:runLedger(run),NTS_MEMORY_PRIORITY:"culprit-search"};
  assert.deepEqual(standalonePolicy({},owned,owned),[],"the owned ledger keeps the run canonical");
  assert.equal(owned.NTS_MEMORY_LEDGER,runLedger(run));
  const shell=standalonePolicy({NTS_MEMORY_LEDGER:runLedger(run)},{});
  assert.deepEqual(shell.map(experiment=>experiment.name),["NTS_MEMORY_LEDGER"],"the same value from a shell makes the run an experiment");
});

test("a measured candidate admits disk by a capability of its run folder's that names no pool, an owned value that keeps the run canonical",t=>{
  const {root:dir}=observeFilesystem(t);
  const packet=candidateDiskCapacity(undefined,dir);
  assert.equal(packet,runDiskCapacity(dir));
  assert.deepEqual(JSON.parse(readFileSync(packet,"utf8")),{version:1,pool:null},"no pool: a candidate never charges or reclaims the machine's trees");
  assert.equal(candidateDiskCapacity({NTS_DISK_CAPACITY:"/test/disk.json"},dir),"/test/disk.json","a test's owned capability stands");
  const owned={NTS_DISK_CAPACITY:packet,NTS_MEMORY_PRIORITY:"culprit-search"};
  assert.deepEqual(standalonePolicy({},owned,owned),[],"the owned disk capability keeps the run canonical");
  assert.equal(owned.NTS_DISK_CAPACITY,packet);
  const shell=standalonePolicy({NTS_DISK_CAPACITY:packet},{});
  assert.deepEqual(shell.map(experiment=>experiment.name),["NTS_DISK_CAPACITY"],"the same value from a shell makes the run an experiment");
});

test("the tooling step's failure identity is its failed and unfinished files, from a complete times report", () => {
  const report = (rows: string[], count = rows.length) => [
    "tooling tests: 3 collected, 0 explicitly assigned to another step, 3 inventoried",
    `tooling files: ${count} in 42.0 s; their walls sum to 50.0 s, 1.2 running at once on average, of 29 at most`,
    "tooling critical path: tooling/b.test.ts, from 1.0 s for 30.0 s",
    ...rows,
  ].join("\n");
  const rows = [
    "tooling file    30.0 s from      1.0 s  tooling/b.test.ts (failed)",
    "tooling file     3.2 s from  11405.7 s  tooling/a.test.ts",
    "tooling file  unfinished  tooling/c.test.ts",
  ];
  assert.deepEqual(toolingFailureIdentity(report(rows)), ["tooling/b.test.ts", "tooling/c.test.ts"]);
  assert.equal(toolingFailureIdentity(report(rows, 4)), undefined, "a report that does not add up proves nothing");
  assert.equal(toolingFailureIdentity(report([rows[1]!])), undefined, "no failed file, no identity");
  assert.equal(toolingFailureIdentity("tooling setup failed\n"), undefined, "no times report, no identity");
});

test("the tooling failure identity accepts times that fill the formatter's width", () => {
  const file = "tooling/census/worker-memory.test.ts", wallMs = 10_000_000;
  const report = toolingTimesReport({ version: 1, wallMs, concurrency: 2, files: [
    { file, wallMs, startedMs: 0, passed: false },
    { file: "tooling/gate/unicode-version.test.ts", wallMs, startedMs: 0, passed: true },
  ] });
  assert.deepEqual(toolingFailureIdentity(report.join("\n")), [file]);
});

test("a run's tooling failure identity is read from its runner's raw log", t => {
  const {root:run}=observeFilesystem(t);
  writeFileSync(join(run, TOOLING_RAW_LOG), "tooling files: 1 in 1.0 s; their walls sum to 1.0 s, 1.0 running at once on average, of 1 at most\ntooling file     1.0 s from      0.0 s  tooling/x.test.ts (failed)\n");
  writeFileSync(join(run, "tooling.log"), "  ✖ x\n");
  assert.deepEqual(readFailureIdentities(run, ["tooling"]), { tooling: ["tooling/x.test.ts"] });
});

test("the rust-inputs identity reader requires a complete frame from the step", t => {
  const {root:run}=observeFilesystem(t);
  const step="rust-inputs", log=join(run,step+".log");
  const diagnostic="    test a_case ... FAILED\n  1 failed\n";
  const frame='nts failure identity {"version":1,"step":"rust-inputs","count":2,"rows":[["target","src/lib.rs"],["path","runtime/data"]]}\n';
  writeFileSync(log,diagnostic+frame);
  assert.deepEqual(readFailureIdentities(run,[step]),{
    [step]:['["path","runtime/data"]','["target","src/lib.rs"]'],
  });
  assert.deepEqual(readUnmeasuredSubjects(run,[step]),{});
  for(const output of [diagnostic,diagnostic+frame.slice(0,-1),diagnostic+frame+frame]){
    writeFileSync(log,output);
    assert.deepEqual(readFailureIdentities(run,[step]),{});
  }
});

test("the rust-inputs frame keeps replay failures separate from unavailable coverage paths", t => {
  const {root:run}=observeFilesystem(t);
  const step="rust-inputs", log=join(run,step+".log");
  const frame=failureIdentityFrame(step,[["target","src/lib.rs"]],["path"]);
  writeFileSync(log,frame);
  writeFileSync(join(run,"format.log"),failureIdentityFrame("format",[["path","runtime/a.c"]]));
  assert.deepEqual(readFailureIdentities(run,[step,"format"]),{
    [step]:['["target","src/lib.rs"]'],format:['["path","runtime/a.c"]'],
  });
  assert.deepEqual(readUnmeasuredSubjects(run,[step,"format"]),{[step]:['["path"]']});
  const unknown=frame.replace('"unmeasuredKinds":["path"]','"unmeasuredKinds":["unexpected"]');
  assert.throws(()=>framedFailureEvidence(step,unknown),/rust-inputs failure identity: unknown unmeasured kind "unexpected"/);
  assert.throws(()=>framedFailureEvidence(step,failureIdentityFrame(step,[["path","runtime/data"]],["path"])),/rows reported for unmeasured kind path/);
});

test("the interop step's failure identity is its FAILED projects, counted by the step's own total", t => {
  const row = (project: string) => JSON.stringify(["failed", project]);
  const complete = interopLog({ "adw-hello": "ok", "java-from-ts": "failed", "native-pointer-constants": "failed", "ts-from-java": "ok" });
  assert.deepEqual(interopFailureIdentity(complete), [row("java-from-ts"), row("native-pointer-constants")],
    "a name wider than its column is still a row; detail lines are not");
  assert.equal(interopFailureIdentity(complete.replace(/^  2 interop project\(s\) FAILED\n/m, "")), undefined, "truncated before the count");
  assert.equal(interopFailureIdentity(complete.replace("  2 interop", "  3 interop")), undefined, "a count that does not match its rows");
  assert.equal(interopFailureIdentity(complete + "  2 interop project(s) FAILED\n"), undefined, "a repeated count");
  assert.equal(interopFailureIdentity(interopLog({ "java-from-ts": "failed", "ts-from-java": "no-verdict" })), undefined,
    "a lane that ended without a verdict proves no project's failure");
  const doubled = complete.replace(/^(  java-from-ts +FAILED)$/m, "$1\n$1").replace("  2 interop", "  3 interop");
  assert.equal(interopFailureIdentity(doubled), undefined, "a repeated row");
  assert.equal(interopFailureIdentity(interopLog({ "adw-hello": "ok" })), undefined, "a green log has no identity");
  const {root:run}=observeFilesystem(t);
  writeFileSync(join(run, "interop.log"), complete);
  assert.deepEqual(readFailureIdentities(run, ["interop"]), { interop: [row("java-from-ts"), row("native-pointer-constants")] },
    "the run's interop log is read by the interop reader, not the census reader");
  assert.equal(censusFailureIdentity(complete), undefined, "the census reader, which interop reached before, finds nothing");
});

test("the interop identity reader follows all.sh's own report formats", () => {
  const formats = interopFormats();
  assert.deepEqual(formats, {
    failed: "  %-16s FAILED",
    noVerdict: "  %-16s FAILED: its lane ended without a verdict for it",
    count: "  %s interop project(s) FAILED",
    skipped: "  %-16s skipped: %s",
  }, "all.sh changed a format the interop readers read: change the readers with it");
  const log = interopLog({ "java-from-ts": "failed", "winui-hello": "skipped", "ts-from-java": "ok" });
  assert.deepEqual(interopFailureIdentity(log), [JSON.stringify(["failed", "java-from-ts"])], "a skipped project is not a failure");
  assert.deepEqual(interopUnmeasuredSubjects(log), [JSON.stringify(["failed", "winui-hello"])], "it is a subject the run did not measure");
  assert.deepEqual(interopUnmeasuredSubjects(interopLog({ "winui-hello": "ok" })), []);
});
