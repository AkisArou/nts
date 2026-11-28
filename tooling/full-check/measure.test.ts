import {censusReport, recordedCensus} from "./census-log-fixture.ts";
import {generatedJavaScript} from '../gate/generated-javascript.ts';
// node --test tooling/full-check/measure.test.ts
//
// How a run's summary.json is read: a skip the policy accepts passes, a step
// that did not complete is held, a platform's programs left unrun hold their
// step unless the policy lets that platform stay unrun, and a summary of
// another commit or from a non-canonical environment vouches for nothing.
import assert from "node:assert/strict";
import { chmodSync,existsSync,mkdirSync,mkdtempSync, readdirSync, readFileSync, rmSync,utimesSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import { test,type TestContext } from "node:test";
import {rejectLiveTestEffects,suppliedHost} from "../gate/reject-live-test-effects.ts";
import { candidateDiskCapacity, candidateLedger, censusFailureIdentity, fullCheckBound, pinnedGate, readFailureIdentities, readSummary, RUN_BOUND_FLOOR_S, runDiskCapacity, TOOLING_RAW_LOG, toolingFailureIdentity, verdictOf } from "./measure.ts";
import { MeasurementBound,measurementFailure,measuring,scopeStatus, MEASUREMENT_HOLD, MEASUREMENT_PROGRESS, MEASUREMENT_SETUP_HANG_MS, readMeasurementProgress, runLedger, type MeasurementProgress } from "./measure-command.ts";
import { admitLive,enterLine, readLine,TrialFollow } from "../gate/live-admission.ts";
import { standalonePolicy } from "../gate/canonical-environment.ts";
import {EventEmitter} from "node:events";
import {PassThrough} from "node:stream";
import { gateEnvironment } from "../gate/canonical-environment.ts";
import { fullCheckStatus, liveMeasurement, statusText } from "./service.ts";
import { readState } from "./state.ts";
import { admissible,observedLedgerWait,OOM_SCORE,placeForOom,type LedgerEntry,type Priority } from "../gate/memory-ledger.ts";
import { spawnTest,waitFor } from "../gate/test-wait.ts";
import { newToolingSlice, stopToolingSlice, toolingSliceArgs } from "../gate/tooling-slice.ts";
import {layout} from "./state.ts";
import {scratchRepo} from "../landing/scratch-repo.ts";
import {nodeInstallation} from "../gate/toolchain-fixture.ts";
import {candidateEnvironmentFixture,resolutionSubject,assertSessionClosed} from './run-environment-fixture.ts';
import {hostEnvironment} from '../gate/host-environment.ts';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {type TemporaryDiskWait} from "../gate/disk-capacity.ts";
import {GateResource} from '../gate/gate-resource.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {repository as observedRepository} from "./repository-observations-fixture.ts";
import {observeFilesystem} from "./filesystem-observations-fixture.ts";
import {CommandLifetime} from '../differential/command-entry/main.ts';
import type {CandidateCommand} from '../landing/candidate-environment.ts';
import {gitArguments} from "../gate/git-arguments/main.ts";
import {writeWorkerPresence} from "../landing/pool-presence.ts";

const COMMIT = "1234567890ab".padEnd(40, "c");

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
function entry(fields:Partial<LedgerEntry>):LedgerEntry{
  return {version:4,id:"request",seq:0,bytes:GiB,what:"job",priority:"agent",owner:identity,waiter:identity,
    measure:{tree:true,cgroup:null},since:"2026-11-19T10:00:00.000Z",grows:null,fits:true,...fields};
}
const inRun=(entry:LedgerEntry)=>entry.measure.cgroup?.path==="/full-check";
const noCounterfactual=()=>assert.fail("there is no yield to assess");
const inScope={tree:false,cgroup:{path:"/full-check",inode:"1"}};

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

test("a run whose temporary waits for disk is held at its stall bound, and its reason names the wait",t=>{
  rejectLiveTestEffects(t);
  const m=observedMeasurement(8);
  assert.equal(m.sample(0,{disk}),null);
  assert.equal(m.progress().wall_s,0);
  assert.equal(m.sample(7000,{disk}),null);
  const held=m.sample(8000,{disk}),progress=m.progress();
  assert.match(held!,/^full check run made no progress outside waits for its stall bound of 8 s: in 8 s it ran 0\.0 cpu-s, lost 0 s to higher-ranked CPU work and stalled 8 s; 8 s of its stall waiting for disk: fixture capture waits for disk: 39\.5 GiB free, below the 40\.0 GiB floor$/);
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

test("a run whose own request waits behind a never-released higher-ranked one is not held, and the status names that request and since when",t=>{
  const {root}=observeFilesystem(t),runs=join(root,"runs"),run=join(runs,`core-${COMMIT.slice(0,12)}-current`);
  mkdirSync(run,{recursive:true});
  const m=observedMeasurement(3);
  const landing=entry({id:"landing",what:"a landing that never ends",priority:"landing",bytes:1024*GiB});
  const own=entry({id:"own",what:"gate run of the full check",priority:"full-check",seq:1,measure:inScope});
  const wait=observedLedgerWait(new Map(),[landing,own],"full-check",inRun,noCounterfactual);
  assert.deepEqual([wait?.id,wait?.behind?.id],[own.id,landing.id]);
  m.sample(0,{wait});
  assert.equal(m.sample(5000,{wait}),null);
  const progress=m.progress(true);
  assert.equal(progress.waited_s.memory,5);
  writeFileSync(join(run,MEASUREMENT_PROGRESS),JSON.stringify(progress));
  const live=liveMeasurement(runs,COMMIT,p=>measuring(p,()=>identity));
  assert.ok(live,"the live measurement is found by its commit");
  assert.equal(liveMeasurement(runs,COMMIT,p=>measuring(p,()=>({...identity,start:"reused"}))),null);
  assert.deepEqual([live.progress.waiting?.id,live.progress.waiting?.behind?.id],[own.id,landing.id]);
  const status=fullCheckStatus(readState(join(root,"absent")),{main:null,verified:null,unverified:null,landedAt:()=>"",controller:null,count:null,
    measurement:live,now:new Date(live.progress.updated_at)});
  assert.match(statusText(status),new RegExp(`^measuring: ${run} \\(full-check rank\\): ran 0 cpu-s in 5 s, stalled 0 of 3 s, lost 0 s to higher-ranked CPU work, waited memory 5 s; `
    +`its request gate run of the full check \\(own\\) waits behind a landing that never ends \\(landing, landing\\) since \\S+, 0 min$`,"m"));
});

for(const slow of [false,true])test(`a run holding memory at no CPU, which a higher-ranked request waits on, is held at its stall bound${slow?", however slowly it came to hold it,":""} and the request then goes ahead`,t=>{
  rejectLiveTestEffects(t);
  const MiB=2**20,started=slow?3000:0,m=observedMeasurement(2,null,started);
  const holder=entry({id:"holder",what:"a hung holder",priority:"full-check",bytes:512*MiB,measure:inScope});
  const landing=entry({id:"landing",what:"a landing that needs the holder's memory",priority:"landing",bytes:512*MiB});
  const wait=observedLedgerWait(new Map([[holder.id,holder]]),[landing],"full-check",inRun,queued=>{
    assert.equal(admissible(256*MiB,queued).has(landing.id),false);
    return admissible(768*MiB,queued).has(landing.id);
  });
  assert.equal(wait,null,"the landing could start when this holder ends");
  assert.equal(m.sample(started,{wait}),null,"setup spends none of the bound");
  assert.equal(m.sample(started+1000,{wait}),null);
  assert.match(m.sample(started+2000,{wait})!,/^full check run made no progress outside waits for its stall bound of 2 s:/);
  assert.deepEqual([m.progress().stalled_s,m.progress().wall_s],[2,2]);
  assert.ok(admissible(768*MiB,[landing]).has(landing.id),"after release the waiting landing goes ahead");
});

for(const small of [false,true])test(`a run that yields to a higher-ranked request waiting on other work's memory${small?", with a small one queued behind it,":""} is not held, however long it yields`,t=>{
  rejectLiveTestEffects(t);
  const MiB=2**20,m=observedMeasurement(8);
  const other=entry({id:"other",what:"an unrelated holder",bytes:512*MiB});
  const own=entry({id:"own",what:"an idle run",priority:"full-check",bytes:100*MiB,measure:inScope});
  const agent=entry({id:"agent",what:"an agent's job behind the other work",bytes:512*MiB});
  const tail=entry({id:"small",what:"an agent's small job behind it",bytes:32*MiB,seq:1});
  const wait=observedLedgerWait(new Map([[other.id,other],[own.id,own]]),small?[agent,tail]:[agent],"full-check",inRun,(queued,yielding)=>{
    assert.ok(queued.every(row=>row.fits===true),"the requests fit were every admitted job to end");
    const admitted=admissible(128*MiB+own.bytes,queued);
    if(small)assert.equal(admitted.has(tail.id),false,"the small job cannot pass the blocked head");
    return yielding.some(row=>admitted.has(row.id));
  });
  assert.deepEqual([wait?.kind,wait?.what],["priority",agent.what]);
  m.sample(0,{wait});
  assert.equal(m.sample(15000,{wait}),null);
  assert.deepEqual([m.progress().waited_s.priority,m.progress().stalled_s],[15,0]);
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

function observedScope(){
  let now=0,started=false,samples=0,killed=false,tick:(()=>void)|undefined;
  const child=Object.assign(new EventEmitter(),{kill:(signal:NodeJS.Signals)=>{assert.equal(signal,"SIGKILL");killed=true;return true;}});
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
  const scope=observedScope();
  scope.advance(MEASUREMENT_SETUP_HANG_MS-1);
  assert.equal(scope.killed(),false);
  scope.advance(MEASUREMENT_SETUP_HANG_MS);
  await assert.rejects(scope.status,error=>{
    assert.match(measurementFailure("starting the run's scope nts-full-check-measure-fixture",error),
      /full check measurement setup, starting the run's scope nts-full-check-measure-fixture: HostStateError: the run's command did not reach its slice within 30 s/);
    return true;
  });
  assert.deepEqual([scope.started(),scope.samples(),scope.killed()],[false,0,true]);
});

for(const [what,code,signal,status] of [["exits 3",3,null,3],["is killed by a signal",null,"SIGKILL",1]] as const)test(`a run whose command ${what} ends the measurement with ${status}, unheld`,async t=>{
  rejectLiveTestEffects(t);
  const scope=observedScope();
  scope.ready();
  assert.ok(scope.started());
  scope.close(code,signal);
  assert.equal(await scope.status,status);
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

function observedGate(t:TestContext){
  const repo=observedRepository(t),paths=repo.layout,installed=join(repo.root,"installed"),lines:string[]=[];
  const launches:{kind:"setup"|"ranks"|"slice-name"|"run";commit:string;node?:string;request?:CandidateCommand}[]=[];
  const variants=new Map<string,{node:string;ranks?:string[];run?:(request:CandidateCommand)=>number}>();
  let at="";
  const result=(status:number,stdout="",signal:NodeJS.Signals|null=null)=>({status,signal,stdout,stderr:"",output:[null,null,null]});
  const launch=(node:string,args:readonly string[],options:{input?:string;stdio?:unknown[]})=>{
    if(args[0]==="--version")return result(0,"v"+node.split("/").at(-3)+"\n");
    const request=JSON.parse(options.input!) as CandidateCommand;
    assert.equal(request.tree,paths.tree);
    assert.equal(typeof options.stdio?.[8],"number","the open tree lock reaches the candidate");
    assert.equal(GateResource.tryAcquire(paths.tree+".lock"),null,"the tree lock is still held");
    if(request.command.includes("--input-type=module")){
      const ranks=request.command[3]?.includes("PRIORITIES")??false;
      launches.push({kind:ranks?"ranks":"slice-name",commit:at,node,request});
      const receipt=ranks?request.command.at(-1)!:request.command.at(-2)!;
      mkdirSync(dirname(receipt),{recursive:true});
      writeFileSync(receipt,ranks?JSON.stringify(variants.get(at)?.ranks??["full-check","culprit-search"]):newToolingSlice(false,{},"full-check"));
      return result(0);
    }
    launches.push({kind:"run",commit:at,node,request});
    assert.equal(request.command[3],at);
    const status=variants.get(at)?.run?.(request)??0;
    if(status!==124)writeFileSync(join(request.run,"summary.json"),JSON.stringify({
      identities:{commit:at},environment:{canonical:true},steps:[{name:"tooling",verdict:status===0?"PASS":"FAIL"}],
    }));
    return result(status,"",status===124?"SIGTERM":null);
  };
  repo.absent.add("/.cargo/config");
  repo.absent.add("/.cargo/config.toml");
  repo.commands.set("rustup",(_exe,args)=>{assert.deepEqual(args,["override","list"]);return result(0,"no overrides\n");});
  repo.commands.set("sh",(_exe,args,options)=>{
    at=args[1]!;
    assert.equal(args[0],join(repo.dir,"tooling/gate/pinned.sh"));
    assert.equal(options.env?.NTS_GATE_SETUP_ONLY,"1");
    assert.equal(typeof options.stdio?.[8],"number");
    launches.push({kind:"setup",commit:at});
    for(const module of ["tooling/gate/ranks.ts","tooling/gate/tooling-slice.ts","tooling/gate/run-lifecycle.ts"]){
      mkdirSync(dirname(join(paths.tree,module)),{recursive:true});
      writeFileSync(join(paths.tree,module),"provided");
    }
    return result(0);
  });
  const host=suppliedHost({machineWidth:()=>24,now:()=>0,wallNow:()=>1_790_000_000_000});
  const gate=pinnedGate(paths,repo.dir,line=>lines.push(line),{host,nodeInstallations:installed,
    pin:(_root,commit)=>variants.get(commit!)!.node,
    env:{HOME:repo.root,CARGO_HOME:join(repo.root,"cargo"),RUSTUP_HOME:join(repo.root,"rustup")},
  });
  return {
    gate,lines,paths,launches,
    add(version:string,options:{available?:boolean;ranks?:string[];run?:(request:CandidateCommand)=>number}={}){
      const commit=repo.commit({".tool-versions":"nodejs "+version+"\n"},"candidate "+variants.size);
      variants.set(commit,{node:version,ranks:options.ranks,run:options.run});
      const node=join(installed,version,"bin/node");
      repo.commands.set(node,options.available===false?()=>result(1):launch);
      return {node,commit};
    },
  };
}

test("the full check launches each measured commit with its pin, including historical commits",t=>{
  const f=observedGate(t);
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
  const probe=f.gate.run(next.commit,["tooling"],"core-probe",undefined,{rank:"culprit-search"});
  assert.equal(probe.verdict,"green",JSON.stringify(probe.reasons));
  assert.equal(f.launches.at(-1)?.request?.owned.NTS_MEMORY_PRIORITY,"culprit-search");
  const predates=f.add("99.2.0",{ranks:["full-check"]});
  const fallback=f.gate.run(predates.commit,["tooling"],"core-probe",undefined,{rank:"culprit-search"});
  assert.equal(fallback.verdict,"green",JSON.stringify(fallback.reasons));
  assert.equal(f.launches.at(-1)?.request?.owned.NTS_MEMORY_PRIORITY,"full-check");
  assert.ok(f.lines.includes(`${predates.commit.slice(0,12)} predates the culprit-search rank; measuring it at full-check`));
test("the full check launches each measured commit with its pin, including historical commits",async t=>{
  const repo=scratchRepo(t,"full-check-toolchain"),paths=layout(repo.dir),installations=join(repo.dir,"installed"),log=join(repo.dir,"node-launches.jsonl");
  const legacySuffix=`-run${randomUUID().replaceAll("-","")}.slice`;
  const candidate=generatedJavaScript(`
import {writeFileSync} from "node:fs";
import {join} from "node:path";
import {durableRecord} from ${JSON.stringify(new URL("../gate/durable-record.ts",import.meta.url).href)};
import {hostObservations} from ${JSON.stringify(new URL("../gate/host-observations.ts",import.meta.url).href)};
const run=process.env.NTS_GATE_RUN_DIR;
if(!process.env.NTS_TOOLING_SLICE.endsWith(${JSON.stringify(legacySuffix)}))throw Error("historical slice grammar changed");
writeFileSync(join(run,"observed-node"),process.env.PATH);
writeFileSync(join(run,"observed-rank"),process.env.NTS_MEMORY_PRIORITY);
writeFileSync(join(run,"observed-cgroup"),hostObservations({}).ownCgroup());
durableRecord(join(run,"summary.json"),{identities:{commit:process.argv[1]},environment:{canonical:true},steps:[{name:"tooling",verdict:"PASS"}]});
`);
  for(const pin of ["99.1.0","99.2.0"])nodeInstallation(installations,pin,log);
  const script=`#!/bin/sh
if [ -n "$NTS_GATE_SETUP_ONLY" ];then
  mkdir -p "$NTS_GATE_TREE"
  git archive "$1" | tar -x -C "$NTS_GATE_TREE"
  exit 0
fi
[ "$1" = --environment-ready ] && shift
printf %s "\${NTS_TOOLING_FILES-(none)}" > "$NTS_GATE_RUN_DIR/observed-tooling-files"
node --input-type=module -e '${candidate}' "$1"
`;
  candidateEnvironmentFixture(repo.root);
  const naming=join(repo.root,"tooling/gate/tooling-slice.ts");
  writeFileSync(join(repo.root,"tooling/gate/current-tooling-slice.ts"),readFileSync(naming));
  writeFileSync(naming,`export * from './current-tooling-slice.ts';
export function newToolingSlice(fixture,env){return env.NTS_TOOLING_SLICE.slice(0,-6)+${JSON.stringify(legacySuffix)};}\n`);
  repo.git(['add','-f','tooling']);repo.git(['commit','-qm','private environment']);
  const old=repo.commit({".tool-versions":"nodejs 99.1.0\n","tooling/gate/pinned.sh":script},"first pin");
  const next=repo.commit({".tool-versions":"nodejs 99.2.0\n"},"next pin");
  const {slice,group}=fixtureToolingSlice(t);
  const host={...hostEnvironment(process.env),HOME:repo.dir};
  const env={...host,NTS_TOOLING_SLICE:slice};
  const owned={...ownMemory(join(repo.dir,'machine')),NTS_TOOLING_SLICE:slice};
  const nodeInvocations=()=>readFileSync(log,"utf8").trim().split("\n").map(line=>JSON.parse(line) as string[]);
  const assertPlacement=(run:string)=>{
    const cgroup=readFileSync(join(run,"observed-cgroup"),"utf8").trim();
    assert.equal(dirname(cgroup),join(group,slice.slice(0,-6)+legacySuffix),cgroup);
    return cgroup;
  };
  const gate=pinnedGate(paths,repo.root,()=>{},{nodeInstallations:installations,owned,env});
  for(const [commit,pin] of [[old,"99.1.0"],[next,"99.2.0"]]){
    const result=gate.run(commit!,["tooling"],pin!);
    assert.equal(result.verdict,"green",JSON.stringify(result.reasons)+"\n"+readFileSync(join(result.run,"full-check.log"),"utf8"));
    assert.equal(readFileSync(join(result.run,"observed-node"),"utf8").split(":")[0],join(installations,pin!,"bin"));
  }
  const missing=repo.commit({".tool-versions":"nodejs 99.3.0\n"},"missing pin");
  const result=gate.run(missing,["tooling"],"missing");
  assert.equal(result.verdict,"held");assert.match(result.reasons.tooling!,/asdf install nodejs 99\.3\.0/);
  assert.equal(nodeInvocations().filter(args=>args.includes("--input-type=module")).length,4,"both pins construct their slice and execute their private binary");
  const historical = gate.run(old, ["tooling"], "historical-reuse-fallback", undefined, { reuseLanding: true });
  assert.equal(historical.verdict, "green", JSON.stringify(historical.reasons));
  assert.deepEqual(historical.steps, { tooling: "PASS" }, "a historical candidate without a portable contract executes the requested check");
  assert.equal(readFileSync(join(historical.run,"observed-rank"),"utf8"),"full-check","a run the controller names no rank for is the full check's");
  // A probe runs at the rank the controller names where the candidate's own
  // table knows it, and at the full check's where the candidate predates it.
  const lines:string[]=[],ranked=pinnedGate(paths,repo.root,line=>lines.push(line),{nodeInstallations:installations,owned,env});
  // The fixture's candidates carry this tree's own table.
  const table=readFileSync(fileURLToPath(new URL("../gate/ranks.ts",import.meta.url)),"utf8");
  assert.equal(repo.git(["show",`${next}:tooling/gate/ranks.ts`]),table.trimEnd());
  for (const rank of ["culprit-search","full-check"] as const) {
    await t.test(`a ${rank} run stays in the enclosing tooling slice`,t=>{
      const placed=ranked.run(next!,["tooling"],rank==="culprit-search"?"core-probe":"core",undefined,
        rank==="culprit-search"?{rank}:undefined);
      assert.equal(placed.verdict,"green",JSON.stringify(placed.reasons));
      assert.equal(readFileSync(join(placed.run,"observed-rank"),"utf8"),rank);
      t.diagnostic(assertPlacement(placed.run));
      assert.equal(readFileSync(join(placed.run,"observed-tooling-files"),"utf8"),"(none)");
    });
  }
  const older=table.replace('"landing", "culprit-search", "agent"','"landing", "agent"');
  assert.notEqual(older,table,"the historical table drops the rank");
  const predates=repo.commit({".tool-versions":"nodejs 99.2.0\n","tooling/gate/ranks.ts":older},"a table before the culprit-search rank");
  const fallback=ranked.run(predates,["tooling"],"core-probe",undefined,{rank:"culprit-search"});
  assert.equal(fallback.verdict,"green",JSON.stringify(fallback.reasons));
  assert.equal(readFileSync(join(fallback.run,"observed-rank"),"utf8"),"full-check");
  assertPlacement(fallback.run);
  assert.ok(lines.includes(`${predates.slice(0,12)} predates the culprit-search rank; measuring it at full-check`),lines.join("\n"));
  // A culprit probe narrows the tooling step to the red run's failed files, a
  // code-owned value that keeps the run canonical; other runs pass none.
  const narrowed=ranked.run(next!,["tooling"],"narrowed-probe",undefined,{rank:"culprit-search",tooling:["tooling/b.test.ts","tooling/a.test.ts"]});
  assert.equal(narrowed.verdict,"green",JSON.stringify(narrowed.reasons));
  assert.equal(readFileSync(join(narrowed.run,"observed-tooling-files"),"utf8"),"tooling/a.test.ts\ntooling/b.test.ts");
  await t.test("a candidate naming an agent slice for a standalone culprit probe is held before measurement",()=>{
    const wrongSlice=newToolingSlice(false,{},"agent");
    const wrong=repo.commit({
      "tooling/gate/ranks.ts":table,
      "tooling/gate/tooling-slice.ts":`export * from './current-tooling-slice.ts';
export function newToolingSlice(){return ${JSON.stringify(wrongSlice)};}\n`,
    },"a candidate that ignores its requested slice parent");
    const standalone=pinnedGate(paths,repo.root,()=>{},{nodeInstallations:installations,owned,env:host});
    const held=standalone.run(wrong,["tooling"],"wrong-parent",undefined,{rank:"culprit-search"});
    assert.equal(readFileSync(join(held.run,"tooling-slice"),"utf8"),wrongSlice);
    assert.equal(held.verdict,"held");
    assert.equal(held.reasons.tooling,`Error: measurement slice ${wrongSlice} must be a direct child of ${RANK_SLICES["culprit-search"]}`);
    assert.equal(nodeInvocations().some(args=>args[0]?.endsWith("/measure-command.ts")&&args.includes(held.run)),false,
      "the measurement supervisor never starts");
  });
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

test('red full-check runs use the measured environment and release resolution sessions while the controller lives',async t=>{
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
    const lifetime=new CommandLifetime({arm:()=>()=>{},report:line=>assert.fail(line),exit:()=>assert.fail("wedged drain")});
    const ended:string[]=[];
    lifetime.register("candidate resolver",{close:()=>{ended.push(result.run);}});
    assert.equal(await lifetime.close(1),1);
    assert.deepEqual(ended,[result.run]);
  }
  assert.equal(new Set(completed).size,3);
});

test('the real pinned wrapper preserves the tree lock across candidate environment creation and consumes its handoff',async t=>{
  const repo=scratchRepo(t,'full-check-pinned-session'),paths=layout(repo.dir),installations=join(repo.dir,'installed');
  candidateEnvironmentFixture(repo.root);
  // The repository starts with a committed private linker; stage before restoring it.
  const linker=join(repo.root,'tooling/inputs/link.sh'),privateLinker=readFileSync(linker);
  rmSync(linker);
  copyModuleClosure(['tooling/inputs/linker.ts','tooling/gate/admit.ts','tooling/gate/cargo.ts','tooling/gate/affinity/main.ts'],repo.root);
  writeFileSync(linker,privateLinker);
  assert.deepEqual(readFileSync(linker),privateLinker,"the pinned-wrapper fixture owns its no-op linker");
  writeFileSync(join(repo.root,'tooling/gate/affinity/main.ts'),'');
  const observed=join(repo.dir,'observed.json'),session=join(repo.dir,'retained-session'),bin=join(repo.dir,'bin');mkdirSync(bin);
  const cargo=join(bin,'cargo');writeFileSync(cargo,'#!/bin/sh\nmkdir -p "$CARGO_TARGET_DIR/release"\nprintf "#!/bin/sh\\n" > "$CARGO_TARGET_DIR/release/nts"\n');chmodSync(cargo,0o755);
  writeFileSync(join(bin,'rustup'),'#!/bin/sh\nprintf \'no overrides\\n\'\n',{mode:0o755});
  nodeInstallation(installations,process.versions.node,join(repo.dir,'nodes.jsonl'));
  const subject=resolutionSubject(observed,session,1)+generatedJavaScript(`import assert from 'node:assert/strict';assert.equal(process.env.NTS_GATE_LOCK_FD,undefined);\nimport {GateResource} from ${JSON.stringify(new URL('../gate/gate-resource.ts',import.meta.url).href)};assert.equal(GateResource.tryAcquire(process.env.NTS_GATE_TREE+'.lock'),null);\nimport {durableRecord as publishSummary} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};publishSummary(process.env.NTS_GATE_RUN_DIR+'/summary.json',{identities:{commit:process.argv[2]},environment:{canonical:true},steps:[{name:'tooling',verdict:'FAIL'}]});\n`);
  repo.git(['add','-f','tooling','.tool-versions']);repo.git(['commit','-qm','private candidate inputs']);
  const script=readFileSync(new URL('../gate/pinned.sh',import.meta.url),'utf8');
  const commit=repo.commit({'tooling/gate/pinned.sh':script,'subject.ts':subject,'tooling/gate/all.sh':`#!/bin/sh\nif [ "$1" = --list ];then echo tooling; exit 0;fi\nexec node subject.ts "$(git rev-parse HEAD)"\n`},'real pinned control');
  const lines:string[]=[],gate=pinnedGate(paths,repo.root,line=>lines.push(line),{nodeInstallations:installations,env:{...hostEnvironment(process.env),...ownMemory(join(repo.dir,'machine')),HOME:repo.dir,CARGO_HOME:repo.dir}});
  const result=gate.run(commit,['tooling'],'core');assert.equal(result.verdict,'red',JSON.stringify(result.reasons)+'\n'+lines.join('\n')+'\n'+readFileSync(join(result.run,'full-check.log'),'utf8'));
  await assertSessionClosed(observed);
  const lock=GateResource.tryAcquire(paths.tree+'.lock');assert.ok(lock,'the run releases the tree lock');lock.close();
  assert.equal(existsSync(join(result.run,'summary.json')),true);
  const busy=GateResource.tryAcquire(paths.tree+'.lock')!;
  try{
    const held=gate.run(commit,['tooling'],'busy');assert.equal(held.verdict,'held');
    assert.match(held.reasons.tooling!,/full-check gate tree is in use/);
  }finally{busy.close();}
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
  const run = summary(t, { identities: { commit: COMMIT }, environment: { canonical: true }, steps: [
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


test('a named controller stop interrupts an active synchronous pinned measurement',async t=>{
  const f=observedGate(t),closed:string[]=[],reports:string[]=[];
  const unit="nts-test-controller-active",scope="owned slice";
  const lifetime=new CommandLifetime({arm:()=>()=>{},report:line=>reports.push(line),exit:()=>assert.fail("wedged drain")});
  let stopping:Promise<number>|undefined;
  const {commit}=f.add("99.1.0",{run:request=>{
    assert.ok(request.owned.NTS_TOOLING_SLICE);
    lifetime.register(scope,{close:()=>{closed.push(scope);}});
    lifetime.register("active measurement child",{close:()=>{closed.push("closed");}});
    const stop=(name:string)=>{
      assert.equal(name,unit,"the controller is addressed by its unit");
      return lifetime.close(0,{kind:"signal",signal:"SIGTERM"});
    };
    stopping=stop(unit);
    return 124;
  }});
  const result=f.gate.run(commit,["tooling"],"interrupted");
  assert.equal(await stopping,143);
  assert.deepEqual(closed,["closed",scope],"the child joins before the slice closes");
  assert.equal(result.verdict,"held");
  const lock=GateResource.tryAcquire(f.paths.tree+".lock");assert.ok(lock,"synchronous launch releases its tree lock");lock.close();
  assert.deepEqual(reports,[]);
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
  const {root}=observeFilesystem(t),ledger=join(root,"ledger"),run=join(root,"run"),group="/full-check";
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
    observe:()=>({availableBytes:32*GiB,memoryFullAvg10:0,landingChargeBytes:null,landingP90Bytes:0}),
    wait:async()=>{
      assert.deepEqual(readLine(ledger,alive).map(row=>row.rank),["landing","culprit-search"]);
      assert.equal(started,false);
      assert.equal(existsSync(run),false,"nothing of the run starts while it waits");
      landingAlive=false;
      now=1000;
    },
  });
  mkdirSync(run);started=true;
  const follow=new TrialFollow(ledger,admitted.id,host,{settle:false,report:line=>reports.push(line)});
  follow.observe(group);now+=1000;follow.observe(group);follow.end(128);
  assert.equal(existsSync(run),true);
  assert.deepEqual(readLine(ledger,alive),[],"it left the line, and the dead landing's file went");
  const rows=readdirSync(join(ledger,"live")).flatMap(day=>readFileSync(join(ledger,"live",day),"utf8").trim().split("\n").map(line=>JSON.parse(line)));
  assert.deepEqual(rows.map(row=>row.kind),["start","end"]);
  assert.deepEqual([rows[0]!.rank,rows[0]!.what,rows[0]!.waited_s],[rank,what,1]);
  assert.deepEqual([rows[1]!.id,rows[1]!.cgroup,rows[1]!.stall_some_s,rows[1]!.oom_kill],[rows[0]!.id,group,0.001,0]);
  assert.ok(reports.some(line=>line.includes("a landing")));
});

test("a measured candidate reserves in its run folder's own ledger, an owned value that keeps the run canonical",t=>{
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
  const dir=newTestScratch("measure-candidate-disk");
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const packet=candidateDiskCapacity(undefined,dir);
  assert.equal(packet,runDiskCapacity(dir));
  assert.deepEqual(JSON.parse(readFileSync(packet,"utf8")),{version:1,pool:null},"no pool: a candidate never charges or reclaims the machine's trees");
  assert.equal(candidateDiskCapacity({NTS_DISK_CAPACITY:"/test/disk.json"},dir),"/test/disk.json","a test's owned capability stands");
  const launcher={PATH:process.env.PATH,HOME:process.env.HOME};
  const owned=gateEnvironment(launcher,{run:join(dir,"owned"),standalone:true,owned:{NTS_DISK_CAPACITY:packet,NTS_MEMORY_PRIORITY:"culprit-search"}});
  assert.equal(owned.report.canonical,true);
  assert.equal(owned.env.NTS_DISK_CAPACITY,packet);
  const shell=gateEnvironment({...launcher,NTS_DISK_CAPACITY:packet},{run:join(dir,"launcher"),standalone:true});
  assert.deepEqual(shell.report.experiments.map(experiment=>experiment.name),["NTS_DISK_CAPACITY"],"the same value from a shell makes the run an experiment");
});

test("the 0cd07c4 probe admits oracle capture beside five attached workers with the run's disk capability", t => {
  const repo = scratchRepo(t, "historical-disk-admission");
  const historical = join(repo.dir, "historical"), archive = join(repo.dir, "historical.tar");
  mkdirSync(historical);
  // Both arms run the exact historical implementation. The archive has no
  // registered checkout, and the only pool it can see is this test's.
  const revision = "0cd07c4baf18aece08d8915a36fcfd62e4f8c126";
  const exported = spawnTest("git", gitArguments(["archive", "--output=" + archive, revision, "--",
    "tooling", "results/builds/cold-inner.json"]), {
    cwd: fileURLToPath(new URL("../..", import.meta.url)), env: repo.env, encoding: "utf8",
  });
  assert.equal(exported.status, 0, exported.stderr);
  const extracted = spawnTest("tar", ["-xf", archive, "-C", historical], { env: repo.env, encoding: "utf8" });
  assert.equal(extracted.status, 0, extracted.stderr);

  const pool = join(repo.dir, "pool");
  repo.commit({ "Cargo.toml": "[workspace]\n[profile.nts-dev]\ndebug=0\n" }, "fixture build policy");
  mkdirSync(pool);
  for (let slot = 1; slot <= 5; slot++) {
    const tree = join(pool, String(slot)), branch = `worker-${slot}`;
    repo.git(["worktree", "add", "-q", "-b", branch, tree, "main"]);
    writeWorkerPresence(tree, branch, "attached", 0);
  }
  const freeBytes = 62_130_425_856; // The incident's df -B1 reading.
  const owned = ownMemory(join(repo.dir, "machine"), { disk: { freeBytes, freeInodes: 2 ** 20 } });
  const control = join(repo.dir, "pool-capacity.json");
  writeFileSync(control, JSON.stringify({ version: 1, pool: { dir: pool, root: repo.root } }));
  const run = join(repo.dir, "run");
  mkdirSync(run);
  const script = generatedJavaScript(`
const [root, run, observations, disk] = process.argv.slice(1);
const { gateEnvironment } = await import(root + "/tooling/gate/canonical-environment.ts");
const { TemporaryAdmission } = await import(root + "/tooling/gate/admission.ts");
const planned = gateEnvironment(process.env, { run, standalone: true, owned: {
  ...JSON.parse(observations), NTS_DISK_CAPACITY: disk,
} });
const stop = new AbortController();
let receipt;
try {
  const measured = await new TemporaryAdmission({ path: run, context: { kind: "standalone" },
    reservedBytes: 2 ** 30, env: planned.env }).acquire({
    what: "oracle dependency capture", signal: stop.signal,
    report: (line, snapshot) => {
      receipt = { ...snapshot, line };
      stop.abort();
    },
  });
  measured.lease.release();
  receipt = measured.snapshot;
} catch (error) {
  if (!stop.signal.aborted || error.name !== "AbortError") throw error;
}
process.stdout.write(JSON.stringify({ ...receipt, canonical: planned.report.canonical }));
`);
  const replay = (packet: string) => {
    const child = spawnTest(process.execPath, ["--input-type=module", "-e", script,
      pathToFileURL(historical).href, run, JSON.stringify(owned), packet], {
      env: { PATH: repo.env.PATH, HOME: repo.env.HOME }, encoding: "utf8",
    });
    assert.equal(child.status, 0, child.stderr);
    return JSON.parse(child.stdout) as { freeBytes: number; diskFloorBytes: number; buildPromisesBytes: number;
      admitted: boolean; canonical: boolean; line?: string };
  };
  const before = replay(control), after = replay(candidateDiskCapacity(undefined, run));
  for (const arm of [before, after]) {
    assert.equal(arm.freeBytes, freeBytes);
    assert.equal(arm.diskFloorBytes, 40 * GiB);
    assert.equal(arm.canonical, true);
  }
  assert.equal(before.buildPromisesBytes, 35 * GiB);
  assert.equal(before.admitted, false);
  assert.match(before.line ?? "", /oracle dependency capture waits for 1\.0 GiB.+35\.0 GiB promised to builds/);
  assert.equal(after.buildPromisesBytes, 0);
  assert.equal(after.admitted, true);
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

test("a run's tooling failure identity is read from its runner's raw log", t => {
  const run = newTestScratch("measure-tooling-identity"); t.after(() => rmSync(run, { recursive: true, force: true }));
  writeFileSync(join(run, TOOLING_RAW_LOG), "tooling files: 1 in 1.0 s; their walls sum to 1.0 s, 1.0 running at once on average, of 1 at most\ntooling file     1.0 s from      0.0 s  tooling/x.test.ts (failed)\n");
  writeFileSync(join(run, "tooling.log"), "  ✖ x\n");
  assert.deepEqual(readFailureIdentities(run, ["tooling"]), { tooling: ["tooling/x.test.ts"] });
});
