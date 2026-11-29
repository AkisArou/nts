import {gateFixtureMemory,writeGateFixtureScript} from '../gate/fixed-members-fixture.ts';
// The tooling producer proof executes from its own staged, committed source.
// Rust tests consume a parent seal and never stage or install dependencies.
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {fixtureInput,fileInput} from '../gate/reader-inputs/main.ts';
import {testEnvironment} from '../gate/test-environment.ts';
import {spawnTestUnit,testUserManager} from '../gate/test-unit.ts';
import assert from 'node:assert/strict';
import {execFileSync,spawnSync} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {existsSync,mkdirSync,readdirSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {dirname,join,resolve} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {gateEnvironment} from '../gate/canonical-environment.ts';
import {hostEnvironment} from '../gate/host-environment.ts';
import {removable,finishRunTemporary} from '../gate/run-temporary.ts';
import {newTestScratch} from '../gate/test-scratch.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {declareOwnMembers,fixedMembersUnitCommand} from '../gate/test-cgroup-members.ts';
import {spawnTest} from '../gate/test-wait.ts';
import {assertOracleProducerSource,oracleWorkspaceFixture} from './oracle-workspace-fixture.ts';
import {captureDependencies,type DependencyCapability} from './oracle-dependencies.ts';
import {fixtureDependencyCache,installationCatalogTrust} from '../inputs/dependency-inputs.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {assertSealedOracleRun,dependencySealReady} from './oracle-seal/main.ts';
import {closeOracleExecution,finishOracleSnapshot,oracleExecution,oracleLoaderReady,prepareOracle} from './oracle-emit.ts';

async function checkedNodeParity(directory:string){
  const app=join(directory,'app'),out=join(directory,'prepared');
  mkdirSync(app,{recursive:true});
  const entry=join(app,'main.mts'),preload=join(app,'preload.mts');
  writeFileSync(join(app,'package.json'),'{"type":"module"}');
  writeFileSync(join(app,'tsconfig.json'),JSON.stringify({
    compilerOptions:{strict:true,target:'ES2026',module:'NodeNext',moduleResolution:'NodeNext',lib:['ES2026'],types:[],sourceMap:true,
      allowImportingTsExtensions:true,rewriteRelativeImportExtensions:true},
    files:['main.mts','value.cts','preload.mts','node.d.ts'],
  }));
  writeFileSync(join(app,'node.d.ts'),`declare module 'node:fs' { export function readFileSync(fd:number,encoding:string):string; }
declare const console:{log(...values:unknown[]):void;error(...values:unknown[]):void};
declare const process:{exitCode:number};
`);
  writeFileSync(preload,'declare global { var fromPreload:number; } globalThis.fromPreload=17; export {};\n');
  writeFileSync(join(app,'value.cts'),'export const value:number=19;\n');
  writeFileSync(entry,`import {readFileSync} from 'node:fs';
import {value} from './value.cts';
await Promise.resolve();
console.log(globalThis.fromPreload,value,readFileSync(0,'utf8'));
console.error('error-output');
process.exitCode=7;
`);
  const prepared=await prepareOracle({entry,directory:out,preloads:[preload]});
  const state=oracleExecution(prepared);
  try{
    const stored=JSON.parse(readFileSync(prepared.manifest,'utf8'));
    const executable=(file:string)=>join(dirname(prepared.manifest),stored.sources[file]);
    const run=(args:string[],extra:NodeJS.ProcessEnv={})=>spawnSync(process.execPath,args,{
      cwd:app,env:{...testEnvironment(),...extra},encoding:'utf8',input:'stdin payload',
    });
    const stock=run(['--enable-source-maps','--import',pathToFileURL(executable(preload)).href,executable(entry)]);
    const governed=run([...state.args,'--import',pathToFileURL(preload).href,entry],state.env);
    assert.equal(stock.status,7,stock.stderr);
    assert.equal(stock.stdout,'17 19 stdin payload\n');assert.equal(stock.stderr,'error-output\n');
    assert.equal(governed.status,stock.status,governed.stderr);
    assert.equal(governed.stdout,stock.stdout);assert.equal(governed.stderr,stock.stderr);
    assert.deepEqual(oracleLoaderReady(state),{ready:true});
    assert.deepEqual(finishOracleSnapshot(prepared),{ready:true});
  }finally{closeOracleExecution(state);}
}

const GATE_LIST=fileInput(new URL('../gate/all.sh',import.meta.url));
const GATE_RUN=new URL('../gate/run.mjs',import.meta.url);
const source=resolve(fileURLToPath(new URL('../..',import.meta.url)));
const mode=process.argv[2];
if(mode==='--consume'){
  assertSealedOracleRun(process.env);
  const cap=JSON.parse(process.env.NTS_ORACLE_DEPENDENCIES!);
  const ready=dependencySealReady(cap);assert.ok(ready);
  await checkedNodeParity(join(cap.directory,'node-parity'));
  console.log(JSON.stringify({consumed:true,ready,parity:true}));
}else if(mode==='--owned-producer'){
  const own=process.argv[3];assert.ok(own);
  assertOracleProducerSource(source,own);
  const cache=fixtureDependencyCache(source);
  const run=join(own,'run'),home=join(own,'home');mkdirSync(home);
  const memory=gateFixtureMemory(join(own,'memory'),source),low=ownMemory(join(own,'pressure'),{availableKiB:0,totalKiB:2**20}).NTS_HOST_OBSERVATIONS;
  declareOwnMembers(memory,[process.pid]);
  const base={...hostEnvironment(process.env),HOME:home};
  const accounting=gateEnvironment(base,{run:join(own,'accounting'),standalone:true,oracleRoot:source,owned:{...memory,...cache.owned}});
  const cap:DependencyCapability=JSON.parse(accounting.env.NTS_ORACLE_DEPENDENCIES!);
  assert.equal(cap.source,source);assert.equal(process.cwd(),source);
  const ledger=join(cap.directory,'oracle-dependency-calls.jsonl'),counts:number[]=[];
  const count=()=>{counts.push(readFileSync(ledger,'utf8').trim().split('\n').length);};
  let accountingClosed=false;
  // A run image reads the shared store and publishes no tree receipt or lock inode.
  const listing=(directory:string)=>existsSync(join(cache.path,directory))?readdirSync(join(cache.path,directory)).sort():[];
  const receipts=()=>({trees:listing('trees'),locks:listing('locks').filter(name=>!/^(?:tree|identity)-[0-3][0-9a-f]\.lock$/.test(name))});
  const receiptsBefore=receipts();
  try{
    const first=await captureDependencies(cap,undefined,accounting.env);count();
    assert.deepEqual(receipts(),receiptsBefore,'a cold run image added a receipt to its dependency namespace');
    assert.equal(await captureDependencies(cap,undefined,accounting.env),first);count();
    await assert.rejects(captureDependencies({...cap,helperSha256:'0'.repeat(64)},undefined,accounting.env),/provisioner source mismatch/);count();
    assert.deepEqual(counts,[1,2,2]);
    const acquisitions=readFileSync(ledger,'utf8').trim().split('\n').map(line=>JSON.parse(line) as {mode:string;wallMs:number;sealed?:boolean;helperProcess?:boolean});
    assert.deepEqual(acquisitions.map(row=>row.mode),['cold','hit']);
    const cold=acquisitions[0],image=JSON.parse(readFileSync(first,'utf8'));assert.ok(cold);assert.ok(cold.wallMs>0);assert.ok(image.cost.peakBytes>0);
    const semantic=join(dirname(first),'semantic.json'),tree=join(dirname(first),'tree');
    const readyBytes=readFileSync(first),semanticBytes=readFileSync(semantic);
    assert.ok(existsSync(join(tree,'node_modules')));
    const close=finishRunTemporary(accounting.temporary,accounting.env.HOME!,false,{host:accounting.observations});
    accountingClosed=true;
    assert.equal(close.state,'retained after red',JSON.stringify(close));
    assert.equal(close.oracle_images?.length,1,JSON.stringify(close));
    const dropped=close.oracle_images?.[0];assert.ok(dropped);
    assert.equal(dropped.path,tree);assert.equal(dropped.state,'dropped',JSON.stringify(close));assert.ok(dropped.bytes!==null&&dropped.bytes>0);
    assert.equal(existsSync(tree),false);assert.deepEqual(readFileSync(first),readyBytes);assert.deepEqual(readFileSync(semantic),semanticBytes);
    console.log(JSON.stringify({producerSource:source,counts,modes:acquisitions.map(row=>row.mode),registeredImageDropped:true}));
  }finally{if(!accountingClosed)finishRunTemporary(accounting.temporary,accounting.env.HOME!,false,{host:accounting.observations});}
  const fake=join(own,'nts');writeFileSync(fake,'#!/bin/sh\nexit 0\n',{mode:0o755});
  const names=execFileSync('sh',[fileURLToPath(GATE_LIST),'--list'],{env:testEnvironment(),encoding:'utf8'}).trim();
  const quote=(value:string)=>"'"+value.replaceAll("'","'\\''")+"'";
  writeGateFixtureScript(join(source,'tooling/gate/all.sh'),`#!/bin/sh
set -eu
if [ "$1" = --list ]; then
cat <<'NTS_STEPS'
${names}
NTS_STEPS
elif [ "$2" = tests ]; then
  export NTS_HOST_OBSERVATIONS=${quote(low)}
  unset NTS_GATE_TOKEN_HELD
  exec node ${quote(fileURLToPath(import.meta.url))} --consume
else exit 1
fi
`);
  const unit='nts-oracle-reservation-'+randomUUID()+'.scope';
  try{
    // run.mjs owns the cold preparation in its reservation, before this step
    // sees the intentionally empty host. The step consumes that exact seal.
    const planned=gateEnvironment(base,{run,standalone:true,oracleRoot:source,owned:{NTS_GATE_RUN_DIR:run,NTS_GATE_STEPS:'tests',...memory,...cache.owned,NTS_BIN:fake,NTS_SUITE_BIN:fake,NTS_CHECKERS:'1'}});
    const result=spawnTestUnit(['--scope','--unit='+unit,'--collect','--quiet','prlimit','--core=0',...fixedMembersUnitCommand([process.execPath,fileURLToPath(GATE_RUN)])],{cwd:source,env:planned.env,maxBuffer:16*2**20},'owned producer preparation before a zero-memory consuming test');
    const stepLog=join(run,'tests.log');
    const log=existsSync(stepLog)?readFileSync(stepLog,'utf8'):'';
    assert.equal(result.status,0,result.stdout+result.stderr+log);
    assert.equal(result.signal,null,result.stdout+result.stderr);
    const summary=JSON.parse(readFileSync(join(run,'summary.json'),'utf8'));
    const step=summary.steps.find((row:{name:string})=>row.name==='tests');assert.ok(step,result.stdout+result.stderr);
    assert.equal(step.verdict,'PASS',log);assert.equal(step.exit,0,log);
    assert.match(log,/"consumed":true/);assert.match(log,/"parity":true/);assert.doesNotMatch(log,/memory: .*(waits for|can never fit)/);
    const acquisitions=readFileSync(join(run,'oracle-dependency-calls.jsonl'),'utf8').trim().split('\n').map(line=>JSON.parse(line) as {mode:string;wallMs:number;peakBytes:number;sealed?:boolean;helperProcess?:boolean});
    assert.equal(acquisitions.filter(row=>row.mode==='cold').length,1);
    assert.ok(acquisitions.some(row=>row.mode==='hit'&&row.sealed===true&&row.helperProcess===false));
    console.log(JSON.stringify({step:step.verdict,zeroMemoryConsumed:true,producerSource:source,counts}));
  }finally{testUserManager('systemctl',['stop',unit],{env:testEnvironment()});}
}else{
  assert.equal(mode,undefined,'only the owned producer fixture command is supported');
  const own=newTestScratch('oracle-reservation'),tree=join(own,'tree'),cleanup:(()=>void)[]=[];
  try{
    mkdirSync(tree);
    const common=execFileSync('git',gitArguments(['rev-parse','--path-format=absolute','--git-common-dir']),{cwd:source,env:testEnvironment(),encoding:'utf8'}).trim();
    const trust=installationCatalogTrust(dirname(common),source);assert.ok(trust);
    copyModuleClosure([fixtureInput(new URL('./oracle-reservation-fixture.ts',import.meta.url),{dataNamespaces:{}})],tree,{sourceRoot:source,dependencyCatalog:trust});
    oracleWorkspaceFixture({after:fn=>cleanup.push(fn)},tree,{source,mode:'private',coldInstall:true});
    writeFileSync(join(tree,'.tool-versions'),`nodejs ${process.versions.node}\n`);
    const result=spawnTest(process.execPath,[join(tree,'tooling/differential/oracle-reservation-fixture.ts'),'--owned-producer',own],{cwd:tree,env:testEnvironment(),encoding:'utf8',maxBuffer:16*2**20},'producer fixture executes its installer from staged Git source');
    process.stdout.write(result.stdout);process.stderr.write(result.stderr);assert.equal(result.status,0,result.stdout+result.stderr);
  }finally{for(const close of cleanup.reverse())close();removable(own);rmSync(own,{recursive:true,force:true});}
}
