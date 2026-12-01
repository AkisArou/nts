import { startTestUnit, testUserManager } from "../gate/test-unit.ts";
// refusal-diff.ts holds memory one project at a time: each project is its own
// `admit.ts --key hir-compare` job in the machine's line, its peak recorded
// under the key, and its report is the one an unadmitted comparison of the
// same listings prints. Real CLI runs in owned units, with fake compilers
// that print fixed listings and say which job they ran in.
import {fixedMembersUnitCommand} from '../gate/test-cgroup-members.ts';
import {fixtureEnvironment,assignTestValues} from '../gate/test-environment.ts';
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {mkdirSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test,type TestContext} from 'node:test';
import {fileURLToPath} from 'node:url';
import {gateEnvironment} from '../gate/canonical-environment.ts';
import {JOB_ENV,lineView} from '../gate/live-admission.ts';
import {historyFile,readCostHistory} from '../gate/step-scheduling.ts';
import {removable} from '../gate/run-temporary.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {newTestScratch} from '../gate/test-scratch.ts';
import {toolingSliceArgs,stopToolingSlice} from '../gate/tooling-slice.ts';
import {GateScopes} from '../gate/scopes/step-scope.ts';
import {CASE_KEY,caseArms,compare,report} from './refusal-diff.ts';

const ROOT=fileURLToPath(new URL('../..',import.meta.url));
const DIFF=fileURLToPath(new URL('./refusal-diff.ts',import.meta.url));
const MiB=2**20;
// Paths in this tree: a case lies inside the tree it is measured in. The fake
// compilers never read them.
const MEASURED='runtime/node/os',UNMEASURED='runtime/node/path',CRASHED='runtime/node/util';

type Seen={arm:string;cmd:string;project:string;id:string|null;key:string|null};

function fixture(t:TestContext){
  const root=newTestScratch('refusal-diff'),units:string[]=[];
  const memory=ownMemory(join(root,'memory'),{availableKiB:8*2**20,totalKiB:32*2**20,resident:{kind:'live'}});
  const env=gateEnvironment(fixtureEnvironment(t,{[JOB_ENV]:undefined}),{run:join(root,'canonical'),standalone:true,owned:memory}).env;
  const scopes=new GateScopes(env,{rank:'agent'});assignTestValues(env,{NTS_TOOLING_SLICE:scopes.slice});
  t.after(()=>{
    for(const unit of units)testUserManager('systemctl', ['stop',unit], { env:fixtureEnvironment(t) });
    stopToolingSlice(scopes.slice);
    removable(root);rmSync(root,{recursive:true,force:true});
  });
  mkdirSync(memory.NTS_GATE_COSTS_DIR,{recursive:true});
  // Two compilers: `before` compiles `lost` and `kept`; `after` refuses `lost`
  // and newly compiles `gained`. Each records the job it ran in. Each
  // project's first `before` listing holds 96 MiB until its job's sampler
  // has seen it.
  const seen=join(root,'seen.jsonl'),bins=join(root,'bin');mkdirSync(bins);
  for(const arm of ['before','after'])writeFileSync(join(bins,arm),`#!${process.execPath}
const fs=require('node:fs'),path=require('node:path');
const [cmd,...rest]=process.argv.slice(2),project=rest.at(-1),arm=path.basename(process.argv[1]),id=process.env.${JOB_ENV}??null;
let key=null;try{key=JSON.parse(fs.readFileSync(path.join(process.env.NTS_MEMORY_LEDGER,'started',id+'.json'),'utf8')).key;}catch{}
fs.appendFileSync(${JSON.stringify(seen)},JSON.stringify({arm,cmd,project,id,key})+'\\n');
// A crashed case: its compiler ends itself outright, outside any OOM. It signals
// only itself: a signal to its parent could reach whatever adopted it.
if(project===${JSON.stringify(CRASHED)})process.kill(process.pid,'SIGKILL');
const before=arm==='before';
const print=()=>{
  if(cmd==='hir')process.stdout.write(before?'2 function(s)\\nfunc kept(x: f64) -> f64 {\\nfunc lost(x: f64) -> f64 {\\n':'2 function(s)\\nfunc kept(x: f64) -> f64 {\\nfunc gained(x: f64) -> f64 {\\n');
  else process.stdout.write(before?'gained\\tnot yet\\n':'lost\\ta new reason\\n');
};
// Each project's first listing holds its memory until its job's sampler has said it saw it.
// Outside any job (the comparison run in the test's own process) there is no sampler to wait on.
if(before&&cmd==='hir'&&id!==null){
  const held=Buffer.alloc(96*2**20,1),dir=path.join(process.env.NTS_MEMORY_LEDGER,'started'),file=path.join(dir,id+'.peak');
  const sampled=()=>{try{return Number(fs.readFileSync(file,'utf8'))>=held.length;}catch{return false;}};
  const done=()=>{if(!sampled())return;watch.close();print();};
  const watch=fs.watch(dir,done);done();
}
else print();
`,{mode:0o755});
  const start=(command:string[])=>{
    const unit=`nts-test-refusal-diff-${randomUUID()}`;units.push(unit);
    const setenv=Object.entries(env).filter((pair):pair is [string,string]=>pair[1]!==undefined).map(([key,value])=>`--setenv=${key}=${value}`);
    const {child,ended:done,stopped}=startTestUnit([...toolingSliceArgs(env,'agent'),`--unit=${unit}`,'--collect','--quiet','--wait','--pipe',`--working-directory=${ROOT}`,
      '--property=LimitCORE=0','--property=Nice=19','--property=CPUAffinity=0-3 6-31','--property=TimeoutStopSec=5s','--property=RuntimeMaxSec=300s',
      ...setenv,...fixedMembersUnitCommand(command)],{env:fixtureEnvironment(t)});
    let out='',err='';
    child.stdout.setEncoding('utf8').on('data',data=>{out+=data;});child.stderr.setEncoding('utf8').on('data',data=>{err+=data;});
    return {done,stopped,get stdout(){return out;},get stderr(){return err;}};
  };
  const seenRows=()=>readFileSync(seen,'utf8').trim().split('\n').map(line=>JSON.parse(line) as Seen);
  return {root,memory,env,start,seen,seenRows,before:join(bins,'before'),after:join(bins,'after')};
}

