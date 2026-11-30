import assert from 'node:assert/strict';
import {existsSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {test} from 'node:test';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {inspectHostSource,hostReadProblems,auditTestHost,recordHostDebt,userManagerDebtProblems,unitOwnershipScopeProblems,acceptedRevisionDataProblems,dependencyCacheProblems} from './test-host-audit.ts';
import {ownMemory} from './test-memory.ts';
import {testScratch} from './test-scratch.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {hostObservations} from './host-observations.ts';
import {activeCommand} from './active-process.ts';
import {commandObservationFixture} from './command-observations-fixture.ts';
import {waitFor} from './test-wait.ts';
import {installTestHost,poisonedTestEnvironment} from './test-host-bootstrap.ts';
import {cgroupReadProblems} from './cgroup-read-audit.ts';

test('cgroup reads follow fs aliases, path aliases, local walkers and generated launch code',()=>{
  const inspect=(source:string)=>inspectHostSource('tooling/new-reader.ts',source).cgroupReads;
  for(const source of [
    'import {readFileSync as read} from "node:fs"; const root="/sys/fs/cgroup";read(root+group+"/memory.current","utf8");',
    'const {readdirSync:list}=require("node:fs");function walk(dir){list(dir);}walk("/sys/fs/cgroup"+group);',
    'import fs from "node:fs/promises";const path=`/sys/fs/cgroup${group}/cgroup.procs`;await fs.readFile(path);',
    'import fs from "node:fs";const root="/sys/fs/cgroup",paths={root};fs.readFileSync(paths.root+group);',
    'import fs from "node:fs";const paths={root:"/sys/fs/cgroup"};fs.statSync(paths["root"]+group);',
    'spawn(node,["-e",`const fs=require("node:fs");fs.readFileSync("/sys/fs/cgroup/owned/memory.stat")`]);',
  ]){
    const reads=inspect(source);assert.ok(reads.length,source);
    assert.match(cgroupReadProblems(reads,[]).join('\n'),/cgroup fs read outside host-observations.ts/);
    assert.deepEqual(cgroupReadProblems(reads.map(row=>({...row,file:'tooling/gate/host-observations.ts'})),[]),[]);
  }
  assert.deepEqual(inspect('import fs from "node:fs";fs.writeFileSync("/sys/fs/cgroup/owned/memory.max","1");fs.readFileSync("./data");'),[]);
});

test('cgroup migration allowances bind exact read sites and can only shrink',()=>{
  const read={file:'tooling/gate/scopes/reader.ts',line:1,source:'fs.readFileSync(path)'},allowance={...read,count:1,issue:873};
  assert.deepEqual(cgroupReadProblems([read],[allowance],[allowance]),[]);
  assert.deepEqual(cgroupReadProblems([],[],[allowance]),[]);
  assert.match(cgroupReadProblems([read,read],[allowance],[allowance]).join('\n'),/outside host-observations/);
  assert.match(cgroupReadProblems([read],[{...allowance,source:'read(other)'}],[allowance]).join('\n'),/may only shrink/);
  assert.match(cgroupReadProblems([read],[{...allowance,count:2}],[allowance]).join('\n'),/may only shrink/);
  assert.match(cgroupReadProblems([read],[{...allowance,issue:0}]).join('\n'),/invalid cgroup read allowance/);
});

test('every tooling test dependency closure obeys module ownership',()=>{
  const result=auditTestHost(fileURLToPath(new URL('../..',import.meta.url)));
  assert.deepEqual(result.problems,[],result.problems.join('\n'));
  assert.ok(result.closures.length>200);
});

test('raw manager calls in test commands and generated payloads spend per-file debt',t=>{
  const root=testScratch(t,'manager-launch-audit');
  for(const directory of ['tooling','compiler','runtime'])mkdirSync(join(root,directory));
  const file='tooling/example.test.ts',path=join(root,file),kind='user-manager';
  const source=`import * as child from 'node:child_process';
const command='/usr/bin/systemd-run', run=child.spawnSync;
run(command,['--user','true']);
child.execSync('command systemctl --user show');
child.spawn(process.execPath,['-e',\`require('node:child_process').execFileSync('busctl',['--user','list']);\`]);
child.spawn('bash',['-c','exec /usr/bin/systemctl --user list-units']);
console.error('systemd-run --user is command data here');
const example = "spawn('systemctl',['--user','show'])";
import {userManager} from './gate/user-manager.ts';
userManager('systemctl',['show'],{phase:'tooling-setup'});
`;
  writeFileSync(path,source);
  const result=auditTestHost(root,{});
  const reads=result.reads.filter(row=>row.kind===kind);
  assert.equal(reads.length,4,JSON.stringify(reads));
  assert.equal(reads.filter(row=>row.generated).length,2);
  assert.equal(result.problems.filter(problem=>problem.includes('user-manager read outside its owner')).length,4);
  const ceiling={[file]:{[kind]:reads.length}};
  assert.deepEqual(hostReadProblems(reads,ceiling),[]);
  assert.match(hostReadProblems([...reads,reads[0]!],ceiling).join('\n'),/user-manager read outside its owner/);
  const record=join(root,'debt.json');
  recordHostDebt(record,reads.slice(1),ceiling);
  const reduced=JSON.parse(readFileSync(record,'utf8'));
  assert.deepEqual(reduced,{[file]:{[kind]:3}});
  assert.throws(()=>recordHostDebt(record,reads,reduced),/user-manager read outside its owner/);
  assert.deepEqual(userManagerDebtProblems(reduced,ceiling),[]);
  assert.match(userManagerDebtProblems(ceiling,reduced).join('\n'),/user-manager spawn debt may only shrink/);
});

test('the host audit requires flock launches to use the shared lock owner',t=>{
  const root=testScratch(t,'flock-launch-audit');
  for(const directory of ['tooling','tooling/differential','compiler','runtime'])mkdirSync(join(root,directory));
  // These rows are input to the synthetic tree audit. No fixture launches them.
  const source=[
    "import {spawnSync as run} from 'node:child_process';",
    "import * as child from 'node:child_process';",
    "run('flock', ['-n', '8']);",
    "const launch=child.spawn, tool='/usr/bin/flock';",
    "launch(tool, ['-n', '8']);",
    "child.execSync('flock -n 8');",
    "console.error('flock');",
    "child.spawn(process.execPath, ['-e', \"require('node:child_process').execFileSync('flock',['-n','8']);\"]);",
    "infrastructureProbe({command:tool,args:['-n','8']});",
  ].join('\n');
  const file='tooling/example.ts';
  writeFileSync(join(root,file),source);
  writeFileSync(join(root,'tooling/differential/file-lock.ts'),source);
  assert.deepEqual(auditTestHost(root,{}).problems.filter(problem=>problem.includes('raw flock launch')).sort(), [3,5,6,8,9]
    .map(line=>`${file}:${line}: raw flock launch outside tooling/differential/file-lock.ts`));
});

test('a tooling test must pass a private dependency cache environment explicitly',()=>{
  const inspect=(accessor:string,source:string)=>{
    const problems:string[]=[];
    inspectHostSource('tooling/gate/cache.test.ts',
      `import {${accessor} as cache} from '../inputs/dependency-inputs.ts';const lookup=cache;${source}`,
      undefined,(_file,_source,facts)=>problems.push(...dependencyCacheProblems(facts)));
    return problems;
  };
  for(const [accessor,paths] of [['dependencyCache','scratch'],['installationCatalogPath','scratch, tree'],['installationIdentityPath','scratch, tree']] as const){
    for(const env of ['', ', undefined', ', process.env', ', {}', ', {PATH: "/bin"}', ', null'])
      assert.match(inspect(accessor,`lookup(${paths}${env});`).join('\n'),new RegExp(`${accessor} requires a privateDependencyCache environment`));
    assert.match(inspect(accessor,`const env={};durableRecord(lookup(${paths}, env),{});`).join('\n'),/requires a privateDependencyCache environment/);
    assert.deepEqual(inspect(accessor,`lookup(${paths}, installation.env);`),[]);
  }
});

test('accepted revision data cannot escape its captured-revision reader',()=>{
  const inspect=(tail:string)=>{
    const problems:string[]=[];
    inspectHostSource('tooling/gate/reader.ts',`import {acceptedRevisionData as data} from './accepted-revision-data.ts';
import {acceptedRevision as revision,type AcceptedRevision} from './accepted-revision-data.ts';
const input=data(new URL('../../docs/records/',import.meta.url));${tail}`,
      undefined,(_file,_source,facts)=>problems.push(...acceptedRevisionDataProblems(facts)));
    return problems;
  };
  for(const source of ['revision(repo).show(input);','const alias=input;const blobs=revision(repo);blobs.grep(alias,"pattern");',
    'function read(blobs:AcceptedRevision){blobs.show(input);}'])assert.deepEqual(inspect(source),[],source);
  for(const source of ['fileURLToPath(input);','new URL(input);','readFileSync(input);','consume(input);','export {input};',
    'const bad={input};','function f(){return input;}','lookalike(repo).show(input);','revision(repo,main).show(input);'])
    assert.match(inspect(source).join('\n'),/acceptedRevisionData may only be consumed/,source);
  const problems:string[]=[];
  inspectHostSource('tooling/gate/reader.ts',"import {acceptedRevisionData} from './lookalike.ts';acceptedRevisionData(new URL('./working/',import.meta.url));",
    undefined,(_file,_source,facts)=>problems.push(...acceptedRevisionDataProblems(facts)));
  assert.match(problems.join('\n'),/must come from tooling\/gate\/accepted-revision-data.ts/);
});

test('the unit population filter belongs only to private controls',()=>{
  const inspect=(file:string,source:string)=>{
    const problems:string[]=[];
    inspectHostSource(file,source,undefined,(_file,_source,facts)=>problems.push(...unitOwnershipScopeProblems(facts)));
    return problems;
  };
  for(const imported of ['assertNoUnitUsers','assertNoUnitUsers as observe']){
    const name=imported.endsWith('observe')?'observe':'assertNoUnitUsers';
    const source='import {'+imported+'} from "./disk-reclamation.ts"; '+name+'(roots,owned);';
    assert.match(inspect('tooling/gate/production.ts',source).join('\n'),/must inspect every non-inactive unit/);
    assert.deepEqual(inspect('tooling/gate/production.test.ts',source),[]);
    assert.deepEqual(inspect('tooling/gate/production.ts',source.replace('(roots,owned)','(roots)')),[]);
  }
});

test('a dependency calling statfs directly fails, including aliases and generated children',()=>{
  for(const source of [
    'import {statfsSync as capacity} from "node:fs"; capacity(".");',
    'const {statfsSync:capacity}=require("node:fs"); capacity(".");',
    'import * as fs from "node:fs"; const capacity=fs.statfsSync; capacity(".");',
    'spawn(node,["-e",`const fs=require("node:fs");fs.statfsSync(".")`]);',
  ]){
    const {reads}=inspectHostSource('tooling/new-dependency.ts',source);
    assert.ok(reads.some(read=>read.kind==='disk'),source);
    assert.ok(hostReadProblems(reads,{}).some(problem=>problem.includes('disk read outside its owner')),source);
  }
});

test('shell command reads follow quotes, substitutions and heredoc expansion',()=>{
  const cases:[string,boolean][]=[
    ['echo "claim-record: no free number below 10000"',false],
    ["printf '%s\\n' free",false],
    ['free -b',true],
    ['"free" -b',true],
    ['echo "$(free -b)"',true],
    ["echo '$(free -b)'",false],
    ['echo "`free -b`"',true],
    ["echo '`free -b`'",false],
    ["cat <<'EOF'\n$(free -b)\n`free -b`\nEOF\n",false],
    ['cat <<EOF\n$(free -b)\nEOF\n',true],
    ['cat <<EOF\nfree is prose here\nEOF\n',false],
    ['echo "\\$(free)"',false],
    ['cat <<EOF\n\\$(free)\nEOF\n',false],
    ['echo "$((free))"',false],
    ['((free))',false],
    ['echo "$((1+$(free)))"',true],
  ];
  for(const [source,expected] of cases){
    const reads=inspectHostSource('tooling/shell-fixture.sh',source).reads.filter(read=>read.kind==='kernel');
    assert.equal(reads.length>0,expected,source+'\n'+JSON.stringify(reads));
    if(expected)assert.ok(hostReadProblems(reads,{}).some(problem=>problem.includes('kernel read outside its owner')));
  }
});

test('an inner environment missing disk observations fails before reading the real disk',t=>{
  const root=testScratch(t,'host-audit-disk'),owned=ownMemory(root),env=fixtureEnvironment(t,owned);
  const file=owned.NTS_HOST_OBSERVATIONS,value=JSON.parse(readFileSync(file,'utf8'));
  delete value.disk;writeFileSync(file,JSON.stringify(value));
  assert.throws(()=>hostObservations(env),/disk.freeBytes/);
  delete env.NTS_HOST_OBSERVATIONS;
  assert.throws(()=>hostObservations(env),/fixture host observation capability missing/);
});

test('a restored ambient environment copy is forbidden even inside a generated shim',()=>{
  for(const source of ['const child={...process.env};','const ambient=process.env; Object.assign({},ambient);',
    'spawn(node,[],{env:process.env});','writeFileSync(shim,`spawn(node,[],{env:{...process.env}})`);']){
    const {reads}=inspectHostSource('tooling/new-fixture.ts',source);
    assert.ok(hostReadProblems(reads,{}).some(problem=>problem.includes('forbidden environment')),source);
  }
  assert.deepEqual(inspectHostSource('tooling/fixture.ts','const child=fixtureEnvironment(t,{OWNED:"value"});').reads,[]);
});

test('moving child readiness later breaks a scheduling assertion but passes the explicit barrier',async t=>{
  for(const delay of [1,9_000_000]){
    const root=testScratch(t,'host-audit-readiness'),boot=join(root,'boot'),ready=join(root,'ready'),release=join(root,'release');
    const control=commandObservationFixture();
    const source=`import {watch,existsSync,writeFileSync} from 'node:fs';
const [boot,ready,release]=process.argv.slice(1);
await new Promise(resolve=>{const watcher=watch(process.cwd(),()=>{if(existsSync(release)){watcher.close();resolve();}});writeFileSync(boot,'watch installed');});
writeFileSync(ready,'ready');process.stdout.write('ready');`;
    const running=activeCommand(process.execPath,['--input-type=module','-e',source,boot,ready,release],{cwd:root,env:fixtureEnvironment(t),observations:control.observations,idleMs:100});
    await control.attached;
    await waitFor('the delayed child to install its release barrier',()=>existsSync(boot));
    control.sample(delay,{busy:true});
    assert.throws(()=>assert.ok(existsSync(ready),'child has not declared readiness'),/has not declared readiness/);
    writeFileSync(release,'parent grants readiness');
    await waitFor('the delayed child readiness event',()=>existsSync(ready));
    const result=await running;
    assert.equal(result.status,0,result.out);assert.equal(result.hung,undefined);assert.equal(result.stdout,'ready');
  }
});

test('Rust fixtures cannot construct a second partial host packet',()=>{
  const read=inspectHostSource('tooling/cli/tests/new.rs','command.env("NTS_MEMINFO", "/owned/file");').reads;
  assert.match(hostReadProblems(read,{})[0]!,/forbidden fixture-constructor/);
});

test('poisoned launcher state is removed before strict worker grants are installed',()=>{
  const environment=poisonedTestEnvironment();
  for(const name of ['NODE_OPTIONS','NODE_PATH','NTS_UNDECLARED_TEST_ENVIRONMENT'])assert.equal(environment[name],undefined,name);
  assert.notEqual(environment.HOME,'/unowned/test-home');
  assert.equal(hostObservations(environment).disk('/missing').freeBytes,2**40);
});

test('worker setup deletes native reservation variables instead of stringifying undefined',()=>{
  const names=['NTS_MEMORY_PRIORITY','NTS_MEMORY_RESERVATION'] as const;
  const saved=Object.fromEntries(names.map(name=>[name,process.env[name]]));
  try{
    process.env.NTS_MEMORY_PRIORITY='agent';
    process.env.NTS_MEMORY_RESERVATION='00000000-0000-4000-8000-000000000000';
    installTestHost();
    for(const name of names)assert.equal(Object.hasOwn(process.env,name),false,name);
  }finally{
    for(const name of names){if(saved[name]===undefined)delete process.env[name];else process.env[name]=saved[name];}
  }
});

test('the tool records falls, permits improvements, and refuses a new or raised count',t=>{
  const root=testScratch(t,'host-audit-record'),file=join(root,'debt.json');
  const reads=inspectHostSource('tooling/dependency.ts','import {statfsSync} from "node:fs"; statfsSync(".");').reads;
  const debt={'tooling/dependency.ts':{disk:2}};
  writeFileSync(file,JSON.stringify(debt));
  assert.deepEqual(hostReadProblems(reads,debt),[]);
  recordHostDebt(file,reads,debt);
  const improved=JSON.parse(readFileSync(file,'utf8'));
  assert.deepEqual(improved,{'tooling/dependency.ts':{disk:1}});
  assert.throws(()=>recordHostDebt(file,[...reads,...reads],improved),/disk read outside its owner/);
  assert.throws(()=>recordHostDebt(file,reads,{}),/disk read outside its owner/);
  assert.deepEqual(JSON.parse(readFileSync(file,'utf8')),improved);
});
