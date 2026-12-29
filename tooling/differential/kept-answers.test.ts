import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdirSync,mkdtempSync,readFileSync,readdirSync,symlinkSync,unlinkSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname,join} from 'node:path';
import {test,type TestContext} from 'node:test';
import {OracleFilesystem} from './oracle-filesystem.ts';
import {nodeExecutableIdentity,type NodeResolutionSession} from './oracle-runtime.ts';
import {removeOracleSnapshot} from './oracle-snapshot.ts';
import {openKeptAnswers,runFolder,type AnswerRun} from './kept-answers.ts';

const CASE='tests/case.ts',ASKED='question',ANSWER={verdict:'ok',printed:'19\n'};
const owner={pid:1,birth:'1'};
const session:NodeResolutionSession={version:1,directory:'/first',token:'first',nodeVersion:'26.13.0',nodeSha256:'b'.repeat(64),
  executable:nodeExecutableIdentity(process.pid),holder:owner,owner,options:{flags:[],nodeOptions:''},conditions:{esm:[],cjs:[]},helperSha256:'c'.repeat(64)};

/** One machine: runs beside each other, each with a checkout, a linked package and a generated project of its own. */
function machine(t:TestContext){
  const root=mkdtempSync(join(tmpdir(),'nts-kept-answers-'));t.after(()=>removeOracleSnapshot(root));
  const store=join(root,'kept');
  const place=(name:string,changed:Partial<AnswerRun>={},depth='checkouts'):AnswerRun=>{
    const run=join(root,'runs',name),repository=join(root,depth,name);
    for(const folder of [join(run,'tmp/project'),join(repository,'tests'),join(repository,'node_modules'),join(repository,'packages/one'),join(repository,'packages/two')])mkdirSync(folder,{recursive:true});
    writeFileSync(join(repository,CASE),'source');writeFileSync(join(repository,'module.ts'),'imported');writeFileSync(join(repository,'data.bin'),Buffer.from([0,255,10]));
    for(const one of ['one','two'])writeFileSync(join(repository,'packages',one,'index.js'),one);
    symlinkSync('../packages/one',join(repository,'node_modules/linked'));
    // The generated project names its own checkout, so no two runs hold the same bytes.
    writeFileSync(join(run,'tmp/project/tsconfig.json'),JSON.stringify({extends:join(repository,'tsconfig.json')}));
    return {identity:'a'.repeat(64),session:{...session,directory:run,token:name},run,repository,...changed};
  };
  const read=(at:AnswerRun)=>{
    const files=new OracleFilesystem(),project=join(at.run,'tmp/project');
    for(const file of [CASE,'module.ts','data.bin','node_modules/linked/index.js'])files.readBytes(join(at.repository,file));
    files.readlink(join(at.repository,'node_modules/linked'));files.realpath(join(at.repository,'node_modules/linked/index.js'));
    files.readFile(join(project,'tsconfig.json'));files.realpath(project);
    for(const from of [project,dirname(join(at.repository,CASE))])
      for(let folder=from;;folder=dirname(folder)){files.fileExists(join(folder,'package.json'));if(folder===dirname(folder))break;}
    return files.captured();
  };
  const first=place('first'),kept=openKeptAnswers<typeof ANSWER>(store,first);
  assert.equal(kept.take(CASE,ASKED),undefined,'nothing is kept before the first run');
  assert.equal(kept.keep(CASE,ASKED,ANSWER,read(first)),true);kept.save();
  return {root,store,file:kept.file,place,read,take:(at:AnswerRun,asked=ASKED)=>openKeptAnswers<typeof ANSWER>(store,at).take(CASE,asked)};
}

