import assert from 'node:assert/strict';
import {mkdirSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {test} from 'node:test';
import {createOutcomesFamily} from '../conformance/outcomes-record-family.ts';
import {completedOutcome,outcomeInventory,outcomeRecord} from '../conformance/outcomes-verdict.ts';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import {recordPending as fullCheckRecordPending} from '../full-check/service.ts';
import {ACCEPTED_BASE} from '../gate/accepted-revision-data.ts';
import {observeFilesystem} from '../full-check/filesystem-observations-fixture.ts';
import {bindOracleSeal,closeOracleEntry,oracleEntryInputs,oracleEntryStorage,reuseOracleEntry} from '../gate/canonical-environment.ts';
import type {Context,GateEnvironment} from '../gate/environment-types.ts';
import {assertCacheTemporaryHandoff} from '../gate/host-environment.ts';
import type {InputSnapshot} from '../gate/module-closure.ts';
import {fixtureStagingSnapshot} from '../gate/module-closure-fixture.ts';
import {rejectLiveTestEffects,suppliedHost} from '../gate/reject-live-test-effects.ts';
import type {RunTemporary} from '../gate/run-temporary.ts';
import type {CandidateCommand} from '../landing/candidate-environment.ts';
import {serializeDelta} from './delta.ts';
import {createRecorder,type RecordStorage} from './recorder-core.ts';

const NAME='a-comparison-of-letters',FIXTURE='tests/outcomes/'+NAME,RECORD=FIXTURE+'/outcome.json';
const FAMILY='tooling/conformance/outcomes-record-family.ts';
const EXTRA_FAMILY='tooling/records/planted-record-family.ts';

function observedGraph(extraExecutable:string[]=[]):InputSnapshot{
  const moduleFiles=['tooling/records/record-pending.ts',FAMILY,...extraExecutable];
  const stagingFiles=[...moduleFiles,'tsconfig.base.json','tooling/conformance/tsconfig.json',
    'tooling/conformance/checking-record-family.ts','runtime/node/input.ts','runtime/web-platform/input.ts','tests/compile-time/input.ts'];
  const files=[...stagingFiles,'runtime/node/inspection.ts','tests/programs/inspection.ts','benchmarks/cases/inspection.ts'];
  return {files,moduleFiles,stagingFiles,ownedFiles:files,hostFiles:moduleFiles,placingFiles:moduleFiles,
    directories:[],optionalFiles:[],memberships:[],observations:[],projectMatches:[]};
}

function assertPrivateModules(source:ReadonlyMap<string,string>,staged:ReadonlyMap<string,string>,areas:readonly string[],placed:readonly string[]):void{
  const allowed=new Set(placed);
  for(const [path,bytes] of staged){
    if(!areas.some(area=>path.startsWith(area+'/')))continue;
    assert.ok(allowed.has(path),'private namespace contains an undeclared file: '+path);
    assert.equal(bytes,source.get(path),'immutable fixture module bytes changed: '+path);
  }
}

function assertOutcomeFamily(modules:readonly string[]):void{
  assert.deepEqual(modules.filter(file=>file.endsWith('-record-family.ts')).sort(),[FAMILY],'the outcome command executes only its own family');
}

function stage(){
  const graph=observedGraph(),placed=fixtureStagingSnapshot(graph);
  const source=new Map(graph.files.map(path=>[path,'observed source bytes of '+path]));
  const staged=new Map(placed.files.map(path=>[path,source.get(path)!]));
  return {graph,placed,source,staged};
}

test('records fixture stages only its declared private populations',t=>{
  rejectLiveTestEffects(t);
  const {graph,placed,source,staged}=stage();
  const contents=(area:string)=>[...staged.keys()].filter(path=>path.startsWith(area+'/'));
  for(const name of ['tsconfig.base.json','tooling/conformance/tsconfig.json']){
    assert.equal(staged.get(name),source.get(name),'the fixture uses unchanged project options');
  }
  for(const path of placed.files.filter(path=>path.endsWith('-record-family.ts'))){
    assert.equal(staged.get(path),source.get(path),'checking-only family input retains its source bytes');
  }
  for(const area of ['tests/typescript','tests/outcomes','tests/programs','benchmarks/cases']){
    assert.deepEqual(contents(area),[],'the outcome fixture stages no production '+area);
  }
  staged.set(FIXTURE+'/tsconfig.json','fixture config');
  staged.set(FIXTURE+'/src/main.ts','fixture source');
  assert.deepEqual([...new Set(contents('tests/outcomes').map(path=>path.split('/')[2]))],[NAME]);
  assert.equal(staged.has(RECORD),false,'the fixture owns a pending case');
  assertPrivateModules(source,staged,['runtime/node','runtime/web-platform','tests/compile-time'],placed.files);
  assertOutcomeFamily(graph.moduleFiles);
});

test('a runtime file outside the project placement list cannot enter the private population',t=>{
  rejectLiveTestEffects(t);
  const {placed,source,staged}=stage();
  assertPrivateModules(source,staged,['runtime/node'],placed.files);
  staged.set('runtime/node/unclaimed-case.ts','unclaimed');
  assert.throws(()=>assertPrivateModules(source,staged,['runtime/node'],placed.files),/private namespace contains an undeclared file: runtime\/node\/unclaimed-case.ts/);
});

test('an executable edge to another family fails the isolated command assertion',t=>{
  rejectLiveTestEffects(t);
  assertOutcomeFamily(observedGraph().moduleFiles);
  assert.throws(()=>assertOutcomeFamily(observedGraph([EXTRA_FAMILY]).moduleFiles),/the outcome command executes only its own family/);
});

function registered(path:string):RunTemporary{
  return {path,parent:dirname(path),dev:1,ino:2,uid:3};
}
function plan(home:string,temporary:RunTemporary,capability:unknown,owned:Record<string,string>={}):GateEnvironment{
  const raw=JSON.stringify(capability),values={...owned,NTS_ORACLE_DEPENDENCIES:raw};
  const report={version:1 as const,canonical:true,ambient:{},host:values,dropped:[],experiments:[]};
  const context:Context={report,owned:values,temporary};
  return {env:{HOME:home,TMPDIR:temporary.path,...values,[ENVIRONMENT_CONTEXT]:JSON.stringify(context)},report,temporary,observations:suppliedHost({})};
}

function seal(planned:GateEnvironment,capability:unknown):GateEnvironment{
  return bindOracleSeal(planned,JSON.parse(planned.env[ENVIRONMENT_CONTEXT]!) as Context,capability);
}

async function drain(remove:()=>void){
  let finished!:()=>void;
  const setup=new Promise<void>(done=>{finished=done;}),events:string[]=[];
  const closed=closeOracleEntry(setup,{
    child:async()=>{events.push('child');},
    session:async()=>{events.push('session');},
    admission:async()=>{events.push('admission');},
    remove:()=>{events.push('temporary');remove();},
  });
  assert.deepEqual(events,[],'cleanup waits for setup to publish every resource');
  finished();await closed;
  assert.deepEqual(events,['child','session','admission','temporary']);
}

test('the real full-check recordPending candidate route seals and removes finished and failed entry runs',async t=>{
  const observed=observeFilesystem(t);
  for(const status of [0,9]){
    const root=join(observed.root,String(status)),tree=join(root,'tree'),run=join(root,'run');
    const installations=join(root,'installed'),version='99.1.0',node=join(installations,version,'bin/node');
    const entry=join(tree,'tooling/records/record-pending.ts'),disk=join(root,'disk.json');
    mkdirSync(dirname(entry),{recursive:true});mkdirSync(run);
    writeFileSync(entry,'observed record-pending entry');
    writeFileSync(join(tree,'.tool-versions'),'nodejs '+version+'\n');
    writeFileSync(disk,'{"pool":null}');
    let request:CandidateCommand|undefined;
    observed.commands.set(node,(_cmd,args,options)=>{
      if(args[0]==='--version')return {status:0,signal:null,stdout:'v'+version+'\n',stderr:''};
      assert.match(args[0]!,/\/candidate-environment\.ts$/);
      request=JSON.parse(options.input!);
      return {status,signal:null,stdout:'',stderr:''};
    });
    const part='core',commit='a'.repeat(40),result=fullCheckRecordPending(tree,'supplied pin',run,part,commit,{nodeInstallations:installations,env:{HOME:root},
      owned:{NTS_DISK_CAPACITY:disk}});
    assert.equal(result.status,status,result.output);assert.ok(request);
    assert.equal(request.discardTemporary,true);
    assert.deepEqual(request.command.slice(2),['--after',part,run]);
    assert.equal(request.owned.NTS_DISK_CAPACITY,disk);
    assert.equal(request.owned[ACCEPTED_BASE],commit);
    const directory=join(oracleEntryStorage(root,undefined).parent,'entry'),temporary=registered(join(directory,'tmp'));
    const before=plan(root,temporary,{source:tree},request.owned);
    assert.equal(oracleEntryInputs(before.env,{}).inherited?.seal,undefined);
    const after=seal(before,{source:tree,seal:{record:join(directory,'ready.json')}});
    assert.equal(reuseOracleEntry(oracleEntryInputs(after.env,{}).inherited,tree),true);
    assert.equal(after.report.canonical,true);
    assert.equal(after.env.TMPDIR,after.temporary.path);
    assert.equal(after.env.NTS_ORACLE_DEPENDENCIES,after.report.host.NTS_ORACLE_DEPENDENCIES);
    const entries=new Set([directory]);
    await drain(()=>{assert.equal(entries.delete(directory),true);});
    assert.deepEqual([...entries],[],'finished and failed entry runs leave no subtree');
  }
});

function outcomes(){
  const root='/outcomes-fixture',home='/outcomes-home',temporary=registered(join(home,'.cache/run/tmp'));
  const environment=plan(home,temporary,{source:root,seal:{record:'/observed/ready.json'}}).env;
  const files=new Map([[join(root,FIXTURE,'src/main.ts'),'observed source']]);
  const storage:RecordStorage={
    read:file=>files.has(file)?Buffer.from(files.get(file)!):null,
    write:(file,text)=>{files.set(file,text);},
    remove:file=>{files.delete(file);},
    head:()=>null,
    committed:()=>null,
    delta:(file,value)=>{files.set(file,serializeDelta(value));},
  };
  const family=createOutcomesFamily({
    fixtures:()=>[NAME],
    inventory:(directory,names)=>outcomeInventory(directory,names,path=>files.has(path)),
    sources:()=>assert.fail('this control does not request a delta'),
  });
  const recorder=createRecorder({outcomes:{family,steps:['outcomes'],part:'core'}},undefined,{},storage);
  return {root,temporary,environment,files,record(env:NodeJS.ProcessEnv){
    try{
      assertCacheTemporaryHandoff(env,home,(owned,account)=>{assert.deepEqual(owned,temporary);assert.equal(account,home);});
    }catch(error){return {status:2,stdout:'',stderr:String(error)};}
    const lines:string[]=[];
    const status=recorder.recordPending(root,['outcomes'],args=>{
      assert.deepEqual(args,['tooling/conformance/outcomes-check.ts','--record-pending']);
      const observation=completedOutcome('exit 0','exit 0');
      storage.write(join(root,RECORD),JSON.stringify(outcomeRecord(observation,'fixture compiler')));
      return 0;
    },line=>lines.push(line));
    return {status,stdout:lines.join('\n'),stderr:''};
  }};
}

test("the records run records a pending outcome, its oracle captured inside the outcome check's registered temporary",t=>{
  rejectLiveTestEffects(t);
  const f=outcomes(),result=f.record(f.environment),output=result.stdout+result.stderr;
  assert.equal(result.status,0,output);
  assert.match(output,/^outcomes: 1 pending$/m);
  assert.match(output,new RegExp(`^  recorded ${RECORD}: `,"m"));
  assert.doesNotMatch(output,/registered temporary/);
  const recorded=JSON.parse(f.files.get(join(f.root,RECORD))!);
  assert.deepEqual([recorded.run,recorded.category,recorded.source],['build','agrees','measured']);
  assert.equal(recorded.nts,recorded.node,'the compiled observation and Node agree');
});

test("a records run whose launcher changes TMPDIR without registering it is refused by the same check, and records nothing",t=>{
  rejectLiveTestEffects(t);
  const f=outcomes(),result=f.record({...f.environment,TMPDIR:join(f.temporary.path,'unregistered')});
  assert.notEqual(result.status,0);
  assert.match(result.stderr,/owned Node cache temporary: canonical TMPDIR differs from its registered temporary/);
  assert.equal(result.stdout,'','the entry boundary refuses before recorder dispatch');
  assert.equal(f.files.has(join(f.root,RECORD)),false);
});

test('a gate-owned foreign oracle entry takes a real cold fallback inside its enclosing temporary',async t=>{
  rejectLiveTestEffects(t);
  const home='/parent-home',root='/foreign-source',source='/parent-source',enclosing=registered('/parent-home/.cache/gate/tmp');
  const parent={source,seal:{source,record:join(enclosing.path,'parent-ready.json')},admission:{kind:'gate',temporary:enclosing}};
  const planned=plan(home,enclosing,parent),published=new Map([[parent.seal.record,'unchanged captured evidence']]);
  assert.throws(()=>oracleEntryInputs({...planned.env,NTS_AGREE_JOBS:'2'},{}),/oracle entry command options were not carried by their owner: NTS_AGREE_JOBS/);
  assert.deepEqual([...published.keys()],[parent.seal.record]);
  const {inherited}=oracleEntryInputs(planned.env,{});
  assert.equal(reuseOracleEntry(inherited,source),true);
  assert.equal(reuseOracleEntry(inherited,root),false,'the foreign source needs its own seal');
  const placement=oracleEntryStorage(home,inherited);
  assert.deepEqual(placement.enclosing,enclosing);
  const directory=join(placement.parent,'entry'),temporary=registered(join(directory,'tmp'));
  const capability={source:root,directory,seal:{source:root,record:join(directory,'ready.json')},admission:parent.admission};
  const prepared=seal(plan(home,temporary,{source:root,admission:parent.admission}),capability);
  const result=JSON.parse(prepared.env.NTS_ORACLE_DEPENDENCIES!);
  assert.equal(result.source,root);assert.equal(result.seal.source,root);
  assert.notEqual(result.seal.record,parent.seal.record);
  assert.ok(result.directory.startsWith(enclosing.path+'/oracle-entries/'));
  assert.equal(result.admission.temporary.path,enclosing.path);
  assert.ok(prepared.temporary.path.startsWith(enclosing.path+'/oracle-entries/'));
  const entries=new Set([enclosing.path,directory]);
  await drain(()=>{assert.equal(entries.delete(directory),true);});
  assert.deepEqual([...entries],[enclosing.path],'cleanup removes only the entry subtree');
  assert.equal(published.get(parent.seal.record),'unchanged captured evidence');
});
