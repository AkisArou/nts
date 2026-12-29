import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdirSync,mkdtempSync,readFileSync,readdirSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname,join} from 'node:path';
import {test,type TestContext} from 'node:test';
import {fileURLToPath} from 'node:url';
import {OracleFilesystem} from '../differential/oracle-filesystem.ts';
import {nodeExecutableIdentity,type NodeResolutionSession} from '../differential/oracle-runtime.ts';
import {removeOracleSnapshot} from '../differential/oracle-snapshot.ts';
import {openKeptAnswers,runFolder,type AnswerRun} from './kept-answers.ts';
import {oracleResultHash,type TypeScriptOracleResult} from './typescript-oracle-results.ts';

const CASE='tests/case.ts',SOURCE='source',HASH=oracleResultHash(SOURCE);
const owner={pid:1,birth:'1'};
const session:NodeResolutionSession={version:1,directory:'/first',token:'first',nodeVersion:'26.13.0',nodeSha256:'b'.repeat(64),
  executable:nodeExecutableIdentity(process.pid),holder:owner,owner,options:{flags:[],nodeOptions:''},conditions:{esm:[],cjs:[]},helperSha256:'c'.repeat(64)};

/** One machine: runs beside each other, each with a checkout and a generated project of its own. */
function machine(t:TestContext){
  const root=mkdtempSync(join(tmpdir(),'nts-kept-answers-'));t.after(()=>removeOracleSnapshot(root));
  const store=join(root,'kept');
  const place=(name:string,changed:Partial<AnswerRun>={}):AnswerRun=>{
    const run=join(root,'runs',name),repository=join(root,'checkouts',name),inputs=join(run,'tmp/inputs'),project=join(inputs,oracleResultHash(CASE));
    for(const folder of [project,join(repository,'tests')])mkdirSync(folder,{recursive:true});
    writeFileSync(join(repository,CASE),SOURCE);writeFileSync(join(repository,'harness.ts'),'harness');
    // The generated project names its own checkout, so no two runs hold the same bytes.
    writeFileSync(join(project,'tsconfig.json'),repository);
    return {identity:'a'.repeat(64),session:{...session,directory:run,token:name},run,repository,inputs,...changed};
  };
  const measured=(at:AnswerRun):TypeScriptOracleResult=>{
    const files=new OracleFilesystem(),project=join(at.inputs,oracleResultHash(CASE));
    files.readFile(join(at.repository,CASE));files.readFile(join(at.repository,'harness.ts'));
    files.readFile(join(project,'tsconfig.json'));files.realpath(join(project,'tsconfig.json'));
    for(let folder=project;folder.startsWith(root);folder=dirname(folder))files.fileExists(join(folder,'package.json'));
    return {version:1,path:CASE,sourceSha256:HASH,verdict:{ok:true},printed:{stdout:'19\n',stderr:''},observations:files.captured()};
  };
  const first=place('first'),kept=openKeptAnswers(store,first);
  assert.equal(kept.take(CASE,HASH),undefined,'nothing is kept before the first run');
  kept.keep(measured(first));kept.save();
  return {root,store,file:kept.file,place,measured,take:(at:AnswerRun,hash=HASH)=>openKeptAnswers(store,at).take(CASE,hash)};
}

test('an unchanged case takes its answer in the same run folder, and in another run of another checkout',t=>{
  const m=machine(t);
  for(const name of ['first','second']){
    const at=m.place(name),answer=m.take(at);
    assert.deepEqual([answer?.verdict,answer?.printed],[{ok:true},{stdout:'19\n',stderr:''}],name);
    const paths=answer!.observations.map(({path})=>path);
    assert.ok(paths.includes(join(at.repository,'harness.ts'))&&paths.includes(join(at.run,'package.json')),name+' replays its own folders');
    assert.ok(!paths.some(path=>path.startsWith(join(at.inputs,oracleResultHash(CASE)))),'no fact is about a generated project');
  }
});

