import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdirSync,readFileSync,readdirSync,symlinkSync,writeFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {dirname,join,resolve} from 'node:path';
import {test} from 'node:test';
import {gateEnvironment,sealOracleRun} from '../gate/canonical-environment.ts';
import type {GateEnvironment} from '../gate/environment-types.ts';
import {hostEnvironment} from '../gate/host-environment.ts';
import {programOracleConsumers,readsProgram} from '../gate/program-oracle-consumers.ts';
import {PRIORITIES} from '../gate/ranks.ts';
import {finishRunTemporary} from '../gate/run-temporary.ts';
import {STEPS} from '../gate/step-table.mjs';
import {declareOwnMembers} from '../gate/test-cgroup-members.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {newTestScratch} from '../gate/test-scratch.ts';
import {ORACLE_EXECUTION_FILES} from './oracle-runtime.ts';
import {REPOSITORY} from './oracle-services.ts';
import {removeOracleSnapshot} from './oracle-snapshot.ts';
import {setupOracleTestEnvironment} from './oracle-test-fixture.ts';
import {programAnswersRule,programAnswersRuleFrom,PROGRAM_ANSWERS,READS_THE_HOST,type ProgramAnswersReport} from './program-kept-answers.ts';
import type {ProgramOracleTask} from './program-oracles.ts';

const BY_HAND={canonical:false,rank:'agent',recordsTimes:false,steps:['jvm']} as const;

test('only a run someone starts by hand takes kept answers; every other names the rule that refuses it',()=>{
  const rule=(run:Partial<Parameters<typeof programAnswersRule>[0]>={})=>programAnswersRule({...BY_HAND,steps:[...BY_HAND.steps],...run});
  assert.deepEqual(rule(),{take:true,steps:['jvm']});
  for(const rank of PRIORITIES.filter(rank=>rank!=='agent')){
    const refused=rule({rank});assert.equal(refused.take,false);
    if(!refused.take)assert.match(refused.why,new RegExp(`the ${rank} rank decides`));
  }
  for(const [run,why] of [[{canonical:true},/canonical run is evidence/],[{recordsTimes:true},/records step times/]] as const){
    const refused=rule(run);assert.equal(refused.take,false);if(!refused.take)assert.match(refused.why,why);
  }
  assert.deepEqual(programAnswersRuleFrom({[PROGRAM_ANSWERS]:JSON.stringify(rule())}),rule());
  assert.equal(programAnswersRuleFrom({}).take,false,'a producer nobody handed a rule measures');
});

test('a run by hand answers the programs its steps read, and every consumer reads some',()=>{
  const areas=['tests/programs/a','tests/outcomes/a','outcome-control/typed','gate/jvm-sweep','benchmarks/cases/a'];
  for(const step of programOracleConsumers(STEPS)){
    const read=areas.filter(area=>readsProgram([step],area));
    assert.ok(read.length>0&&read.length<areas.length,step+' names what it reads: '+read.join(', '));
  }
  assert.deepEqual(areas.filter(area=>readsProgram(['program-oracles'],area)),areas,'the producer alone answers all');
  assert.deepEqual(areas.filter(area=>readsProgram(['outcomes','bench-agree'],area)),['tests/outcomes/a','outcome-control/typed','benchmarks/cases/a']);
});

test('a source that may read the host is recognised by what it names',()=>{
  for(const text of ['Date.UTC(0)','new Date(0)','Math.random()','performance.timeOrigin','process.pid','setImmediate(f)','new WeakRef(x)','crypto.randomUUID()',
    "import fs from 'node:os'","import {readFileSync} from 'fs'","await import('http')",'fetch(url)','x.toLocaleString()','new Intl.NumberFormat()'])assert.match(text,READS_THE_HOST);
  for(const text of ['const update=1;','processed.length','randomised','import {fs} from "./fs.ts"','class Dates{}'])assert.doesNotMatch(text,READS_THE_HOST);
});