test('an unchanged case takes its answer in the same run, in another checkout, and in one deeper in the machine',t=>{
  const m=machine(t);
  for(const at of [m.place('first'+'-again'),m.place('second'),m.place('third',{},'other/disk/checkouts')]){
    const kept=m.take(at);
    assert.deepEqual(kept?.answer,ANSWER,at.repository);
    const facts=new Map(kept!.observations.map(row=>[row.kind+' '+row.path,row.value]));
    const config=join(at.run,'tmp/project/tsconfig.json');
    assert.equal(facts.get('file '+config),createHash('sha256').update(readFileSync(config)).digest('hex'),'a file of the run is replayed as this run has it');
    assert.ok(facts.has('file '+join(at.repository,'module.ts')),'the checkout\'s own files are replayed');
    assert.equal(facts.get('fileExists '+join(dirname(at.repository),'package.json')),false,'and every folder above it');
  }
});

test('another question is asked of node',t=>{
  const m=machine(t);
  assert.equal(m.take(m.place('second'),'another'),undefined);
});

const elsewhere:[string,Partial<AnswerRun>][]=[
  ['another node version',{session:{...session,nodeVersion:'26.14.0'}}],
  ['another build of the same node version',{session:{...session,nodeSha256:'d'.repeat(64)}}],
  ['other node options',{session:{...session,options:{flags:['--expose-gc'],nodeOptions:''}}}],
  ['an edited harness, oracle or toolchain',{identity:'e'.repeat(64)}],
];
for(const [name,changed] of elsewhere)test(name+' measures again, and leaves the first conditions their answers',t=>{
  const m=machine(t),other=m.place('second',changed),kept=openKeptAnswers<typeof ANSWER>(m.store,other);
  assert.equal(kept.take(CASE,ASKED),undefined);
  kept.keep(CASE,ASKED,ANSWER,m.read(other));kept.save();
  assert.ok(m.take(other));assert.ok(m.take(m.place('third')));
  assert.equal(readdirSync(m.store).length,2);
});

test('a command that owns a temporary of its own still names its run by the run folder',()=>{
  const temporary={path:'/runs/first/tmp',parent:'/runs/first',dev:1,ino:1,uid:1};
  assert.equal(runFolder(temporary),'/runs/first');
  assert.equal(runFolder({...temporary,path:'/runs/first/tmp/conformance262/7/tmp',enclosing:temporary}),'/runs/first');
});

const changes:[string,(at:AnswerRun)=>void][]=[
  ['the source edited',at=>writeFileSync(join(at.repository,CASE),'edited')],
  ['an imported module edited',at=>writeFileSync(join(at.repository,'module.ts'),'edited')],
  ['a linked package\'s bytes edited',at=>writeFileSync(join(at.repository,'packages/one/index.js'),'edited')],
  ['a node_modules link pointed at another package',at=>{const link=join(at.repository,'node_modules/linked');unlinkSync(link);symlinkSync('../packages/two',link);}],
  ['the generated project written otherwise',at=>writeFileSync(join(at.run,'tmp/project/tsconfig.json'),JSON.stringify({extends:join(at.repository,'other.json')}))],
  ['a failed lookup answered in the run',at=>writeFileSync(join(at.run,'package.json'),'{}')],
  ['a failed lookup answered above the checkout',at=>writeFileSync(join(dirname(dirname(at.repository)),'package.json'),'{}')],
];
for(const [name,change] of changes)test('a changed host fact measures again: '+name,t=>{
  const m=machine(t),at=m.place('second',{},'deep/er/checkouts');
  assert.ok(m.take(at),'before the change');
  change(at);
  assert.equal(m.take(at),undefined);
  if(!name.includes('above'))assert.ok(m.take(m.place('third')),'a run without the change still takes the answer');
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
  const kept=openKeptAnswers<typeof ANSWER>(m.store,at);kept.keep(CASE,ASKED,ANSWER,m.read(at));kept.save();
  assert.ok(m.take(at),'measuring again repairs the file');
});

test('an answer that names the folder it ran in is not kept',t=>{
  const m=machine(t),at=m.place('second'),kept=openKeptAnswers<typeof ANSWER>(m.store,at);
  assert.equal(kept.keep('tests/names-itself.ts',ASKED,{...ANSWER,printed:join(at.repository,CASE)},m.read(at)),false);
  assert.equal(kept.has('tests/names-itself.ts'),false);
});
