import { startTestUnit, testUserManager } from "./test-unit.ts";
import {declareOwnMembers,fixedMembersUnitCommand} from './test-cgroup-members.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {fixtureEnvironment,testEnvironmentHandoff} from "./test-environment.ts";
// A real tokened step waits past its execution allowance without spending
// it. The control holds a token forever and still reaches its own bound.
import assert from "node:assert/strict";
import {randomUUID} from "node:crypto";
import {existsSync,mkdirSync,readFileSync,renameSync,rmSync,writeFileSync} from "node:fs";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import {test,type TestContext} from "node:test";
import {observeWorkerStartups} from "../census/worker-memory.ts";
import {oracleWorkspaceFixture} from "../differential/oracle-workspace-fixture.ts";
import {gateEnvironment} from './canonical-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import {readLedger,reserve,type Reservation} from "./memory-ledger.ts";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {fileInput} from "./reader-inputs/main.ts";
import {removable} from "./run-temporary.ts";
import {requireOwnUnit} from "./scopes/bound-slice.ts";
import {readCgroupIdentity} from "./scopes/memory-limits.ts";
import {ProgressBound,type BoundWait} from "./step-bound.ts";
import {caseMemoryKey,caseHistoryFile,writeCaseHistory,historyFile,writeCostHistory} from './step-scheduling.ts';
import {newTestScratch} from "./test-scratch.ts";
import {spawnTest,waitFor} from "./test-wait.ts";
import {newToolingSlice,stopToolingSlice,toolingSlice} from "./tooling-slice.ts";

const ALL_SH=fileInput(new URL("./all.sh",import.meta.url));
const CENSUS="test262-census-c", GiB=2**30;
type Observation={now:number;sample:number;waiting:BoundWait|null;starting:boolean;used_s:number;startup_s:number;waited_s:Partial<Record<BoundWait,number>>;expired:string|null};
type EntryReceipt={scope:string;lease:string};
type EntryMode="release-entry"|"wedge-entry"|"mixed-entry"|"interrupt-entry"|"interrupt-runtime-entry";