test('an edited source is measured again',t=>{
  const m=machine(t);
  assert.equal(m.take(m.place('second'),oracleResultHash('edited')),undefined);
});

const elsewhere:[string,Partial<AnswerRun>][]=[
  ['another node version',{session:{...session,nodeVersion:'26.14.0'}}],
  ['another build of the same node version',{session:{...session,nodeSha256:'d'.repeat(64)}}],
  ['other node options',{session:{...session,options:{flags:['--expose-gc'],nodeOptions:''}}}],
  ['an edited harness, oracle or toolchain',{identity:'e'.repeat(64)}],
];
for(const [name,changed] of elsewhere)test(name+' measures again, and leaves the first conditions their answers',t=>{
  const m=machine(t),other=m.place('second',changed),kept=openKeptAnswers(m.store,other);
  assert.equal(kept.take(CASE,HASH),undefined);
  kept.keep(m.measured(other));kept.save();
  assert.ok(m.take(other));assert.ok(m.take(m.place('first')));
  assert.equal(readdirSync(m.store).length,2);
});

test('projects at another depth of the machine measure again',t=>{
  const m=machine(t),second=m.place('second');
  assert.equal(m.take({...second,run:join(second.run,'tmp')}),undefined);
});

test('a command that owns a temporary of its own still names its run by the run folder',()=>{
  const temporary={path:'/runs/first/tmp',parent:'/runs/first',dev:1,ino:1,uid:1};
  assert.equal(runFolder(temporary),'/runs/first');
  assert.equal(runFolder({...temporary,path:'/runs/first/tmp/conformance262/7/tmp',enclosing:temporary}),'/runs/first');
});

test('a changed host fact measures again: a file edited, a failed lookup answered',t=>{
  const m=machine(t);
  const edited=m.place('second');writeFileSync(join(edited.repository,'harness.ts'),'edited');
  assert.equal(m.take(edited),undefined);
  const answered=m.place('third');writeFileSync(join(answered.run,'package.json'),'{}');
  assert.equal(m.take(answered),undefined);
  assert.ok(m.take(m.place('fourth')),'a run without the change still takes the answer');
});

test('a truncated or edited answer file measures again, wherever the damage is',t=>{
  const m=machine(t),whole=readFileSync(m.file,'utf8'),lines=whole.split('\n').filter(Boolean),at=m.place('second');
  assert.ok(lines.length>3);
  for(let length=0;length<whole.length-1;length+=97){
    writeFileSync(m.file,whole.slice(0,length));
    assert.equal(m.take(at),undefined,`${length} of ${whole.length} bytes`);
  }
  for(const index of lines.keys()){
    writeFileSync(m.file,lines.filter((_,line)=>line!==index).join('\n'));
    assert.equal(m.take(at),undefined,`without line ${index}`);
  }
  writeFileSync(m.file,whole.replace('19\\n','20\\n'));
  assert.equal(m.take(at),undefined,'an answer edited by hand');
  const kept=openKeptAnswers(m.store,at);kept.keep(m.measured(at));kept.save();
  assert.ok(m.take(at),'measuring again repairs the file');
});

test('an answer node did not give is not kept',t=>{
  const m=machine(t),at=m.place('second');
  assert.throws(()=>openKeptAnswers(m.store,at).keep({...m.measured(at),verdict:{ok:false,why:'stopped'}}),/unmeasured/);
});

for(const [name,args,env] of [
  ['a gate step',['--suite','typescript'],{NTS_GATE_STEP:'typescript-c'}],
  ['test262',[],{}],
] as const)test(name+' refuses kept answers',()=>{
  const {NTS_GATE_STEP:_,...base}=process.env;
  const ran=spawnSync(process.execPath,[fileURLToPath(new URL('conformance262.ts',import.meta.url)),'--kept-answers',...args],
    {env:{...base,...env,NTS_BIN:process.execPath},encoding:'utf8'});
  assert.notEqual(ran.status,0);
  assert.match(ran.stdout+ran.stderr,/--kept-answers checks a change on the TypeScript suite/);
});