test('each project is one job in the line, its peak recorded under the key, and the report is the unadmitted one',async t=>{
  const f=fixture(t);
  const run=f.start([process.execPath,DIFF,f.before,f.after,MEASURED,UNMEASURED]);
  assert.equal((await run.done).status,1,run.stderr);
  const rows=f.seenRows(),of=(project:string)=>rows.filter(row=>row.project===project);
  // Both arms' four processes of a project ran inside that project's one job.
  for(const project of [MEASURED,UNMEASURED]){
    assert.equal(of(project).length,4);
    assert.equal(new Set(of(project).map(row=>row.id)).size,1,`${project} runs inside one job`);
    assert.ok(of(project)[0]!.id);
    assert.deepEqual(new Set(of(project).map(row=>row.key)),new Set([CASE_KEY]),`${project}'s job is registered under ${CASE_KEY}`);
  }
  assert.notEqual(of(MEASURED)[0]!.id,of(UNMEASURED)[0]!.id,'each project is its own job');
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER),{waiting:[],started:[]},'every job left the register with its project');
  // Each project's peak went to the key's history.
  const kept=readCostHistory(historyFile(f.memory)).jobs.get(CASE_KEY);
  assert.equal(kept?.observations.length,2,run.stderr);
  assert.ok(kept!.observations.every(row=>row.peak>=96*MiB),JSON.stringify(kept!.observations));
  // The same listings compared in this process, outside the line, print the same report.
  const projects=[MEASURED,UNMEASURED],lines:string[]=[];
  const {results,unmeasured}=await compare(projects,project=>caseArms(f.before,f.after,project,f.env));
  assert.equal(report(f.before,f.after,projects,results,unmeasured,line=>lines.push(line)),1);
  assert.equal(run.stdout,lines.map(line=>line+'\n').join(''));
  assert.match(run.stdout,/STOPPED COMPILING\s+lost -- in 2 project\(s\)/);
});

test('a case whose compiler dies is not measured, and its neighbour still compares',async t=>{
  const f=fixture(t);
  const run=f.start([process.execPath,DIFF,f.before,f.after,MEASURED,CRASHED]);
  assert.equal((await run.done).status,2,run.stderr);
  for(const bin of [f.before,f.after])assert.ok(run.stdout.includes(`  NOT MEASURED  ${CRASHED}: ${bin} printed no prepared listing\n`),run.stdout);
  assert.match(run.stdout,/1 of 2 project\(s\) compared/);
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER),{waiting:[],started:[]});
});