function fixture(t:TestContext,mode:"memory"|"priority"|"active"|"ceiling"|EntryMode) {
  const owner=requireOwnUnit();
  const own=newTestScratch("bound-admission"),root=join(own,"repo"),gate=join(root,"tooling/gate");
  const inherited=toolingSlice(),slice=inherited??newToolingSlice(true),unit=`nts-test-bound-admission-${randomUUID()}.service`;
  let cancel:AbortController|undefined,holder:Reservation|undefined,blocker:Reservation|undefined;
  let stopRunner:(()=>Promise<void>)|undefined;
  const resume=async()=>{blocker?.release();await blocker?.closed;};
  t.after(async()=>{
    try {
      cancel?.abort();holder?.release();await holder?.closed;
      await resume();
    } finally {
      try {
        await stopRunner?.();
      } finally {
        try {
          if(!inherited)stopToolingSlice(slice);
        } finally {
          removable(own);rmSync(own,{recursive:true,force:true});
        }
      }
    }
  });
  const launcherEnv=fixtureEnvironment(t);
  const delayedEntry=mode.endsWith("-entry");
  const counted=mode==="interrupt-runtime-entry";
  const admissionWait=mode==="memory"||mode==="priority"||mode==="ceiling";
  const step=counted?"integrity-runtime":delayedEntry?"integrity":CENSUS;
  copyModuleClosure(["tooling/gate/run.mjs","tooling/gate/tokens.mjs",
    ...(delayedEntry?[{kind:"file",url:ALL_SH} as const,"tooling/conformance/integrity-command.ts"]:[])],root);
  const table=join(gate,"step-table.mjs");
  const seconds=delayedEntry?90:3;
  writeFileSync(table,readFileSync(table,"utf8").replace(`name: "${step}",`,`name: "${step}", bound: ${seconds},`));
  assert.ok(readFileSync(table,"utf8").includes(`name: "${step}", bound: ${seconds},`));
  if(!delayedEntry){
    const listed=spawnTest("sh",[fileURLToPath(ALL_SH),"--list"],{env:launcherEnv,encoding:"utf8"});
    assert.equal(listed.status,0,listed.stderr);
    writeGateFixtureScript(join(gate,"all.sh"),`#!/bin/sh
if [ "$1" = --list ];then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
else
exec ${JSON.stringify(process.execPath)} ${JSON.stringify(join(gate,"payload.mjs"))}
fi
`);
  } else {
    // The production shell owns capture and exit status. Only the two step
    // payloads are private, so the exact integrity stderr route is exercised.
    writeFileSync(join(gate,"tooling-runner.ts"),'');
  }
  const clock=join(own,"clock"),observed=join(own,"observed");
  const ready=join(own,"ready"),go=join(own,"go"),entered=join(own,"entered");
  const attached=join(own,"attached"),ack=join(own,"ack"),runningListing=join(own,"running-listing"),runningScope=join(own,"running-scope");
  const counterFile=counted?join(own,"counters","runtime-node-fs.perf"):undefined;
  const launcherPaused=join(own,"launcher-paused"),resumeLauncher=join(own,"resume-launcher");
  writeFileSync(clock,"0");
  // Only this runner reads the controlled clock. Record its actual bound
  // observations before allowing the test to advance beyond an admission wait.
  writeFileSync(join(gate,"entry.mjs"),`
import fs,{readFileSync} from "node:fs";
import {durableRecord} from ${JSON.stringify(new URL("./durable-record.ts",import.meta.url).href)};
import {syncBuiltinESMExports} from "node:module";
// Fail at the hidden read itself, even when this real host has ample room.
const read=fs.readFileSync;
fs.readFileSync=(path,...args)=>{if(/^\\/proc\\/(meminfo|vmstat)$/.test(String(path)))throw Error("fixture reached host "+path);return read(path,...args);};
fs.statfsSync=()=>{throw Error("fixture reached host disk");};
syncBuiltinESMExports();
import {ProgressBound} from "./step-bound.ts";
const observe=ProgressBound.prototype.observe;
let sample=0;
ProgressBound.prototype.observe=function(now,waiting,cpu,steps,starting=false){
  const result=observe.call(this,now,waiting,cpu,steps,starting);
  if(cpu)sample++;
  durableRecord(${JSON.stringify(observed)},{now,sample,waiting:waiting??null,starting,...result,expired:result.expired??null});
  return result;
};
${delayedEntry?`
import {watch,existsSync} from "node:fs";
import {CaseMemoryBroker} from "./case-memory-broker.ts";
const attach=CaseMemoryBroker.prototype.attach;
CaseMemoryBroker.prototype.attach=async function(request,worker){
  await attach.call(this,request,worker);
  const receipt={scope:worker.scope,lease:request.lease};
  if(request.memory.identity.path==="running-control"){
    durableRecord(${JSON.stringify(runningScope)},receipt);
    return;
  }
  await new Promise(resolve=>{
    const watcher=watch(${JSON.stringify(own)},()=>{
      if(existsSync(${JSON.stringify(ack)})){watcher.close();resolve();}
    }).unref();
    durableRecord(${JSON.stringify(attached)},receipt);
  });
};`:""}
`);
  // Hold the counted caller after it creates the real bounded child, before
  // spawn returns to cputime. The runner and the child can still progress.
  const waitModule=JSON.stringify(new URL("./test-wait.ts",import.meta.url).href);
  const launcherBarrier=`
import {existsSync,writeFileSync} from "node:fs";
import {waitFor} from ${waitModule};
writeFileSync(${JSON.stringify(launcherPaused)},"paused");
await waitFor("the fixture to release the counted launcher",()=>existsSync(${JSON.stringify(resumeLauncher)}));
`;
  const countedLauncher=counted?`
import childProcess from "node:child_process";
import {syncBuiltinESMExports} from "node:module";
import {spawnTest} from ${waitModule};
const spawn=childProcess.spawn;
childProcess.spawn=(command,...options)=>{
  const child=spawn(command,...options);
  if(command==="systemd-run"){
    const barrier=spawnTest(process.execPath,["--input-type=module","-e",${JSON.stringify(launcherBarrier)}],
      {env:${testEnvironmentHandoff()},encoding:"utf8"},"counted launcher handoff");
    if(barrier.status!==0)throw Error(barrier.stderr||"counted launcher handoff failed");
  }
  return child;
};
syncBuiltinESMExports();
`:"";
  const delayedPayload=`
const env=${testEnvironmentHandoff(["NTS_CENSUS_MEMORY_CAP_KB"])};
${counted?'if(!process.argv.includes("--runtime"))throw Error("the runtime integrity handler did not select runtime listings");':""}
const listing=(project,args,counterFile)=>withToken(()=>runIntegrityListing(process.execPath,args,{cwd:process.cwd(),env,counterFile}),{project,backend:"c"});
${mode==="mixed-entry"?`
const running=listing("running-control",["-e",
  "const fs=require('node:fs');fs.watch(process.argv[2],()=>{});fs.writeFileSync(process.argv[1],'running-listing-control')",
  ${JSON.stringify(runningListing)},${JSON.stringify(own)}]);
`:""}
const pending=listing(${JSON.stringify(counted?"runtime/node/fs":"bound-control")},[
  "-e","require('node:fs').writeFileSync(process.argv[1],'entered');process.stdout.write('bounded-entry-control')",${JSON.stringify(entered)}
  ${counted?', "hir", "--prepared", "runtime/node/fs"':""}
],${JSON.stringify(counterFile)});
const [result]=await Promise.all([${mode==="mixed-entry"?"pending,running":"pending"}]);
if(result.status!==0)throw Error(result.stderr);
console.log(result.stdout);
await closeMemoryRun();
`;
  const payload=delayedEntry?join(root,"tooling/conformance/integrity.ts"):join(gate,"payload.mjs");
  writeFileSync(payload,`
import {existsSync,watch,writeFileSync} from "node:fs";
${delayedEntry?`import {withToken} from "../gate/tokens.mjs";
import {runIntegrityListing} from "./integrity-command.ts";
import {closeMemoryRun} from "../census/worker-memory.ts";
import {declareOwnMembers} from ${JSON.stringify(new URL("./test-cgroup-members.ts",import.meta.url).href)};
declareOwnMembers(${testEnvironmentHandoff()},[process.pid]);`:`import {acquireToken} from "./tokens.mjs";`}
${countedLauncher}
await new Promise(resolve=>{
  const watcher=watch(${JSON.stringify(own)},()=>{
    if(existsSync(${JSON.stringify(go)})){watcher.close();resolve();}
  });
  writeFileSync(${JSON.stringify(ready)},"ready");
});
${delayedEntry?delayedPayload:`
const release=await acquireToken({project:"bound-control"});
writeFileSync(${JSON.stringify(entered)},"entered");
console.log("case entered");
${mode==="active"
  ?`await new Promise(()=>{watch(${JSON.stringify(own)},()=>{});});`
  :'release();console.log("case complete");'}
`}
`);
  const {cache}=oracleWorkspaceFixture(t,root,{mode:'private',coldInstall:true});
  const memoryDir=join(own,"memory");
  const memory=gateFixtureMemory(memoryDir,root,{
    availableKiB:(admissionWait?4.25:16)*2**20,totalKiB:16*2**20,clock:{kind:"file",file:clock},
  });
  // The blocker belongs to this test file's scope, outside the fixture runner.
  declareOwnMembers(memory,[process.pid]);
  mkdirSync(memory.NTS_GATE_COSTS_DIR,{recursive:true});
  assert.equal(writeCostHistory(historyFile(memory),{steps:[{name:step,memory:{unit:"token",peak:Math.floor(2*GiB/1.25)}}],
    jobs:[{key:"oracle-dependency-capture",basis:"job",width:1,peak:1}]}),undefined);
  const cases=mode==="mixed-entry"?["bound-control","running-control"]:[counted?"runtime/node/fs":"bound-control"];
  assert.equal(writeCaseHistory(caseHistoryFile(step,memory,root),cases.map(path=>({
    key:caseMemoryKey({step,backend:delayedEntry?'c':'',path}),peak:Math.floor(2*GiB/1.25),
  }))),undefined);
  mkdirSync(join(own,"target/release"),{recursive:true});
  writeFileSync(join(own,"target/release/nts"),"#!/bin/sh\nexit 0\n",{mode:0o755});
  const run=join(own,"run"),planned=gateEnvironment({...hostEnvironment(process.env),HOME:join(own,"home")},{run,owned:{
    ...memory,...cache.owned,NTS_GATE_STEPS:step,NTS_GATE_SLOTS:"8",NTS_TOOLING_SLICE:slice,CARGO_TARGET_DIR:join(own,"target"),
    ...(delayedEntry?{NTS_CENSUS_MEMORY_CAP_KB:String(256*1024)}:{}),
    ...(mode==="ceiling"?{NTS_GATE_STEP_CEILING_S:"1"}:{}),
  }});
  // Setup and payload readiness use named event waits. The service follows
  // its owner if the test process is stopped before it can run teardown.
  const {child,ended,stopped}=startTestUnit([`--unit=${unit}`,`--slice=${slice}`,"--collect","--quiet","--wait","--pipe",
    "-p","LimitCORE=0","-p","Nice=19","-p","CPUAffinity=0-3 6-31","-p",`BindsTo=${owner}`,"-p",`After=${owner}`,
    `--working-directory=${root}`,...Object.entries(planned.env).filter((pair):pair is [string,string]=>pair[1]!==undefined).map(([key,value])=>`--setenv=${key}=${value}`),
    ...fixedMembersUnitCommand([process.execPath,'--import',join(gate,"entry.mjs"),join(gate,'run.mjs')])],{env:launcherEnv});
  let output="";child.stdout.on("data",b=>{output+=b;});child.stderr.on("data",b=>{output+=b;});
  let closed:[number|null,NodeJS.Signals|null]|undefined;
  void ended.then(({status,signal})=>{closed=[status,signal];},()=>{});
  const observation=():Observation|undefined=>existsSync(observed)?JSON.parse(readFileSync(observed,"utf8")):undefined;
  const log=join(run,`${step}.log`);
  const evidence=()=>{
    const events={ready:existsSync(ready),go:existsSync(go),attached:existsSync(attached),entered:existsSync(entered),running:existsSync(runningListing),
      launcherPaused:existsSync(launcherPaused),launcherReleased:existsSync(resumeLauncher),bound:observation(),exit:closed};
    return `${unit} (${run})\nLast events: ${JSON.stringify(events)}\n${output.slice(-8192)}`
      +(existsSync(log)?`\n${step}.log:\n${readFileSync(log,"utf8").slice(-4096)}`:"");
  };
  const wait=async(what:string,event:()=>boolean)=>{
    try { await waitFor(what,event,{stopped}); }
    catch(error) {
      stopped(); // Propagate a classified launch fault with its type.
      throw new Error(`${(error as Error).message}\n${evidence()}`,{cause:error});
    }
  };
  const finish=async()=>{
    await wait("the inner runner to close",()=>closed!==undefined);
    return closed!;
  };
  stopRunner=async()=>{
    const stop=testUserManager("systemctl", ["stop",unit], { env:launcherEnv });
    assert.ok(stop.status===0||stop.stderr.includes(`Unit ${unit} not loaded.`),stop.stderr);
    await finish();
  };
  const waitForTicket=async(what:string,select:(row:ReturnType<typeof readLedger>["waiting"][number])=>boolean)=>{
    await wait(what,()=>readLedger(memory.NTS_MEMORY_LEDGER).waiting.some(row=>select(row)&&row.fits===true));
    assert.ok(blocker?.active(),"the attainable ticket waits while the blocker holds its promise");
  };
  const startupRoot=join(planned.temporary.path,"worker-startup",step);
  return {run,step,go,entered,memory,wait,observation,evidence,finish,resume,log,ack,attached,runningListing,runningScope,counterFile,startupRoot,
    launcherPaused,resumeLauncher,
    interrupt:()=>{
      const sent=testUserManager("systemctl",["kill","--kill-whom=main","--signal=SIGTERM",unit],{env:launcherEnv});
      assert.equal(sent.status,0,sent.stderr);
    },
    waitForGrowth:()=>waitForTicket("the attainable growth request to wait",row=>row.grows!==null),
    start:async()=>{
      await wait("the paused payload's ready event",()=>existsSync(ready));
      await wait("the runner's initial bound observation",()=>observation()?.now===0);
      assert.equal(observation()?.used_s,0);
      if(admissionWait){
        // The 2 GiB lease fits beyond the floor once this promise is returned.
        blocker=await reserve({bytes:GiB,priority:mode==="priority"?"landing":"agent",what:"admission blocker"},{env:memory,used:()=>0,report:()=>{}});
      }
    },
    advance:async(now:number)=>{
      writeFileSync(clock+".next",String(now));renameSync(clock+".next",clock);
      await wait("the runner to observe its advanced clock",()=>observation()?.now===now);
      return observation()!;
    },
    preempt:async()=>{
      cancel=new AbortController();
      // The admitted landing promise keeps this ticket queued even if the runner yields.
      const pending=reserve({bytes:2*GiB,priority:"landing",what:"priority control"},{env:memory,signal:cancel.signal,used:()=>0,report:()=>{}})
        .then(value=>{holder=value;},error=>{if(!cancel!.signal.aborted)throw error;});
      await waitForTicket("the attainable higher priority request to wait",row=>row.what==="priority control");
      return async()=>{cancel!.abort();await pending;holder?.release();await holder?.closed;};
    }};
}