// The real producer, SDK, node and supervisor over a corpus of its own. Its
// planner is the compiler's, behind a shim that can change what it plans.
// A package's link is kept-answers.test.ts's control: a program that imports
// one is measured every time, for what is installed beside it.
test('a second run takes what the first measured, and measures again whatever changed',async t=>{
  await setupOracleTestEnvironment();
  const root=newTestScratch('program-kept');let privateRun:GateEnvironment|undefined;
  t.after(()=>{try{if(privateRun)finishRunTemporary(privateRun.temporary,privateRun.env.HOME!,true,{host:privateRun.observations});}finally{removeOracleSnapshot(root);}});
  const write=(file:string,text:string)=>{mkdirSync(dirname(join(root,file)),{recursive:true});writeFileSync(join(root,file),text);};
  const task=(subject:string,mode:ProgramOracleTask['mode'],files:Record<string,string>):ProgramOracleTask=>{
    write(subject+'/package.json','{"type":"module"}');
    write(subject+'/tsconfig.json',JSON.stringify({compilerOptions:{target:'ESNext',module:'ESNext',moduleResolution:'Bundler',rootDir:'src',strict:true,allowImportingTsExtensions:true,noEmit:true},include:['src']}));
    for(const [file,text] of Object.entries(files))write(subject+'/'+file,text);
    return {subject,project:join(root,subject,'tsconfig.json'),entry:join(root,subject,'src/main.ts'),mode,program:false,observations:[]};
  };
  const imports='tests/programs/imports',observed='tests/outcomes/observed',chance='tests/programs/chance',prints='tests/programs/prints';
  const tasks=[
    task(imports,'calls',{'src/main.ts':"import {step} from './step.ts';\nexport function answer(x:number):number{return x+step;}\n",'src/step.ts':'export const step:number=19;\n'}),
    task(observed,'observation',{'src/main.ts':"import {name} from './name.mjs';\nconsole.log(name);\n",'src/name.mjs':"export const name='one';\n"}),
    task(chance,'calls',{'src/main.ts':'export function answer(x:number):number{return Math.random()<1?x:0;}\n'}),
    task(prints,'calls',{'src/main.ts':'export function answer(x:number):number{console.log(x);return x;}\n'}),
  ];

  const binary=resolve(process.env.NTS_BIN??join(REPOSITORY,'target/release/nts')),profile=join(root,'target/nts-dev'),control=join(root,'planner-control');
  mkdirSync(profile,{recursive:true});symlinkSync(binary,join(profile,'nts'));writeFileSync(control,'{"supervisor":"private"}');
  writeFileSync(join(profile,'oracle-plan'),`#!/usr/bin/env node
import {readFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
const args=process.argv.slice(2),planning=args[0]!=='--execute';
const ran=spawnSync(${JSON.stringify(join(dirname(binary),'oracle-plan'))},args,{stdio:planning?['inherit','pipe','inherit']:'inherit',encoding:'utf8',maxBuffer:64*2**20});
if(planning&&ran.stdout){
  const end=ran.stdout.indexOf('\\n'),{supervisor:_own,...plan}=JSON.parse(ran.stdout.slice(end+1)),{comment,...changed}=JSON.parse(readFileSync(${JSON.stringify(control)},'utf8'));
  process.stdout.write(ran.stdout.slice(0,end+1)+JSON.stringify({...plan,...changed,driver:plan.driver+(comment??'')})+'\\n');
}
process.exitCode=ran.status??1;
`,{mode:0o755});
  const memory=ownMemory(join(root,'memory'));declareOwnMembers(memory,[process.pid]);
  privateRun=await sealOracleRun(gateEnvironment(hostEnvironment(process.env),{run:join(root,'run'),standalone:true,
    oracleAdmissionContext:'gate',owned:{NTS_BIN:join(profile,'nts'),...memory}}));
  const env=privateRun.env,kept=join(root,'kept');let runs=0;
  const launch=`import {durableRecord} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};
import {produceProgramOracles} from ${JSON.stringify(new URL('./program-oracles.ts',import.meta.url).href)};
const [,options]=process.argv,{report,...rest}=JSON.parse(options);
durableRecord(report,await produceProgramOracles({jobs:2,...rest}));`;
  /** One run: what it says it took, measured and compared, and the answers it published. */
  const run=(take:boolean)=>{
    const directory=join(root,'publication-'+runs++),report=directory+'.json';
    const ran=spawnSync(process.execPath,['--input-type=module','-e',launch,JSON.stringify({directory,tasks,kept,report,rule:take?{take:true,steps:['jvm']}:{take:false,why:'a control'}})],
      {encoding:'utf8',maxBuffer:8*2**20,env});
    assert.equal(ran.status,0,ran.stdout+ran.stderr);
    return {...JSON.parse(readFileSync(report,'utf8')) as ProgramAnswersReport,out:ran.stdout};
  };
  const first=run(true);
  assert.deepEqual([first.taken,first.measured],[0,4],first.out);
  assert.match(first.out,/may read the clock[^:]*: 1: tests\/programs\/chance/);
  assert.match(first.out,/printed beside its calls[^:]*: 1: tests\/programs\/prints/);
  const again=run(true);
  assert.deepEqual([again.taken,again.measured],[2,2],again.out);

  // From here on, only the two programs whose answers are kept.
  tasks.length=2;
  const guard=run(false);
  assert.deepEqual([guard.taken,guard.measured,guard.compared,guard.differed],[0,2,2,[]],guard.out);
  assert.match(guard.out,/2 measured: a control/);
  write(imports+'/src/step.ts','export const step:number=23;\n');
  const module=run(true);assert.deepEqual([module.taken,module.measured],[1,1],'an edited imported module\n'+module.out);
  writeFileSync(control,'{"supervisor":"private","comment":"\\n// another case\\n"}');
  write(observed+'/src/name.mjs',"export const name='two';\n");
  const both=run(true);assert.deepEqual([both.taken,both.measured],[0,2],'a changed generated case, and a module only node reads\n'+both.out);

  // The full check's guard: a kept answer that is wrong under its own seal.
  const [folder]=readdirSync(kept),file=join(kept,folder!,'answers.jsonl');
  const lines=readFileSync(file,'utf8').split('\n').filter(Boolean),at=lines.findIndex(line=>line.includes('"subject":"'+observed+'"'));
  assert.ok(at>=0);
  const seal=lines[at]!.slice(0,64),said=lines[at]!.slice(65),wrong=said.replace('two\\n','six\\n');
  assert.notEqual(said,wrong);
  const place=(sha:string)=>writeFileSync(file,lines.with(at,sha+' '+wrong).join('\n')+'\n');
  place(createHash('sha256').update(wrong).digest('hex'));
  const caught=run(false);
  assert.deepEqual([caught.compared,caught.differed],[2,[observed]],caught.out);
  assert.match(caught.out,/KEPT ANSWER DIFFERS: tests\/outcomes\/observed/);
  place(seal);
  const unsealed=run(true);assert.deepEqual([unsealed.taken,unsealed.measured],[1,1],'an edited line is not read\n'+unsealed.out);

  // Over its bound is no answer: it is kept as that, compared with nothing, and never in an answer's place.
  const budgets=spawnSync(process.execPath,['--input-type=module','-e',`import assert from 'node:assert/strict';
import {openKeptPrograms} from ${JSON.stringify(new URL('./program-kept-answers.ts',import.meta.url).href)};
const [,options]=process.argv,{task,directory}=JSON.parse(options),asked={question:'asked',driverSha256:'d'.repeat(64)},capture={observations:[]};
const own={version:1,subject:task.subject,project:task.project,entry:task.entry,driverSha256:asked.driverSha256};
const over=(cpu,phase='execute')=>({...own,kind:'budget',budget:{phase,outcome:'timeout',bound:15,signal:'SIGKILL',reason:'process 1 own CPU reached '+cpu}});
const answer={...own,kind:'calls',count:1,rows:['answer 0 19'],stdout:[],stderr:[]};
const store=openKeptPrograms(directory);
assert.equal(store.keep(task,asked,over(15.1),capture,''),undefined);store.save();
const next=openKeptPrograms(directory),taken=next.take(task,asked).answer;
assert.deepEqual([taken.kind,taken.budget.outcome,taken.budget.bound],['budget','timeout',15]);assert.match(taken.budget.reason,/kept from an earlier run/);
assert.equal(next.take(task,{...asked,question:'another'}),undefined);
assert.equal(next.differs(task,asked,over(16)),undefined);assert.equal(next.differs(task,asked,answer),undefined);
assert.equal(next.keep(task,asked,answer,capture,''),undefined);
assert.equal(next.keep(task,asked,over(17),capture,''),undefined);assert.equal(next.take(task,asked).answer.kind,'calls');
assert.equal(next.differs(task,asked,over(17)),undefined);
assert.equal(next.keep(task,{},over(18,'plan'),capture,''),'question');`,JSON.stringify({task:tasks[0],directory:join(root,'kept-budgets')})],{encoding:'utf8',env});
  assert.equal(budgets.status,0,budgets.stdout+budgets.stderr);
  assert.ok(ORACLE_EXECUTION_FILES.includes('oracle-execution-policy.ts'),'the bound is part of what the store is kept under');

  writeFileSync(control,'{}');
  const unnamed=run(true);
  assert.deepEqual([unnamed.taken,unnamed.measured],[1,1],'a planner that names no supervisor\n'+unnamed.out);
  assert.match(unnamed.out,/does not name its supervisor/);
});
