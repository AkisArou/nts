import {gitArguments} from "../gate/git-arguments/main.ts";
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {fixtureEnvironment} from "../gate/test-environment.ts";
// Saved observations exercise the actual consumer's selection and comparison
// without recompiling the sample or changing a checked-in case or record.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync,mkdirSync,mkdtempSync,readFileSync,writeFileSync,chmodSync,rmSync } from 'node:fs';
import { join,resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { harnessHashOf,populationOf } from './project.ts';
import { selectTypescript,typescriptOracleIdentity } from './suites/typescript.ts';
import { serializeTypeScriptRecord,TYPESCRIPT_OBSERVATIONS_VERSION,type TypeScriptObservation } from './typescript-record.ts';
import { OUTPUT_PREFIX_VERSION } from '../conformance/output-prefix.ts';
import { CENSUS_INCOMPLETE_STATUS,CENSUS_VERDICT_POLICY } from './recorded-run.ts';
import { serializeTest262Record } from './test262-record.ts';
import { provenanceOf } from '../conformance/pin.ts';
import {removeOracleSnapshot} from '../differential/oracle-snapshot.ts';
import { ownMemoryEnv } from '../gate/test-memory.ts';
import { completedStep, readStepInstrument } from '../gate/step-result.ts';
import { censusFailureIdentity } from '../full-check/measure.ts';
import {search} from '../full-check/culprit.ts';
import {fileInput} from '../gate/reader-inputs/main.ts';
import {censusCpuTimeout} from './attempt262.ts';

import {setupOracleTestEnvironment} from '../differential/oracle-test-fixture.ts';
import {oracleWorkspaceEnvironment,oracleWorkspaceFixture} from '../differential/oracle-workspace-fixture.ts';

await setupOracleTestEnvironment();

test('sampled record comparisons distinguish omitted, pending and compared cases',async t=>{
  const repository=fileURLToPath(new URL('../../',import.meta.url)),binary=resolve(repository,process.env.NTS_BIN??'target/release/nts');
  assert.ok(existsSync(binary),'compiler missing: '+binary);
  const scratch=mkdtempSync(join(tmpdir(),'nts-sampled-records-'));t.after(()=>removeOracleSnapshot(scratch));
  const fixture=join(scratch,'fixture'),census=join(fixture,'tooling/census');mkdirSync(fixture);
  const {cache}=oracleWorkspaceFixture(t,fixture,{mode:'private',coldInstall:true});
  const environment=(overrides:NodeJS.ProcessEnv)=>oracleWorkspaceEnvironment(t,cache,fixtureEnvironment(t,overrides));
  mkdirSync(join(fixture,'tests/typescript/private'),{recursive:true});
  for(const value of [1,2])writeFileSync(join(fixture,'tests/typescript/private',value+'.ts'),`assert.sameValue(${value},${value});\n`);
  copyModuleClosure(['tooling/census/conformance262.ts','tooling/census/step262.ts'],fixture,{dataNamespaces:{'tests/typescript':'sampling CLI fixture'}});
  const git=(args:string[])=>{const result=spawnSync('git',gitArguments(args),{env:fixtureEnvironment(t),cwd:fixture,encoding:'utf8'});assert.equal(result.status,0,result.stderr);return result.stdout.trim();};
  git(['init','--quiet']);git(['add','tests']);git(['-c','user.name=Fixture','-c','user.email=fixture@invalid','-c','commit.gpgsign=false','-c','core.hooksPath=/dev/null','commit','--quiet','-m','Private sample']);
  const selected=selectTypescript(fixture,'tests/typescript'),sampled=populationOf(selected,{sample:1});
  assert.equal(selected.length,2,'the declared corpus is supplied by this fixture, without production cases');
  assert.ok('population' in sampled);const target=sampled.population[0]!.path;
  const other=selected.find(row=>row.path!==target)!.path;
  const pass:TypeScriptObservation={kind:'pass'},fingerprint=createHash('sha256').update(readFileSync(binary)).digest('hex').slice(0,16);
  const metadata={version:3 as const,backend:'c' as const,commit:provenanceOf(binary)?.sha??git(['rev-parse','HEAD']),compiler:fingerprint,harness:harnessHashOf('ts'),under:'tests/typescript'};
  const record=join(scratch,'record.tsv'),rows=join(scratch,'rows.jsonl'),report=join(scratch,'report.json');
  const run=(mode:'--recorded'|'--check',cases:Map<string,TypeScriptObservation>,observed?:object)=>{
    rmSync(report,{force:true});
    writeFileSync(record,serializeTypeScriptRecord({metadata,cases}));
    writeFileSync(rows,JSON.stringify({fingerprint,under:metadata.under,harness:metadata.harness,output_prefix:OUTPUT_PREFIX_VERSION,verdict_policy:CENSUS_VERDICT_POLICY,
      observations:TYPESCRIPT_OBSERVATIONS_VERSION,oracleIdentity:typescriptOracleIdentity()})+'\n'+(observed?JSON.stringify({path:target,...observed})+'\n':''));
    const result=spawnSync(process.execPath,['tooling/census/conformance262.ts','--suite','typescript',mode,record,'--sample','1','--jobs','1','--rows',rows,'--resume','--json',report],
      {cwd:fixture,encoding:'utf8',maxBuffer:16*1024*1024,env:ownMemoryEnv(join(scratch,'memory'),environment({NTS_BIN:binary,NTS_CENSUS_DIR:join(scratch,'run'),NTS_GATE_STEP:'sampling-fixture'}))});
    return {...result,json:existsSync(report)?JSON.parse(readFileSync(report,'utf8')):undefined};
  };
  await t.test('a recorded case outside the sample is not run or missing',()=>{
    const result=run('--recorded',new Map([[target,pass],[other,pass]]),{bucket:'strict-pass'});
    assert.equal(result.status,0,result.stdout+result.stderr);
    assert.match(result.stdout,/^  reconciled$/m,'a complete recorded run still reconciles');
    assert.equal(result.json.population,1);assert.deepEqual(Object.keys(result.json.observations),[target]);
    assert.equal(result.json.comparison.MISSING?.length??0,0);assert.equal(result.json.attempted,1);
  });
  await t.test('a selected case with no row is pending and is not measured',()=>{
    const result=run('--check',new Map([[other,pass]]));
    assert.equal(result.status,0,result.stdout+result.stderr);
    assert.equal(result.json.attempted,0);assert.deepEqual(result.json.observations,{});
    assert.equal(result.json.comparison.pending.length,1);assert.ok(result.json.comparison.pending[0].includes(target));
  });
  await t.test('a selected recorded case is still compared',()=>{
    const result=run('--recorded',new Map([[target,pass],[other,pass]]),{bucket:'threw',thrown:'Test262Error',runtimeFailure:{exit:1,signal:null,output:'uncaught Test262Error: wrong'}});
    assert.equal(result.status,1,result.stdout+result.stderr);
    assert.ok(result.json,result.stdout+result.stderr);
    assert.equal(result.json.comparison.REGRESSED.length,1);assert.ok(result.json.comparison.REGRESSED[0].startsWith(target+':'));
  });
  await t.test('TypeScript timeout identities keep different cases and phases out of the same search',control=>{
    const instrument=join(scratch,'typescript-timeout.instrument.json');
    const under='tests/typescript';
    const first=under+'/absent-routes-controls/chains-optional-function-argument-control.ts';
    const second=under+'/nullish-routes-controls/chains-array-index-null-control.ts';
    for(const path of [first,second]){
      const source=join(fixture,path);
      mkdirSync(resolve(source,'..'),{recursive:true});
      writeFileSync(source,'assert.sameValue(1,1);\n');
    }
    git(['add','tests']);
    const recorded=serializeTypeScriptRecord({metadata:{...metadata,under,backend:'llvm'},cases:new Map([[first,pass],[second,pass]])});
    const step='typescript-llvm';
    const invoke=(path:string,phase:'emit'|'execution',detail:string)=>{
      writeFileSync(record,recorded);
      const bound=censusCpuTimeout(phase,detail);
      const other=path===first?second:first;
      writeFileSync(rows,[
        {fingerprint,under,harness:metadata.harness,output_prefix:OUTPUT_PREFIX_VERSION,verdict_policy:CENSUS_VERDICT_POLICY,
          observations:TYPESCRIPT_OBSERVATIONS_VERSION,oracleIdentity:typescriptOracleIdentity()},
        {path,...bound},{path:other,bucket:'strict-pass'},
      ].map(value=>JSON.stringify(value)).join('\n')+'\n');
      rmSync(report,{force:true});
      rmSync(instrument,{force:true});
      const result=spawnSync(process.execPath,['tooling/census/conformance262.ts','--suite','typescript','--backend','llvm',
        '--under',under,'--recorded',record,'--jobs','1','--rows',rows,'--resume','--json',report],
      {cwd:fixture,encoding:'utf8',maxBuffer:16*1024*1024,env:ownMemoryEnv(join(scratch,'memory'),
        environment({NTS_BIN:binary,NTS_CENSUS_DIR:join(scratch,'typescript-timeout-run'),NTS_GATE_STEP:step,
          NTS_GATE_STEP_ATTEMPT:'typescript-timeout',NTS_GATE_STEP_RESULT:instrument}))});
      assert.equal(result.status,2,result.stdout+result.stderr);
      assert.ok(result.stdout.includes(`INSTRUMENT FAILURE: ${path}: unmeasured case: timeout (${bound.why})`),result.stdout);
      assert.ok(result.stdout.includes(`TIMEOUT DIAGNOSTIC: ${path}: ${detail}`),result.stdout);
      assert.equal(readFileSync(record,'utf8'),recorded);
      assert.equal(existsSync(report),false);
      assert.equal(readStepInstrument(instrument,step,'typescript-timeout')?.verdict,'FAIL');
      control.diagnostic(`TIMEOUT DIAGNOSTIC: ${path}: ${detail}`);
      const identity=censusFailureIdentity(result.stdout);
      assert.ok(identity,result.stdout);
      return identity;
    };
    const original=invoke(first,'emit','systemd-run used its 600 s CPU bound: process 789539 own CPU reached 614.930 s');
    const repeated=invoke(first,'emit','systemd-run used its 600 s CPU bound: process 912347 own CPU reached 603.710 s');
    const different=invoke(second,'execution','fixture-program used its 30 s CPU bound: process 1839121 own CPU reached 35.000 s');
    const candidates=Array.from({length:16},(_,i)=>`c${i}`.padEnd(40,'f'));
    const tip=candidates.at(-1)!;
    const runSearch=(later:string[],interveningGreen:boolean)=>{
      let extended=false;
      const result=search({good:'0'.repeat(40),candidates:candidates.slice(0,8),steps:[step],failures:{[step]:original},pending:[],reverted:new Map()},
        (base,reverts,steps)=>{
          const index=candidates.indexOf(base);
          const origin=index>=2&&(!interveningGreen||index<8)&&!reverts.includes(candidates[2]!);
          const newFailure=interveningGreen&&index>=9&&!reverts.includes(candidates[9]!);
          const failed=origin||newFailure;
          return {base,reverts,steps,verdict:failed?'red':'green',failed:failed?[step]:[],
            failures:failed?{[step]:index>=8?later:original}:undefined,run:`typescript-probe-${base}`};
        },{commit:()=>tip,reaches:()=>true,reach:(_good,commits)=>commits.map(()=>null),range:()=>{
          extended=true;
          return {candidates,reverted:new Map()};
        }});
      return {extended,result};
    };
    const changed=runSearch(different,true),same=runSearch(repeated,false);
    control.diagnostic(JSON.stringify({original,repeated,different,changed:changed.result.kind,extended:changed.extended,same:same.result.kind,sameExtended:same.extended}));
    assert.equal(changed.extended,false);
    assert.equal(changed.result.kind,'held');
    assert.equal(same.extended,true);
    assert.equal(same.result.kind,'culprit');
    assert.deepEqual(original,[JSON.stringify(['typescript-unmeasured',first,'emit',600])]);
    assert.deepEqual(repeated,original);
    assert.deepEqual(different,[JSON.stringify(['typescript-unmeasured',second,'execution',30])]);
  });
  await t.test('test262 recorded mode does not call its sampled-out row missing',()=>{
    // This private suite has no excluded includes or evidence overrides.
    // Replace the staged fixture's ledgers.
    for(const [name,value] of [['test262-exclusions.json',{exclusions:[]}],['test262-evidence-overrides.json',{overrides:[]}]] as const){
      rmSync(join(census,name));writeFileSync(join(census,name),JSON.stringify(value)+'\n');
    }
    const suite=join(fixture,'third_party/test262/test/language');mkdirSync(suite,{recursive:true});
    const paths=['test/language/a.js','test/language/b.js'];
    for(const path of paths)writeFileSync(join(fixture,'third_party/test262',path),'assert.sameValue(1,1);\n');
    const protocol=join(scratch,'select.cjs');writeFileSync(protocol,'#!/usr/bin/env node\n'+paths.map((path,index)=>'console.log('+JSON.stringify(JSON.stringify({path,schedule:'planned',variant_id:path+'#strict',strict_prefix:'',includes:[],features:[],flags:[],source_hash:String(index),body_hash:String(index),function_token:false}))+');').join('\n')+'\n');chmodSync(protocol,0o755);
    const record=join(scratch,'js.tsv');writeFileSync(record,paths.map(path=>path+'\tpass\t').join('\n')+'\n');
    rmSync(report,{force:true});
    writeFileSync(rows,JSON.stringify({fingerprint,under:'test/language',harness:harnessHashOf('js'),output_prefix:OUTPUT_PREFIX_VERSION,verdict_policy:CENSUS_VERDICT_POLICY})+'\n'+JSON.stringify({path:paths[0],bucket:'strict-pass'})+'\n');
    const result=spawnSync(process.execPath,['tooling/census/conformance262.ts','--recorded',record,'--sample','1','--jobs','1','--rows',rows,'--resume','--json',report],
      {cwd:fixture,encoding:'utf8',maxBuffer:16*1024*1024,env:ownMemoryEnv(join(scratch,'memory'),environment({NTS_BIN:binary,NTS_TEST262_PROTOCOL:protocol,NTS_CENSUS_DIR:join(scratch,'js-run'),NTS_GATE_STEP:'sampling-fixture'}))});
    assert.equal(result.status,0,result.stdout+result.stderr);
    assert.match(result.stdout,/^  reconciled$/m,'a complete recorded run still reconciles');
    const json=JSON.parse(readFileSync(report,'utf8'));assert.equal(json.population,1);assert.deepEqual(json.comparison.MISSING,[]);
  });

  await t.test('the real census hands completed regressions and timeout evidence to the step owner',async t=>{
    const failed='test/staging/sm/Array/sort_native_string_nan.js';
    const held='test/staging/sm/String/string-upper-lower-mapping.js';
    const annexHeld='test/annexB/language/statements/for-in/const-initializer.js';
    const suite=join(fixture,'third_party/test262'),records=join(fixture,'results/test262/llvm');
    const cRecords=join(fixture,'results/test262/c');
    const directories=[
      ['language','test/language',['test/language/a.js']],
      ['builtins','test/built-ins',['test/built-ins/a.js']],
      ['annexb','test/annexB',[annexHeld]],
      ['staging','test/staging',[failed,held]],
      ['harness','test/harness',['test/harness/a.js']],
    ] as const;
    mkdirSync(join(suite,'.git'),{recursive:true});
    mkdirSync(records,{recursive:true});
    mkdirSync(cRecords,{recursive:true});
    const population:Record<string,string[]>=Object.create(null);
    for(const [slice,under,paths] of directories){
      population[under]=paths.map(path=>{
        const source=join(suite,path);
        mkdirSync(resolve(source,'..'),{recursive:true});
        writeFileSync(source,'assert.sameValue(1,1);\n');
        return JSON.stringify({path,schedule:'planned',variant_id:path+'#strict',strict_prefix:'',includes:[],
          features:[],flags:[],source_hash:path,body_hash:path,function_token:false});
      });
      const writer={under,compiler:fingerprint,backend:'llvm',harness:harnessHashOf('js'),machine:'fixture',jobs:1,commit:null};
      const passes=paths.map(path=>({path,outcome:'pass' as const,detail:''}));
      writeFileSync(join(records,slice+'.tsv'),serializeTest262Record(writer,passes));
      writeFileSync(join(cRecords,slice+'.tsv'),serializeTest262Record({...writer,backend:'c'},passes.filter(row=>row.path!==held)));
    }
    const protocol=join(scratch,'staging.cjs');
    writeFileSync(protocol,'#!/usr/bin/env node\nfor(const row of '+JSON.stringify(population)+'[process.argv[4]]??[])console.log(row);\n');
    chmodSync(protocol,0o755);
    // The consumer gets case observations in the same format as the worker.
    // Supply the stopped case deterministically without making the fixture
    // wait for the real inactivity guard.
    const sample=join(scratch,'timeout-sample'),auditSample=join(scratch,'audit-sample'),lostWorker=join(scratch,'lost-worker');
    // The #1502 reproduction's stop: the oracle preparation inside the pool
    // refused before any worker delivered a row.
    const setupStop=join(scratch,'setup-stop');
    const holdReason='emit stopped making progress';
    const managerReason='systemd user bus unreachable during test/harness resident-slice self-checks';
    writeFileSync(join(census,'worker-pool.ts'),`
import {existsSync,readFileSync} from "node:fs";
import {censusCpuTimeout} from "./attempt262.ts";
export async function runMemoryWorkers({paths,onRow}){
  const sample=${JSON.stringify(sample)},held=${JSON.stringify(held)},failed=${JSON.stringify(failed)},reason=${JSON.stringify(holdReason)};
  const backend=process.argv.includes("--backend")?process.argv[process.argv.indexOf("--backend")+1]:"c";
  const loss=${JSON.stringify(lostWorker)};
  if(existsSync(${JSON.stringify(setupStop)}))throw Error(readFileSync(${JSON.stringify(setupStop)},"utf8"));
  for(const path of paths){
    if(path===held&&existsSync(loss))throw Error("worker 1 lost "+path+"; controller exited 1; no OOM kill recorded");
    if(path===held && existsSync(sample))onRow({path,...censusCpuTimeout("emit",readFileSync(sample,"utf8"))});
    else if((path===held&&(!existsSync(${JSON.stringify(auditSample)})||readFileSync(${JSON.stringify(auditSample)},"utf8")==="held"))||(path===${JSON.stringify(annexHeld)}&&backend==="c"))onRow({path,bucket:"infrastructure-error",why:reason,hold:{kind:"hung",reason}});
    else if(path===failed&&!existsSync(${JSON.stringify(auditSample)})&&(!existsSync(loss)||readFileSync(loss,"utf8")==="regression"))onRow({path,bucket:"threw",thrown:"Test262Error",message:"uncaught Test262Error: wrong"});
    else onRow({path,bucket:"strict-pass"});
  }
}
`);
    const attemptSource=join(census,'attempt262.ts');
    const sabotageSample=join(scratch,'sabotage-sample');
    const originalAttempt=readFileSync(attemptSource,'utf8');
    const selfCheck=originalAttempt.match(/export async function selfChecks\(scratch, tools(?:, cannotMeasure)?\) \{/)?.[0];
    const attemptEntry='export async function attempt(...args:Parameters<typeof attemptWithCosts>) {';
    assert.ok(selfCheck&&originalAttempt.includes(attemptEntry));
    writeFileSync(attemptSource,'import {UserBusUnreachableError} from "../differential/command-entry/host-state.ts";\n'+
      originalAttempt.replace(selfCheck,`${selfCheck}
  if(process.argv.includes("llvm")&&process.argv.includes("test/harness"))throw new UserBusUnreachableError("tooling-setup",${JSON.stringify(managerReason)});
  const marker=${JSON.stringify(sabotageSample)};
  const sabotage=existsSync(marker)?JSON.parse(readFileSync(marker,"utf8")):undefined;
  const ordinaryRun=process.argv.includes("c")||!process.argv.includes("test/staging");
  if(existsSync(${JSON.stringify(auditSample)})||(sabotage?!process.argv.includes("test/"+sabotage.slice):ordinaryRun))
    return {control:"strict-pass",sabotage:"threw Test262Error",refused:"unsupported/lowering",async:"strict-pass"};
`).replace(attemptEntry,`${attemptEntry}
  if(existsSync(${JSON.stringify(sabotageSample)})){
    if(args[1].includes('assert.sameValue(1 + 1, 2, "control")'))return {bucket:"strict-pass"};
    if(args[1].includes('assert.sameValue(1 + 1, 3, "sabotage")'))return JSON.parse(readFileSync(${JSON.stringify(sabotageSample)},"utf8"));
    throw Error("the fixture expected a terminal self-check outcome");
  }
`));
    const record=join(records,'staging.tsv'),instrument=join(scratch,'staging.instrument.json');
    writeFileSync(rows,JSON.stringify({fingerprint,under:'test/staging',harness:harnessHashOf('js'),output_prefix:OUTPUT_PREFIX_VERSION})+
      '\n'+JSON.stringify({path:held,bucket:'timeout',why:'emit stopped by SIGTERM'})+
      '\n'+JSON.stringify({path:failed,bucket:'threw',thrown:'Test262Error',message:'uncaught Test262Error: wrong'})+'\n');
    const step='test262-census-llvm',attempt='staging-control';
    const invoke=(entry:string,args:string[],binaryPath=binary)=>spawnSync(process.execPath,[join('tooling/census',entry),...args],
      {cwd:fixture,encoding:'utf8',maxBuffer:16*1024*1024,env:ownMemoryEnv(join(scratch,'memory'),environment({
        NTS_BIN:binaryPath,NTS_TEST262_PROTOCOL:protocol,NTS_CENSUS_DIR:join(scratch,'staging-run'),
        NTS_GATE_STEP:step,NTS_GATE_STEP_ATTEMPT:attempt,NTS_GATE_STEP_RESULT:instrument,
      }))});
    const staging=['--backend','llvm','--under','test/staging','--recorded',record,'--jobs','1'];
    const result=invoke('conformance262.ts',[...staging,'--rows',rows,'--resume','--json',report]);
    assert.equal(result.status,1,result.stdout+result.stderr);
    assert.match(result.stderr,/resume discarded: .*census verdict policy missing; measuring 1 legacy timeout row\(s\) again/);
    assert.match(result.stderr,/resumed: 1 row\(s\) kept/);
    assert.match(result.stderr,/census start: test\/staging; 1 case\(s\)/);
    assert.ok(result.stderr.includes(held));
    t.diagnostic('checkpoint migration discarded 1 raw timeout row and reused 1 completed regression');
    assert.doesNotMatch(readFileSync(rows,'utf8'),/emit stopped by SIGTERM/);
    const json=JSON.parse(readFileSync(report,'utf8'));
    assert.deepEqual(json.comparison.REGRESSED,[failed+': pass -> fail (threw Test262Error)']);
    assert.deepEqual(censusFailureIdentity(result.stdout),[JSON.stringify(['REGRESSED',json.comparison.REGRESSED[0]])]);
    assert.deepEqual(json.holds,[{path:held,kind:'hung',reason:holdReason}]);

    const args=['--check','llvm','1'];
    const owner=invoke('step262.ts',args);
    const receipt=readStepInstrument(instrument,step,attempt);
    assert.equal(owner.status,1,owner.stdout+owner.stderr);
    assert.equal(completedStep(owner.status,null,owner.stdout,receipt).verdict,'FAIL');
    assert.equal(receipt?.kind,'completed-regression');
    assert.equal(receipt?.completedFailures,1);
    assert.ok(receipt?.reason.includes(held+': '+holdReason));
    assert.ok(receipt?.reason.includes(managerReason));
    assert.deepEqual(censusFailureIdentity(owner.stdout),censusFailureIdentity(result.stdout));

    const cli=join(census,'conformance262.ts'),original=readFileSync(cli,'utf8');
    const publication='if(stepEvidenceFile)durableRecord(stepEvidenceFile,evidence);';
    assert.ok(original.includes(publication));
    try{
      writeFileSync(cli,original.replace(publication,'// Fixture suppresses the private handoff.'));
      rmSync(instrument,{force:true});
      const missing=invoke('step262.ts',args);
      const frame=readStepInstrument(instrument,step,attempt);
      assert.equal(missing.status,2,missing.stdout+missing.stderr);
      assert.equal(completedStep(missing.status,null,missing.stdout,frame).verdict,'INSTRUMENT');
      assert.equal(frame?.kind,'tooling-setup');
      assert.match(frame?.reason??'',/did not publish observations/);
      assert.equal(frame?.completedFailures,undefined);
      assert.ok(missing.stdout.includes(failed+': pass -> fail'), 'the comparator still observed the regression');
    }finally{
      writeFileSync(cli,original);
    }

    await t.test('the recorded C rest step keeps the Annex B hold and the later staging regression',control=>{
      const gate=readFileSync(fileInput(new URL('../gate/all.sh',import.meta.url)),'utf8');
      const functions=['test262_rest_cases','test262_backend'].map(name=>{
        const definition=gate.match(new RegExp(`^${name}\\(\\) \\{\\n[\\s\\S]*?^\\}`,'m'))?.[0];
        assert.ok(definition,name);
        return definition;
      });
      const restStep='test262-rest-cases';
      rmSync(instrument,{force:true});
      const result=spawnSync('sh',['-c',['jobs=1',...functions,'test262_rest_cases'].join('\n')],
        {cwd:fixture,encoding:'utf8',maxBuffer:16*1024*1024,env:ownMemoryEnv(join(scratch,'memory'),environment({
          NTS_BIN:binary,NTS_TEST262_PROTOCOL:protocol,NTS_CENSUS_DIR:join(scratch,'c-rest-run'),
          NTS_GATE_STEP:restStep,NTS_GATE_STEP_ATTEMPT:attempt,NTS_GATE_STEP_RESULT:instrument,
        }))});
      const frame=readStepInstrument(instrument,restStep,attempt);
      assert.equal(result.status,1,result.stdout+result.stderr);
      const {verdict}=completedStep(result.status,null,result.stdout,frame);
      control.diagnostic(JSON.stringify({verdict,completedFailures:frame?.completedFailures??0,
        reachedStaging:result.stdout.includes('against results/test262/c/staging.tsv:'),reason:frame?.reason}));
      assert.equal(verdict,'FAIL',result.stdout+result.stderr);
      assert.equal(frame?.completedFailures,1);
      assert.ok(frame?.reason.includes(annexHeld+': '+holdReason));
      assert.match(result.stdout,/test\/harness on c, against/);
      assert.deepEqual(censusFailureIdentity(result.stdout),[JSON.stringify(['REGRESSED',failed+': pass -> fail (threw Test262Error)'])]);
    });

    await t.test('the test262-cases assertion sabotage returning strict-pass is a completed failure',control=>{
      const check=(observation:object)=>{
        writeFileSync(sabotageSample,JSON.stringify({slice:'language',...observation}));
        rmSync(instrument,{force:true});
        const run=invoke('step262.ts',['--recorded','c','1','language']);
        const frame=readStepInstrument(instrument,step,attempt);
        return {run,frame,verdict:completedStep(run.status,null,run.stdout,frame).verdict};
      };
      try{
        const {run,frame,verdict}=check({bucket:'strict-pass'});
        control.diagnostic(JSON.stringify({verdict,completedFailures:frame?.completedFailures??0,reason:frame?.reason}));
        assert.equal(verdict,'FAIL',run.stdout+run.stderr);
        assert.equal(run.status,1);
        assert.equal(frame?.completedFailures,1);
        assert.match(frame?.reason??'',/test\/language: self-check assertion sabotage": .*strict-pass/);

        const broken=check({bucket:'infrastructure-error',why:'compiler launch unavailable'});
        assert.equal(broken.verdict,'INSTRUMENT',broken.run.stdout+broken.run.stderr);
        assert.equal(broken.frame?.kind,'tooling-setup');
        assert.equal(broken.frame?.completedFailures,undefined);
        assert.match(broken.frame?.reason??'',/compiler launch unavailable/);
      }finally{
        rmSync(sabotageSample,{force:true});
      }
    });

    await t.test('a TS1005 checker-pin audit stays red beside the LLVM staging hold',control=>{
      const overrideFile=join(census,'test262-evidence-overrides.json');
      const originalOverride=readFileSync(overrideFile);
      const compiler=join(scratch,'changed-checker');
      const fakeVersion="frontend tsrs 1 ("+"a".repeat(40)+")\nTypeScript commit "+"b".repeat(40)+"\n";
      writeFileSync(compiler,'#!/usr/bin/env node\nconsole.log('+JSON.stringify(fakeVersion)+');\n');
      chmodSync(compiler,0o755);
      const source=fileInput(new URL('./test262-evidence-overrides.json',import.meta.url));
      const {overrides}=JSON.parse(readFileSync(source,'utf8'));
      const override=overrides.find((entry:{code:string})=>entry.code==='TS1005');
      assert.ok(override,'the fixture uses the committed TS1005 override');
      writeFileSync(overrideFile,JSON.stringify({overrides:[override]}));
      try {
        for(const arm of ['held','pass']){
          writeFileSync(auditSample,arm);
          rmSync(instrument,{force:true});
          const run=invoke('step262.ts',['--check','llvm','1','staging'],compiler);
          const frame=readStepInstrument(instrument,step,attempt);
          const verdict=completedStep(run.status,null,run.stdout,frame).verdict;
          control.diagnostic(JSON.stringify({arm,status:run.status,verdict,completedFailures:frame?.completedFailures??0,reason:frame?.reason}));
          assert.match(run.stdout,/OVERRIDE AUDIT FAILURE: TS1005.*compiler is pinned to tsrs:/);
          assert.equal(verdict,'FAIL',run.stdout+run.stderr);
          assert.equal(run.status,1);
          assert.equal(frame?.completedFailures,1);
          assert.match(frame?.reason??'',/evidence-override-audit "test\/staging TS1005"/);
          assert.equal(frame?.reason.includes(held+': '+holdReason),arm==='held');
          assert.deepEqual(censusFailureIdentity(run.stdout),[JSON.stringify(['evidence-override-audit','test/staging TS1005'])]);
        }
      }finally {
        rmSync(auditSample,{force:true});
        writeFileSync(overrideFile,originalOverride);
      }
    });

    await t.test('manual all.sh --call keeps the staging assertion failure after the Annex B hold',control=>{
      const gate=join(fixture,'tooling/gate/all.sh');
      writeFileSync(gate,readFileSync(fileInput(new URL('../gate/all.sh',import.meta.url))));
      writeFileSync(sabotageSample,JSON.stringify({slice:'staging',bucket:'strict-pass'}));
      try {
        const run=spawnSync('sh',[gate,'--call','test262-rest-cases'],{
          cwd:fixture,encoding:'utf8',env:ownMemoryEnv(join(scratch,'memory'),environment({
            NTS_BIN:binary,NTS_TEST262_PROTOCOL:protocol,NTS_CENSUS_DIR:join(scratch,'manual-rest-run'),
          })),
        });
        control.diagnostic(JSON.stringify({status:run.status,hold:run.stdout.includes(annexHeld+': '+holdReason),
          diagnosis:run.stdout.split('\n').filter(line=>line.includes('assertion sabotage'))}));
        assert.equal(run.status,1,run.stdout+run.stderr);
        assert.ok(run.stdout.includes(annexHeld+': '+holdReason));
        assert.match(run.stdout,/^  COMPLETED FAILURE: self-check "test\/staging: self-check assertion sabotage": .*strict-pass/m);
      }finally {
        rmSync(sabotageSample,{force:true});
      }
    });

    await t.test('a recorded run that stops during setup is incomplete, never reconciled',control=>{
      const reason='unknown standalone policy override: NTS_GATE_STEP';
      writeFileSync(setupStop,reason);
      try{
        rmSync(instrument,{force:true});
        const run=invoke('step262.ts',['--recorded','c','1','language']);
        const frame=readStepInstrument(instrument,step,attempt);
        const verdict=completedStep(run.status,null,run.stdout,frame).verdict;
        control.diagnostic(JSON.stringify({status:run.status,verdict,kind:frame?.kind,reason:frame?.reason}));
        assert.equal(run.status,2,run.stdout+run.stderr);
        assert.equal(verdict,'INSTRUMENT');
        assert.equal(frame?.kind,'tooling-setup');
        assert.ok(frame?.reason.includes('0 of 1 case(s) delivered: '+reason),frame?.reason);
        assert.ok(run.stdout.includes('INSTRUMENT FAILURE: census test/language, 0 of 1 case(s) delivered: '+reason),run.stdout);
        assert.doesNotMatch(run.stdout,/^  reconciled$/m,'a run that measured nothing never reconciles');
        assert.ok(run.stdout.split('\n').includes(CENSUS_INCOMPLETE_STATUS),run.stdout);
        assert.match(run.stdout,/not held to their records on c: test\/language/);
      }finally{
        rmSync(setupStop,{force:true});
      }
    });

    await t.test('the delivered staging regression survives another resident worker being lost',control=>{
      const original=readFileSync(record,'utf8');
      try{
        for(const arm of ['regression','pass']){
          writeFileSync(lostWorker,arm);
          rmSync(instrument,{force:true});
          const run=invoke('step262.ts',['--check','llvm','1','staging']);
          const frame=readStepInstrument(instrument,step,attempt);
          const verdict=completedStep(run.status,null,run.stdout,frame).verdict;
          control.diagnostic(JSON.stringify({arm,status:run.status,verdict,completedFailures:frame?.completedFailures??0,reason:frame?.reason}));
          assert.equal(verdict,arm==='regression'?'FAIL':'INSTRUMENT',run.stdout+run.stderr);
          assert.equal(frame?.completedFailures,arm==='regression'?1:undefined);
          assert.ok(frame?.reason.includes('worker 1 lost '+held+'; controller exited 1; no OOM kill recorded'));
          assert.ok(frame?.reason.includes('unmeasured case(s) without a worker row: '+held));
          assert.doesNotMatch(run.stdout,/^  reconciled$/m,'a run that lost a case never reconciles');
          if(arm==='pass')assert.ok(run.stdout.split('\n').includes(CENSUS_INCOMPLETE_STATUS),run.stdout);
          assert.deepEqual(censusFailureIdentity(run.stdout),arm==='regression'?[JSON.stringify(['REGRESSED',failed+': pass -> fail (threw Test262Error)'])]:undefined);
          assert.equal(readFileSync(record,'utf8'),original);
        }
      }finally {
        rmSync(lostWorker,{force:true});
      }
    });

    const comparison=join(scratch,'timeout.comparison.json');
    const diagnostics=[
      'systemd-run used its 600 s CPU bound: process 789539 own CPU reached 614.930 s',
      'systemd-run used its 600 s CPU bound: process 912347 own CPU reached 603.710 s',
    ];
    const identities=diagnostics.map(detail=>{
      writeFileSync(sample,detail);
      const timeout=invoke('conformance262.ts',[...staging,'--step-evidence',comparison]);
      assert.equal(timeout.status,1,timeout.stdout+timeout.stderr);
      assert.deepEqual(JSON.parse(readFileSync(comparison,'utf8')).timeouts,[
        {path:held,reason:'emit exceeded 600 CPU seconds',detail},
      ]);
      assert.ok(timeout.stdout.includes(`TIMEOUT DIAGNOSTIC: ${held}: ${detail}`));
      t.diagnostic(`TIMEOUT DIAGNOSTIC: ${held}: ${detail}`);
      return censusFailureIdentity(timeout.stdout);
    });
    assert.ok(identities[0]?.includes(JSON.stringify(['REGRESSED',held,'emit',600])));
    assert.deepEqual(identities[0],identities[1]);
  });
});

test('outcomes owns its terminal verdict and drains a self-check hold',async t=>{
  const root=mkdtempSync(join(tmpdir(),'nts-outcomes-host-hold-'));t.after(()=>removeOracleSnapshot(root));
  const fixture=join(root,'fixture');mkdirSync(fixture);
  const {cache}=oracleWorkspaceFixture(t,fixture,{mode:'private',coldInstall:true});
  const bigint='a-bigint-bitwise-not-stops-the-build-control';
  const asan='a-throw-through-a-quiet-base-keeps-its-owners-control';
  for(const [name,source,record] of [
    [bigint,fileInput(new URL('../../tests/outcomes/a-bigint-bitwise-not-stops-the-build-control/src/main.ts',import.meta.url)),
      fileInput(new URL('../../tests/outcomes/a-bigint-bitwise-not-stops-the-build-control/outcome.json',import.meta.url))],
    [asan,fileInput(new URL('../../tests/outcomes/a-throw-through-a-quiet-base-keeps-its-owners-control/src/main.ts',import.meta.url)),
      fileInput(new URL('../../tests/outcomes/a-throw-through-a-quiet-base-keeps-its-owners-control/outcome.json',import.meta.url))],
  ] as const){
    const folder=join(fixture,'tests/outcomes',name);
    mkdirSync(join(folder,'src'),{recursive:true});
    writeFileSync(join(folder,'src/main.ts'),readFileSync(source));
    writeFileSync(join(folder,'outcome.json'),readFileSync(record));
  }
  copyModuleClosure(['tooling/conformance/outcomes-check.ts','tooling/gate/command-observations-fixture.ts'],fixture,
    {dataNamespaces:{'tests/outcomes':'outcomes host-link hold fixture'}});
  const env=fixtureEnvironment(t);
  const git=spawnSync('git',gitArguments(['add','tests/outcomes']),{cwd:fixture,env,encoding:'utf8'});
  assert.equal(git.status,0,git.stderr);
  const compiler=join(root,'clang');
  writeFileSync(compiler,`#!/usr/bin/env node
const {watch}=require('node:fs');
const ordinary=process.argv.includes('self-runtime.c');
const sanitized=process.argv.includes('runtime-control.c')&&process.argv.includes('-fsanitize=address');
if(!process.argv.includes('-c')||(!ordinary&&!sanitized))
  throw Error('expected cold runtime-object compile');
watch(process.cwd(),()=>{});
console.log('cold clang -c ready');
`);
  chmodSync(compiler,0o755);
  const attemptPath=join(fixture,'tooling/census/attempt262.ts');
  const attempt=readFileSync(attemptPath,'utf8');
  const host='const result = await runCaseCommand(tools, tools.cc, args, {';
  const bound='eachProcessCpuSeconds: COMPILE_CPU_BOUND_SECONDS, maxBuffer,';
  assert.ok(attempt.includes(host)&&attempt.includes(bound));
  writeFileSync(attemptPath,`import {commandObservationFixture} from "../gate/command-observations-fixture.ts";
import {COMMAND_IDLE_GUARD_MS} from "../gate/command-liveness.ts";
`+attempt.replace(host,`const control=commandObservationFixture();
  ${host.replace('tools.cc',JSON.stringify(compiler))}`).replace(bound,`${bound}
    observations:control.observations,
    onActivity:()=>control.sample(COMMAND_IDLE_GUARD_MS),`));
  const outcomeCli=join(fixture,'tooling/conformance/outcomes-check.ts');
  const outcomeSource=readFileSync(outcomeCli,'utf8');
  const selfCheck='const broken = await selfCheck()';
  const measurement='async function measure(name) {';
  assert.ok(outcomeSource.includes(selfCheck)&&outcomeSource.includes(measurement));
  writeFileSync(outcomeCli,outcomeSource.replace(selfCheck,'const broken = await Promise.resolve(null)').replace(measurement,`${measurement}
  if(name===${JSON.stringify(bigint)}){
    const before=JSON.parse(readFileSync(join(FIXTURES,name,RECORD),"utf8"));
    if(!before.nts.includes("not=-5;"))throw Error("the control expects the recorded -5 answer");
    return completedOutcome(before.nts.replace("not=-5","not=-4"),before.node);
  }
  const out=join(SCRATCH,"cold-objects");
  mkdirSync(out,{recursive:true});
  writeFileSync(join(out,"runtime-control.c"),"int runtime_control;");
  const row=await buildAndRun({stdout:"cc program.c runtime-control.c -o program"},out,memoryOptions(name));
  return {run:"build",...row,node:null};
`));
  const step='outcomes',attemptId='outcomes-host-hold',receipt=join(root,'step.json');
  const result=spawnSync(process.execPath,[outcomeCli,bigint,asan],{
    cwd:fixture,encoding:'utf8',env:ownMemoryEnv(join(root,'memory'),oracleWorkspaceEnvironment(t,cache,fixtureEnvironment(t,{
      NTS_BIN:compiler,NTS_CENSUS_OBJECT_CACHE:join(root,'objects'),NTS_GATE_STEP:step,NTS_GATE_STEP_ATTEMPT:attemptId,NTS_GATE_STEP_RESULT:receipt,
    }))),
  });
  const frame=readStepInstrument(receipt,step,attemptId);
  const {verdict}=completedStep(result.status,result.signal,result.stdout,frame);
  t.diagnostic(JSON.stringify({verdict,completedFailures:frame?.completedFailures??0,reason:frame?.reason}));
  assert.match(result.stdout,/REGRESSED +a-bigint-bitwise-not-stops-the-build-control: .*agreed with node; now wrong-answer .*not=-4;/,result.stdout+result.stderr);
  assert.equal(verdict,'FAIL',result.stdout+result.stderr);
  assert.equal(result.status,1);
  assert.equal(frame?.completedFailures,1);
  assert.match(frame?.reason??'',/INSTRUMENT HOLD: tests\/outcomes\/a-throw-through-a-quiet-base-keeps-its-owners-control: .*clang/);
  assert.match(result.stdout,/1 REGRESSED; 1 need a person/);

  await t.test('a standalone outcomes sum self-check hold drains the registered closer',control=>{
    const closer=join(root,'closer'),scratchPath=join(root,'self-scratch');
    const buildEntry='async function runBuild(dir, options = { rc: false, address: false }) {';
    assert.ok(outcomeSource.includes(buildEntry));
    writeFileSync(outcomeCli,'import {registerCommandCloser} from "../differential/command-entry/main.ts";\n'+
      outcomeSource.replace(buildEntry,`${buildEntry}
  writeFileSync(${JSON.stringify(scratchPath)},SCRATCH);
  registerCommandCloser("outcomes hold control",{close(){writeFileSync(${JSON.stringify(closer)},"closed");}});
  if(!readFileSync(join(dir,"src/main.ts"),"utf8").includes('observe("sum", String(1 + 2))'))
    throw Error("expected the ordinary sum self-check");
  const scratch=nativeOutput(SCRATCH,dir);
  writeFileSync(join(scratch,"self-runtime.c"),"int self_runtime;");
  return buildAndRun({stdout:"cc program.c self-runtime.c -o program"},scratch,options);
`));
    const hold=spawnSync(process.execPath,[outcomeCli,bigint],{
      cwd:fixture,encoding:'utf8',env:ownMemoryEnv(join(root,'self-memory'),oracleWorkspaceEnvironment(t,cache,fixtureEnvironment(t,{
        NTS_BIN:compiler,CC:compiler,NTS_CENSUS_OBJECT_CACHE:join(root,'cold-self-objects'),
      }))),
    });
    const output=hold.stdout+hold.stderr;
    const closed=existsSync(closer),removed=!existsSync(readFileSync(scratchPath,'utf8'));
    control.diagnostic(JSON.stringify({status:hold.status,closed,removed}));
    assert.match(output,/INSTRUMENT HOLD: outcomes self-check: .*clang/);
    assert.equal(hold.status,124,output);
    assert.ok(closed&&removed,output);
  });

});