for(const mode of ["memory","priority"] as const)test(`a census resumes after a ${mode} admission wait past its execution allowance`,async t=>{
  const f=fixture(t,mode);
  await f.start();
  const release=mode==="priority"?await f.preempt():async()=>{};
  writeFileSync(f.go,"go");
  await f.wait(`the broker's ${mode} admission wait`,()=>f.observation()?.waiting===mode);
  if(mode==="memory")await f.waitForGrowth();
  const elapsed=await f.advance(4500);
  assert.equal(elapsed.used_s,0);
  assert.equal(elapsed.waited_s[mode],4.5);
  assert.equal(elapsed.expired,null);
  await release();await f.resume();
  assert.deepEqual(await f.finish(),[0,null],f.evidence());
  const summary=JSON.parse(readFileSync(join(f.run,"summary.json"),"utf8"));
  assert.equal(summary.steps[0].verdict,"PASS",f.evidence());
  assert.equal(summary.steps[0].bound_clock.execution_s,0);
  assert.equal(summary.steps[0].bound_clock.admission_wait_s[mode],4.5);
  assert.match(readFileSync(summary.steps[0].log,"utf8"),/case complete/);
  assert.deepEqual(readLedger(f.memory.NTS_MEMORY_LEDGER),{waiting:[],admitted:[]});
});

