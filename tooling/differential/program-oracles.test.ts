import {declareOwnMembers} from '../gate/test-cgroup-members.ts';
import {fixtureEnvironment} from "../gate/test-environment.ts";
import assert from 'node:assert/strict';
import {existsSync,mkdirSync,readFileSync,readdirSync,symlinkSync,writeFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {createRequire} from 'node:module';
import {dirname,join,resolve} from 'node:path';
import {test} from 'node:test';
import {REPOSITORY,verifyToolchain} from './oracle-services.ts';
import {oracleRecipeIdentity} from './oracle-runtime.ts';
import {removeOracleSnapshot} from './oracle-snapshot.ts';
import * as producer from './program-oracles.ts';
import {PROGRAM_EMIT_PROJECTS,programOracleDirectory,programOracleSources,hasOracleWork,type ProgramOracleTask} from './program-oracles.ts';
import {openProgramOracleResults,programOracleHandoff} from './oracle-results.ts';
import {setupOracleTestEnvironment} from './oracle-test-fixture.ts';
import {gateEnvironment,sealOracleRun} from '../gate/canonical-environment.ts';
import {hostEnvironment,oracleToolchainLocation} from '../gate/host-environment.ts';
import type {GateEnvironment} from '../gate/environment-types.ts';
import {newTestScratch} from '../gate/test-scratch.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {finishRunTemporary} from '../gate/run-temporary.ts';

function plannerShim(target:string,calls:string):string{
  return `#!/usr/bin/env node
import {appendFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {ToolingInstrumentError} from ${JSON.stringify(new URL('../gate/step-result.ts',import.meta.url).href)};
appendFileSync(${JSON.stringify(calls)},process.argv[1]+'\\n');
const target=${JSON.stringify(target)},result=spawnSync(target,process.argv.slice(2),{stdio:'inherit'});
if(result.error)throw new ToolingInstrumentError('tooling-setup','cannot start oracle planner '+target+': '+result.error.message);
if(result.signal)throw new ToolingInstrumentError('tooling-setup','oracle planner '+target+' stopped by '+result.signal);
process.exitCode=result.status??1;
`;
}

for(const kind of ['missing','signal'] as const)test('the planner shim retains the '+kind+' binary diagnostic as a named instrument',t=>{
  const root=newTestScratch('planner-shim');t.after(()=>removeOracleSnapshot(root));
  const target=join(root,'planner-'+kind),shim=join(root,'oracle-plan'),calls=join(root,'calls');
  if(kind==='signal')writeFileSync(target,'#!/bin/sh\nkill -TERM $$\n',{mode:0o755});
  writeFileSync(shim,plannerShim(target,calls),{mode:0o755});
  const result=spawnSync(process.execPath,[shim,'project.json'],{env:fixtureEnvironment(t),encoding:'utf8'});
  assert.notEqual(result.status,0);assert.match(result.stderr,/ToolingInstrumentError:/);
  assert.ok(result.stderr.includes(target),result.stderr);
  assert.match(result.stderr,kind==='missing'?/cannot start oracle planner.*ENOENT/s:/stopped by SIGTERM/);
  assert.equal(readFileSync(calls,'utf8'),shim+'\n');
});

test('a recorded budget is retried without treating its missing count as zero',()=>{
  assert.equal(hasOracleWork({kind:'budget'}),true);
  assert.equal(hasOracleWork({kind:'measured',count:4}),true);
  assert.equal(hasOracleWork({kind:'measured',count:0}),false);
  assert.equal(hasOracleWork({kind:'program'}),true,'a whole program is run whole');
  assert.equal(hasOracleWork({kind:'no-oracle'}),false);
});

test('a plan budget is work to retry: its entry is planned again, once per fixture',()=>{
  const row=(source:string,kind:'measured'|'no-oracle',count?:number)=>({kind,source,signature:'s',keys:{c:'k'},cases_sha256:'c',driver_sha256:'d',...(count===undefined?{}:{count})});
  const plan=(source:string)=>({source,backends:['c'],budget:{version:2 as const,phase:'plan' as const,outcome:'timeout' as const,bound:600,signal:'SIGKILL'},
    revision:{entry:'e',node:'n',producer:'p',policy:'q'}});
  const measured='tests/programs/measured/src/main.ts',unplanned='benchmarks/cases/slow/case.ts',bare='tests/programs/bare/src/main.ts';
  assert.deepEqual(programOracleSources({rows:[row(measured,'measured',4),row(bare,'no-oracle')],unplanned:[plan(unplanned),plan(measured)]}),[measured,unplanned],
    'a plan budget alone is a task, and one beside its own row is the same task');
  assert.deepEqual(programOracleSources({rows:[row(bare,'no-oracle')],unplanned:[plan(bare)]}),[bare],'a plan budget is work where a no-oracle row is none');
  assert.throws(()=>programOracleSources({rows:[row(measured,'measured',4)],unplanned:[plan('tests/programs/measured/src/other.ts')]}),/multiple source entries: tests\/programs\/measured/);
});

test('the example corpus names every type-directed emit project, and names only those',()=>{
  const location=oracleToolchainLocation(),{compiler}=verifyToolchain(location),require=createRequire(join(location,'package.json'));
  const {API}:typeof import('typescript/sync')=require('typescript/sync'),ast:typeof import('typescript/ast')=require('typescript/ast');
  const api=new API({cwd:REPOSITORY,tsserverPath:compiler});
  // Type-directed: decorator metadata or a const enum, which emit needs the checker for.
  const typeDirected=(project:string):boolean=>{
    const parsed=api.parseConfigFile(join(REPOSITORY,project,'tsconfig.json'));
    assert.equal(parsed.errors.length,0,project);
    if(parsed.options.emitDecoratorMetadata)return true;
    return parsed.fileNames.some(file=>{
      if(/\.d\.[cm]?ts$/.test(file))return false;
      const lease=api.createSourceFile(file,readFileSync(file,'utf8'));
      try{
        let found=false;
        const visit=(node:import('typescript/ast').Node):void=>{
          if(ast.isEnumDeclaration(node)&&node.modifiers?.some(modifier=>modifier.kind===ast.SyntaxKind.ConstKeyword))found=true;
          else if(!found)node.forEachChild(visit);
        };
        visit(lease.sourceFile);return found;
      }finally{lease.dispose();}
    });
  };
  try{
    // The whole corpus, not the projects the records measure today: a pending
    // fixture is measured once its record lands, so it is named when it lands.
    const corpus=join(REPOSITORY,'tests/programs');
    const directed=readdirSync(corpus).filter(name=>existsSync(join(corpus,name,'tsconfig.json'))&&typeDirected('tests/programs/'+name));
    assert.deepEqual(directed.sort(),[...PROGRAM_EMIT_PROJECTS].sort(),'a type-directed project must be named before the standalone path can run it');
  }finally{api.close();}
});

test('program consumers read completed answers from an nts-dev planner after the SDK workers drain',async t=>{
  await setupOracleTestEnvironment();
  const root=newTestScratch('program-producer');let privateRun:GateEnvironment|undefined;
  t.after(()=>{try{if(privateRun)finishRunTemporary(privateRun.temporary,privateRun.env.HOME!,true,{host:privateRun.observations});}finally{removeOracleSnapshot(root);}});
  const project=join(root,'input'),source=join(project,'src');mkdirSync(source,{recursive:true});
  writeFileSync(join(project,'package.json'),'{"type":"module"}');
  writeFileSync(join(project,'tsconfig.json'),JSON.stringify({compilerOptions:{target:'ESNext',module:'ESNext',moduleResolution:'Bundler',rootDir:'src',strict:true},include:['src']}));
  writeFileSync(join(source,'main.ts'),'export function answer(x:number):number{return x+19;}\n');
  const observed=join(root,'observation'),observedSources=join(observed,'src');mkdirSync(observedSources,{recursive:true});
  writeFileSync(join(observed,'package.json'),'{"type":"module"}');
  writeFileSync(join(observed,'tsconfig.json'),readFileSync(join(project,'tsconfig.json')));
  writeFileSync(join(observedSources,'value.mjs'),'export const value=23;\n');
  writeFileSync(join(observedSources,'main.ts'),"import {value} from './value.mjs';console.log(value);\n");
  const printing=join(root,'printing');mkdirSync(join(printing,'src'),{recursive:true});
  for(const file of ['package.json','tsconfig.json'])writeFileSync(join(printing,file),readFileSync(join(project,file)));
  writeFileSync(join(printing,'src/main.ts'),'export function answer(x:number):number{console.log(x);return x+19;}\n');
  const tasks:ProgramOracleTask[]=[{subject:'tests/programs/private-producer',project:join(project,'tsconfig.json'),entry:join(source,'main.ts'),mode:'calls',program:false,observations:[]},
    {subject:'tests/programs/printing-producer',project:join(printing,'tsconfig.json'),entry:join(printing,'src/main.ts'),mode:'calls',program:false,observations:[]},
    {subject:'tests/outcomes/private-producer',project:join(observed,'tsconfig.json'),entry:join(observedSources,'main.ts'),mode:'observation',program:false,observations:[]}];
  const binary=resolve(process.env.NTS_BIN??join(REPOSITORY,'target/release/nts'));
  const profile=join(root,'target/nts-dev'),calls=join(root,'planner-calls');mkdirSync(profile,{recursive:true});
  symlinkSync(binary,join(profile,'nts'));
  const planner=join(profile,'oracle-plan');
  writeFileSync(planner,plannerShim(join(dirname(binary),'oracle-plan'),calls),{mode:0o755});
  // The producers' pool reserves in a ledger of the run's own, against an
  // ample reading, never the machine's.
  const memory=ownMemory(join(root,'memory'));declareOwnMembers(memory,[process.pid]);
  privateRun=await sealOracleRun(gateEnvironment(hostEnvironment(process.env),{run:join(root,'run'),standalone:true,
    oracleAdmissionContext:'gate',owned:{NTS_BIN:join(profile,'nts'),...memory}}));
  const privateEnv=privateRun.env;
  const missing=spawnSync(process.execPath,['--input-type=module','-e',`
import assert from 'node:assert/strict';
import {produceProgramOracles} from ${JSON.stringify(new URL('./program-oracles.ts',import.meta.url).href)};
await assert.rejects(produceProgramOracles({jobs:1,tasks:[]}),/publication requires an explicit absolute root/);`],
    {encoding:'utf8',env:privateEnv});
  assert.equal(missing.status,0,missing.stdout+missing.stderr);
  const stepPublication=programOracleDirectory(privateEnv),fixturePublication=join(root,'fixture-publication');
  const launch=`import {produceProgramOracles} from ${JSON.stringify(new URL('./program-oracles.ts',import.meta.url).href)};
await produceProgramOracles({directory:process.argv[1],jobs:1,tasks:JSON.parse(process.argv[2])});`;
  // Both producers inherit the exact same TMPDIR and run capability. The
  // completed step publication remains present when the fixture publishes.
  for(const directory of [stepPublication,fixturePublication]){
    const produced=spawnSync(process.execPath,['--input-type=module','-e',launch,directory,JSON.stringify(tasks)],
      {encoding:'utf8',maxBuffer:8*1024**2,env:privateEnv});
    assert.equal(produced.status,0,produced.stdout+produced.stderr);
    assert.equal(openProgramOracleResults(programOracleHandoff(join(directory,'results')),oracleRecipeIdentity()).get(tasks[0]!.subject).kind,'calls');
  }
  assert.deepEqual(readFileSync(calls,'utf8').trim().split('\n'),Array(8).fill(planner));
  const handoff=programOracleHandoff(join(fixturePublication,'results'));
  const reader=openProgramOracleResults(handoff,oracleRecipeIdentity()),answer=reader.get(tasks[0]!.subject);
  assert.equal(answer.kind,'calls');if(answer.kind!=='calls')throw Error('missing calls');
  assert.ok(answer.count>1);assert.equal(answer.rows.length,answer.count);
  assert.equal(answer.replay,undefined,'no window of silent calls prints anything');
  const printed=reader.get(tasks[1]!.subject);assert.equal(printed.kind,'calls');
  if(printed.kind!=='calls')throw Error('missing calls');
  assert.ok(printed.stdout.length>0);assert.ok(printed.replay,'a backend may ask what some of the calls print');
  const observation=reader.get(tasks[2]!.subject);assert.equal(observation.kind,'observation');
  if(observation.kind!=='observation')throw Error('missing observation');
  assert.equal(observation.observation.result,'exit 0');assert.equal(observation.observation.printed.stdout,'23\n');
  for(const task of tasks.slice(0,2)){const ran=spawnSync(binary,['check',task.project],{encoding:'utf8',maxBuffer:8*1024**2,
    env:{...privateEnv,NTS_PROGRAM_ORACLE:JSON.stringify(handoff),NTS_ORACLE_TYPESCRIPT:join(root,'there-is-no-sdk-here'),NODE_OPTIONS:'--no-experimental-strip-types',NTS_BACKEND:'c'}});
  assert.equal(ran.status,0,ran.stdout+ran.stderr);
  assert.match(ran.stdout,/agreed on/);}
  writeFileSync(join(source,'main.ts'),'export function answer(x:number):number{return x+23;}\n');
  assert.throws(()=>reader.get(tasks[0]!.subject),/filesystem .* changed/);
});


test('the generated JVM sweep is a producer-owned program with unchanged source',t=>{
  const root=newTestScratch('program-sweep');t.after(()=>removeOracleSnapshot(root));
  const api=producer as typeof producer & {sweepOracleTask?:(directory:string)=>ProgramOracleTask};
  assert.equal(typeof api.sweepOracleTask,'function','the generated JVM control must join the producer population');
  const task=api.sweepOracleTask!(root);
  const plain=spawnSync(process.execPath,[join(REPOSITORY,'tooling/sweep/sweep.mjs')],{env:fixtureEnvironment(t),encoding:'utf8'});
  assert.equal(plain.status,0,plain.stderr);
  assert.equal(task.subject,'gate/jvm-sweep');assert.equal(task.mode,'calls');assert.equal(task.program,false);
  assert.equal(readFileSync(task.entry,'utf8'),plain.stdout);
  assert.equal(JSON.parse(readFileSync(task.project,'utf8')).extends,join(REPOSITORY,'tsconfig.fixtures.json'));
  assert.equal(readFileSync(join(task.project,'../package.json'),'utf8'),readFileSync(join(REPOSITORY,'package.json'),'utf8'));
  assert.ok(task.observations.some(row=>row.kind==='file'&&row.path===join(REPOSITORY,'tooling/sweep/sweep.mjs')));
});
