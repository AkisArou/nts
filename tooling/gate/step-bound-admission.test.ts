import { startTestUnit, testUserManager } from "./test-unit.ts";
import {declareOwnMembers,fixedMembersUnitCommand} from './test-cgroup-members.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {fixtureEnvironment} from "./test-environment.ts";
// A real tokened step waits past its execution allowance without spending
// it. The control holds a token forever and still reaches its own bound.
import assert from "node:assert/strict";
import {randomUUID} from "node:crypto";
import {existsSync,mkdirSync,readFileSync,renameSync,rmSync,writeFileSync} from "node:fs";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import {test,type TestContext} from "node:test";
import {oracleWorkspaceFixture} from "../differential/oracle-workspace-fixture.ts";
import {gateEnvironment} from './canonical-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import {readLedger,reserve,type Reservation} from "./memory-ledger.ts";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {removable} from "./run-temporary.ts";
import {requireOwnUnit} from "./scopes/bound-slice.ts";
import type {BoundWait} from "./step-bound.ts";
import {caseMemoryKey,caseHistoryFile,writeCaseHistory,historyFile,writeCostHistory} from './step-scheduling.ts';
import {newTestScratch} from "./test-scratch.ts";
import {spawnTest,waitFor} from "./test-wait.ts";
import {newToolingSlice,stopToolingSlice,toolingSlice} from "./tooling-slice.ts";

const SOURCE=fileURLToPath(new URL("../../",import.meta.url));
const STEP="test262-census-c", GiB=2**30;
type Observation={now:number;waiting:BoundWait|null;used_s:number;waited_s:Partial<Record<BoundWait,number>>;expired:string|null};

function fixture(t:TestContext,mode:"memory"|"priority"|"active"|"ceiling") {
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
  copyModuleClosure(["tooling/gate/run.mjs","tooling/gate/tokens.mjs"],root);
  const table=join(gate,"step-table.mjs");
  writeFileSync(table,readFileSync(table,"utf8").replace(`name: "${STEP}",`,`name: "${STEP}", bound: 3,`));
  assert.match(readFileSync(table,"utf8"),/name: "test262-census-c", bound: 3,/);
  const listed=spawnTest("sh",[join(SOURCE,"tooling/gate/all.sh"),"--list"],{env:launcherEnv,encoding:"utf8"});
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
  const clock=join(own,"clock"),observed=join(own,"observed");
  const ready=join(own,"ready"),go=join(own,"go"),entered=join(own,"entered");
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
ProgressBound.prototype.observe=function(now,waiting,cpu){
  const result=observe.call(this,now,waiting,cpu);
  durableRecord(${JSON.stringify(observed)},{now,waiting:waiting??null,...result,expired:result.expired??null});
  return result;
};
`);
  writeFileSync(join(gate,"payload.mjs"),`
import {existsSync,watch,writeFileSync} from "node:fs";
import {acquireToken} from "./tokens.mjs";
await new Promise(resolve=>{
  const watcher=watch(${JSON.stringify(own)},()=>{
    if(existsSync(${JSON.stringify(go)})){watcher.close();resolve();}
  });
  writeFileSync(${JSON.stringify(ready)},"ready");
});
const release=await acquireToken({project:"bound-control"});
writeFileSync(${JSON.stringify(entered)},"entered");
console.log("case entered");
${mode==="active"
  ?`await new Promise(()=>{watch(${JSON.stringify(own)},()=>{});});`
  :'release();console.log("case complete");'}
`);
  const {cache}=oracleWorkspaceFixture(t,root,{mode:'private',coldInstall:true});
  const memoryDir=join(own,"memory");
  const memory=gateFixtureMemory(memoryDir,root,{
    availableKiB:(mode==="active"?16:4.25)*2**20,totalKiB:16*2**20,clock:{kind:"file",file:clock},
  });
  // The blocker belongs to this test file's scope, outside the fixture runner.
  declareOwnMembers(memory,[process.pid]);
  mkdirSync(memory.NTS_GATE_COSTS_DIR,{recursive:true});
  assert.equal(writeCostHistory(historyFile(memory),{steps:[{name:STEP,memory:{unit:"token",peak:Math.floor(2*GiB/1.25)}}],
    jobs:[{key:"oracle-dependency-capture",basis:"job",width:1,peak:1}]}),undefined);
  assert.equal(writeCaseHistory(caseHistoryFile(STEP,memory,root),[{key:caseMemoryKey({step:STEP,backend:'',path:'bound-control'}),peak:Math.floor(2*GiB/1.25)}]),undefined);
  mkdirSync(join(own,"target/release"),{recursive:true});
  writeFileSync(join(own,"target/release/nts"),"#!/bin/sh\nexit 0\n",{mode:0o755});
  const run=join(own,"run"),planned=gateEnvironment({...hostEnvironment(process.env),HOME:join(own,"home")},{run,owned:{
    ...memory,...cache.owned,NTS_GATE_STEPS:STEP,NTS_GATE_SLOTS:"8",NTS_TOOLING_SLICE:slice,CARGO_TARGET_DIR:join(own,"target"),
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
  const evidence=()=>{
    const log=join(run,`${STEP}.log`);
    const events={ready:existsSync(ready),go:existsSync(go),entered:existsSync(entered),bound:observation(),exit:closed};
    return `${unit} (${run})\nLast events: ${JSON.stringify(events)}\n${output.slice(-8192)}`
      +(existsSync(log)?`\n${STEP}.log:\n${readFileSync(log,"utf8").slice(-4096)}`:"");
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
  return {run,go,entered,memory,wait,observation,evidence,finish,resume,
    waitForGrowth:()=>waitForTicket("the attainable growth request to wait",row=>row.grows!==null),
    start:async()=>{
      await wait("the paused payload's ready event",()=>existsSync(ready));
      await wait("the runner's initial bound observation",()=>observation()?.now===0);
      assert.equal(observation()?.used_s,0);
      if(mode!=="active"){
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