test("startup and execution share the allowance and CPU pressure discount",()=>{
  const clock=new ProgressBound({execution_s:6},0);
  clock.observe(0,undefined,{usageUsec:0,waitingUsec:0},undefined,true);
  clock.observe(4000);
  const state=clock.observe(8000,undefined,{usageUsec:1_000_000,waitingUsec:2_000_000});
  assert.equal(state.cpu_lost_s,2);
  assert.equal(state.used_s,6);
  assert.equal(state.startup_s,3);
  assert.equal(state.expired,"execution_s");
});

const entryCases=[
  ["release-entry","integrity runs the worker after a delayed broker acknowledgement"],
  ["wedge-entry","integrity names and drains a wedged launch at the step bound"],
  ["mixed-entry","integrity charges mixed startup and execution and names only the pending scope"],
  ["interrupt-entry","integrity retains the live startup warning on interruption"],
  ["interrupt-runtime-entry","integrity-runtime retains a counted listing's live startup warning on interruption"],
] as const satisfies readonly (readonly [EntryMode,string])[];

for(const [mode,title] of entryCases)test(title,async t=>{
  const f=fixture(t,mode);await f.start();writeFileSync(f.go,"go");
  await f.wait("the broker to register and hold the worker's acknowledgement",()=>existsSync(f.attached));
  const {scope,lease}:EntryReceipt=JSON.parse(readFileSync(f.attached,"utf8"));
  const unit=scope.split("/").at(-1)!;
  const phase=`(scope ${unit}): waiting for the case memory broker acknowledgement`;
  assert.doesNotThrow(()=>readCgroupIdentity(scope),f.evidence());
  // The broker can receive attach before the shell publishes this phase.
  await f.wait("the pending worker to publish its broker-ack marker",()=>
    observeWorkerStartups(f.startupRoot,lease).pending.some(description=>description.endsWith(phase)));
  if(f.counterFile)await f.wait("the counted caller to pause after spawn",()=>existsSync(f.launcherPaused));
  const mixed=mode==="mixed-entry", interrupted=mode.startsWith("interrupt-");
  let runningScope:string|undefined;
  if(mixed){
    await f.wait("the second listing to enter and stay live",()=>existsSync(f.runningListing));
    const receipt:EntryReceipt=JSON.parse(readFileSync(f.runningScope,"utf8"));
    runningScope=receipt.scope;
    assert.doesNotThrow(()=>readCgroupIdentity(receipt.scope),f.evidence());
  }
  const sample=f.observation()!.sample;
  await f.wait("the runner to sample the held workers",()=>(f.observation()?.sample??0)>sample);
  assert.equal(f.observation()?.starting,!mixed,f.evidence());
  const delayed=await f.advance(61_000);
  assert.equal(delayed.used_s,61);
  assert.equal(delayed.startup_s,mixed?0:61);
  assert.equal(delayed.expired,null);
  const warned=()=>readFileSync(f.log,"utf8").split("\n").some(line=>
    line.startsWith("bounded worker startup delayed by at least 60000 ms")&&line.includes(phase));
  if(f.counterFile){
    assert.equal(warned(),false,f.evidence());
    writeFileSync(f.resumeLauncher,"resume");
  }
  await f.wait("the live integrity log to diagnose the crossed 60 s threshold",warned);
  if(f.counterFile){
    const warning=readFileSync(f.log,"utf8").split("\n").find(line=>line.startsWith("bounded worker startup delayed")&&line.includes(phase));
    assert.ok(warning?.includes("perf stat")&&warning.includes(f.counterFile),f.evidence());
    assert.equal(existsSync(f.counterFile),false,f.evidence());
  }
  assert.equal(existsSync(f.entered),false,f.evidence());
  if(mode==="release-entry"){
    writeFileSync(f.ack,"acknowledge");
    assert.deepEqual(await f.finish(),[0,null],f.evidence());
  }else if(interrupted){
    f.interrupt();
    assert.deepEqual(await f.finish(),[143,null],f.evidence());
  }else{
    const expired=await f.advance(91_000);
    assert.equal(expired.expired,"execution_s");
    assert.equal(expired.used_s,91);
    assert.equal(expired.startup_s,mixed?0:91);
    assert.deepEqual(await f.finish(),[1,null],f.evidence());
  }
  const summary=JSON.parse(readFileSync(join(f.run,"summary.json"),"utf8")),row=summary.steps[0];
  assert.equal(row.name,f.step);
  assert.equal(row.bound_clock.execution_s,mixed?91:0);
  assert.ok(Object.values(row.bound_clock.admission_wait_s).every(seconds=>seconds===0),f.evidence());
  assert.ok(warned(),f.evidence());
  if(mode==="release-entry"){
    assert.equal(row.verdict,"PASS",f.evidence());
    assert.equal(row.bound_clock.startup_s,61);
    assert.equal(existsSync(f.entered),true,f.evidence());
    assert.match(readFileSync(f.log,"utf8"),/^bounded-entry-control$/m);
  }else if(interrupted){
    assert.equal(summary.interrupted,"signal SIGTERM");
    assert.equal(row.verdict,"NOT RUN",f.evidence());
    assert.equal(row.bound_clock.startup_s,61);
    assert.equal(existsSync(f.entered),false,f.evidence());
  }else{
    assert.equal(row.verdict,"INSTRUMENT",f.evidence());
    assert.equal(row.instrument.kind,"step-bound");
    assert.equal(row.bound_clock.startup_s,mixed?0:91);
    assert.match(row.reason,/step exceeded its bound of 90 s.*bounded-entry-control/);
    assert.ok(row.reason.includes(phase),row.reason);
    if(runningScope){
      assert.deepEqual([...row.reason.matchAll(/\(scope ([^)]+)\)/g)].map(match=>match[1]),[unit],row.reason);
      assert.doesNotMatch(row.reason,/running-listing-control/);
      assert.throws(()=>readCgroupIdentity(runningScope!),{code:"ENOENT"},f.evidence());
    }
    assert.equal(existsSync(f.entered),false,f.evidence());
  }
  if(f.counterFile)assert.equal(existsSync(f.counterFile),false,f.evidence());
  assert.throws(()=>readCgroupIdentity(scope),{code:"ENOENT"},f.evidence());
  assert.deepEqual(readLedger(f.memory.NTS_MEMORY_LEDGER),{waiting:[],admitted:[]});
});

for(const mode of ["active","ceiling"] as const)test(`${mode==="active"?"a census holding a case":"a waiting census under a landing wall ceiling"} still reaches its bound`,async t=>{
  const f=fixture(t,mode);await f.start();writeFileSync(f.go,"go");
  if(mode==="active")await f.wait("the case's entered event",()=>existsSync(f.entered));
  else {
    await f.wait("the broker's memory admission wait",()=>f.observation()?.waiting==="memory");
    await f.waitForGrowth();
  }
  const elapsed=await f.advance(mode==="active"?4000:4500);
  assert.equal(elapsed.expired,mode==="active"?"execution_s":"wall_s");
  assert.equal(elapsed.used_s,mode==="active"?4:0);
  assert.deepEqual(await f.finish(),[1,null],f.evidence());
  const row=JSON.parse(readFileSync(join(f.run,"summary.json"),"utf8")).steps[0];
  assert.equal(row.verdict,"INSTRUMENT",f.evidence());assert.equal(row.instrument.kind,"step-bound");
  assert.match(row.reason,mode==="active"?/step exceeded its bound of 3 s/:/landing wall ceiling of 1 s/);
  if(mode==="ceiling") {
    assert.equal(row.bound_clock.admission_wait_s.memory,4.5);
    assert.equal(existsSync(f.entered),false,f.evidence());
  }
});
