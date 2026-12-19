import assert from 'node:assert/strict';
import {test,type TestContext} from 'node:test';
import {existsSync,mkdirSync,readFileSync,readdirSync,renameSync,symlinkSync,writeFileSync,rmSync} from 'node:fs';
import {join} from 'node:path';
import {testScratch} from '../gate/test-scratch.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {hostObservations} from '../gate/host-observations.ts';
import {GateResource} from '../gate/gate-resource.ts';
import {COST_LEDGER_VERSION,costLedger,pruneRawCosts} from './cost-retention.ts';
import {MEASUREMENT_INTERRUPTION,MEASUREMENT_PROGRESS} from './measure-command.ts';
import {declaredRunRoots,readKeep} from './keep.ts';
import {proofGateDirectory,proofVerdictDirectory} from '../landing/worker-proof-archive.ts';

const STARTED='2026-11-25T00:00:00Z';
function fixture(t:TestContext){
  const root=testScratch(t,'cost-retention'),runs=join(root,'runs');mkdirSync(runs);
  // The wall clock stands half a day after the fixture runs end unless a test moves it.
  const clock=(now:number)=>ownMemory(join(root,'observations'),{wallClock:{kind:'fixed',now}});
  const observations=hostObservations(clock(Date.parse(STARTED)+12*3600_000));
  const host={...observations,allocatedBytes:()=>4096};
  const make=(name:string,verdict='green')=>{
    const run=join(runs,name);mkdirSync(join(run,'costs'),{recursive:true});
    writeFileSync(join(run,'costs','events.jsonl'),'raw events\n');writeFileSync(join(run,'step.log'),'kept log\n');
    writeFileSync(join(run,'summary.json'),JSON.stringify({schema:1,started:STARTED,wall_s:Number(name),
      verdict,environment:{canonical:true},interrupted:null,scope_cleanup:{state:'complete'},case_costs:{version:1,status:'complete',error_count:0,errors:[],steps:{example:{checks:3}}}}));
    writeFileSync(join(run,'run-lifecycle.json'),JSON.stringify({version:1,events:2,running:[]}));
    return run;
  };
  const newer=()=>{for(const name of ['10','11','12'])make(name);};
  const proof=(name:string,held=false)=>{
    const run=join(runs,`dry-run-0123456789ab-${name}`),gate=proofGateDirectory(run),verdict=proofVerdictDirectory(run);
    mkdirSync(join(run,'measurements'),{recursive:true});
    renameSync(make(name,held?'green':'red'),gate);
    const retry=join(gate,'attempt-2');
    renameSync(make('2'),retry);
    mkdirSync(verdict);
    if(!held){
      const summary=JSON.parse(readFileSync(join(retry,'summary.json'),'utf8'));
      writeFileSync(join(verdict,'summary.json'),JSON.stringify({...summary,wall_s:Number(name)}));
      symlinkSync(join('verdict','summary.json'),join(run,'summary.json'));
    }
    return {run,gate,retry};
  };
  const options={roots:[runs],host,ownership:()=>{}};
  /** Moves the wall clock to `ms` past the end of the run named `name`. */
  const at=(name:string,ms:number)=>{clock(Date.parse(STARTED)+Number(name)*1000+ms);};
  return {root,runs,make,newer,proof,options,at};
}

test('the fourth completed green run loses raw bytes, keeping summaries and logs byte for byte',t=>{
  const f=fixture(t),old=f.make('1');f.newer();
  const summary=readFileSync(join(old,'summary.json')),log=readFileSync(join(old,'step.log'));
  const report=pruneRawCosts(f.options);
  assert.deepEqual(report.removed.map(row=>row.run),[old]);assert.ok(report.removed[0]!.allocatedBytes>0);
  assert.equal(existsSync(join(old,'costs')),false);
  assert.deepEqual(readFileSync(join(old,'summary.json')),summary);assert.deepEqual(readFileSync(join(old,'step.log')),log);
  for(const name of ['10','11','12'])assert.ok(existsSync(join(f.runs,name,'costs')));
  assert.deepEqual(pruneRawCosts(f.options).removed,[],'idempotent collection');
});

test('hourly upkeep prunes both cost payloads of an older completed worker proof and keeps a held proof',t=>{
  const f=fixture(t),old=f.proof('1'),held=f.proof('20',true);f.newer();
  const files=[join(old.run,'summary.json'),join(old.gate,'summary.json'),join(old.retry,'summary.json'),join(old.retry,'step.log')];
  const evidence=files.map(file=>readFileSync(file));
  const report=pruneRawCosts(f.options);
  assert.deepEqual(report.removed,[{run:old.run,allocatedBytes:8192,expired:[]}]);
  for(const attempt of [old.gate,old.retry])assert.equal(existsSync(join(attempt,'costs')),false);
  for(const attempt of [held.gate,held.retry])assert.ok(existsSync(join(attempt,'costs/events.jsonl')));
  for(const name of ['10','11','12'])assert.ok(existsSync(join(f.runs,name,'costs/events.jsonl')));
  assert.deepEqual(files.map(file=>readFileSync(file)),evidence);
  assert.deepEqual(pruneRawCosts(f.options).removed,[]);
});

test('a proof with a retry occupies one place in the newest-three window',t=>{
  const f=fixture(t),old=f.make('1');f.make('10');f.proof('11');
  assert.deepEqual(pruneRawCosts(f.options).removed,[]);
  assert.ok(existsSync(join(old,'costs/events.jsonl')));
});

for(const control of ['red','held','missing summary','unreadable summary','future summary','missing terminal','unreadable terminal','future terminal',
  'running terminal','missing case_costs','errored case_costs','future case_costs','live measurement','future measurement','unreadable measurement','interrupted','unfinished cleanup'])
test('retains '+control,t=>{
  const f=fixture(t),run=f.make('1',control==='red'?'red':'green');f.newer();
  const summary=join(run,'summary.json'),lifecycle=join(run,'run-lifecycle.json');
  if(control==='held')writeFileSync(join(run,'measurement-hold.txt'),'outer supervisor held this run');
  if(control.startsWith('missing ')&&control!=='missing case_costs')rmSync(control==='missing summary'?summary:lifecycle);
  if(control.startsWith('unreadable ')){
    const file=control==='unreadable summary'?summary:control==='unreadable terminal'?lifecycle:join(run,'measurement-progress.json');
    rmSync(file,{force:true});mkdirSync(file); // deterministic unreadable-record shape, even when run as root
  }
  if(control==='future summary')writeFileSync(summary,JSON.stringify({schema:99}));
  if(control==='future terminal')writeFileSync(lifecycle,JSON.stringify({version:99,events:2,running:[]}));
  if(control==='running terminal')writeFileSync(lifecycle,JSON.stringify({version:1,events:1,running:['example']}));
  if(control.endsWith('case_costs')||control==='interrupted'||control==='unfinished cleanup'){
    const row=JSON.parse(readFileSync(summary,'utf8'));
    if(control==='missing case_costs')delete row.case_costs;
    if(control==='errored case_costs'){row.case_costs.status='partial';row.case_costs.error_count=1;row.case_costs.errors=['partial JSON'];}
    if(control==='future case_costs')row.case_costs.version=99;
    if(control==='interrupted')row.interrupted='signal SIGTERM';
    if(control==='unfinished cleanup')row.scope_cleanup.state='error';
    writeFileSync(summary,JSON.stringify(row));
  }
  if(control==='live measurement'||control==='future measurement')writeFileSync(join(run,'measurement-progress.json'),JSON.stringify({version:control==='future measurement'?99:1,live:control==='live measurement'}));
  assert.deepEqual(pruneRawCosts(f.options).removed,[]);assert.ok(existsSync(join(run,'costs','events.jsonl')));
});

for(const name of ['0','20'])test(`an externally interrupted measurement retains its costs and contributes no completion (${name})`,t=>{
  const f=fixture(t),run=f.make(name);f.newer();
  writeFileSync(join(run,MEASUREMENT_PROGRESS),JSON.stringify({version:1,live:false}));
  writeFileSync(join(run,MEASUREMENT_INTERRUPTION),'scope ended by signal SIGTERM\n');
  const report=pruneRawCosts(f.options);
  assert.deepEqual(report.removed,[]);
  assert.match(report.kept.find(row=>row.run===run)?.reason??'',/interrupted measurement/);
  for(const kept of [run,...['10','11','12'].map(id=>join(f.runs,id))])assert.ok(existsSync(join(kept,'costs/events.jsonl')));
});

test('observes an interruption published after raw costs are ranked',t=>{
  const f=fixture(t),run=f.make('1');f.newer();
  const report=pruneRawCosts({...f.options,ownership:()=>writeFileSync(join(run,MEASUREMENT_INTERRUPTION),'scope ended by signal SIGTERM\n')});
  assert.deepEqual(report.removed,[]);
  assert.match(report.kept.find(row=>row.run===run)?.reason??'',/interrupted measurement/);
  assert.ok(existsSync(join(run,'costs/events.jsonl')));
});

for(const guard of ['holder','replacement','summary change','lifecycle change','progress change','symlink','lock'])test('retains raw costs at '+guard+' boundary',t=>{
  const f=fixture(t),run=f.make('1');f.newer();
  const path=join(run,'costs');let lock:GateResource|null=null;
  if(guard==='lock')lock=GateResource.tryAcquire(f.runs+'.cost-retention.lock');
  if(guard==='symlink'){renameSync(path,join(f.root,'saved'));symlinkSync(join(f.root,'saved'),path);}
  try{
    const result=pruneRawCosts({...f.options,ownership:()=>{
      if(guard==='holder')throw Error('unit writer.service owns costs');
      if(guard==='replacement'){renameSync(path,join(f.root,'original'));mkdirSync(path);writeFileSync(join(path,'new'),'new owner');}
      if(guard==='lifecycle change')writeFileSync(join(run,'run-lifecycle.json'),JSON.stringify({version:1,events:4,running:[]}));
      if(guard==='progress change')writeFileSync(join(run,'measurement-progress.json'),JSON.stringify({version:1,live:false}));
      if(guard==='summary change')writeFileSync(join(run,'summary.json'),'{}');
    }});
    assert.deepEqual(result.removed,[]);assert.ok(existsSync(path));assert.ok(result.kept.some(row=>/writer.service|identity changed|schema|terminal record changed|physical directory|lock held/.test(row.reason)),JSON.stringify(result));
  }finally{lock?.close();}
});

test('run roots come from the same keep declarations as the count',()=>{
  const roots=declaredRunRoots('/private/cache',readKeep());
  for(const name of ['nts-full-check/runs','nts-landing/runs','nts-gate/runs'])assert.ok(roots.includes('/private/cache/'+name));
  assert.deepEqual(roots.sort(),['nts-full-check/runs','nts-landing/runs','nts-gate/runs'].map(name=>'/private/cache/'+name).sort());
});


test('interrupted detached deletion resumes only the receipt-bound raw directory',t=>{
  const f=fixture(t),run=f.make('1');f.newer();let detached='';
  const first=pruneRawCosts({...f.options,removePayload:(path)=>{detached=path;throw Error('fixture interruption');}});
  assert.deepEqual(first.removed,[]);assert.ok(existsSync(join(detached,'events.jsonl')));
  // A new producer at the old name is outside the old deletion grant.
  mkdirSync(join(run,'costs'));writeFileSync(join(run,'costs/new'),'new producer');
  const resumed=pruneRawCosts(f.options);
  assert.deepEqual(resumed.removed.map(row=>row.run),[run]);assert.equal(existsSync(detached),false);
  assert.equal(readFileSync(join(run,'costs/new'),'utf8'),'new producer');
});


test('partial coverage without reader errors has a materialized summary and is prunable',t=>{
  const f=fixture(t),run=f.make('1');f.newer();
  const file=join(run,'summary.json'),row=JSON.parse(readFileSync(file,'utf8'));row.case_costs.status='partial';
  row.case_costs.steps={example:{coverage:{missing_program_checks:['absent'],incomplete:1},cases:[{complete:false,phases:[]}]}};
  writeFileSync(file,JSON.stringify(row));
  assert.deepEqual(pruneRawCosts(f.options).removed.map(row=>row.run),[run]);
});


test('routine non-runs stay quiet while a held collector remains a refusal',t=>{
  const f=fixture(t);writeFileSync(join(f.runs,'service.log'),'not a run');
  mkdirSync(join(f.runs,'probe/costs'),{recursive:true});
  const report=pruneRawCosts(f.options);
  assert.equal(report.kept.length,2);assert.ok(report.kept.every(row=>row.routine));
  const lock=GateResource.tryAcquire(f.runs+'.cost-retention.lock');assert.ok(lock);
  try{assert.ok(pruneRawCosts(f.options).kept.some(row=>!row.routine&&row.reason.includes('lock held')));}
  finally{lock.close();}
});

test('runs without raw costs or a detach receipt never read their summaries',t=>{
  const f=fixture(t),old=f.make('1');f.newer();
  for(const name of ['20','21','22']){
    const run=f.make(name);rmSync(join(run,'costs'),{recursive:true});
    rmSync(join(run,'summary.json'));mkdirSync(join(run,'summary.json'));
  }
  const report=pruneRawCosts(f.options);
  assert.deepEqual(report.removed.map(row=>row.run),[old]);
  assert.ok(report.kept.filter(row=>/no raw costs/.test(row.reason)).every(row=>row.routine));
});

test('inventory-only exercises final guards without detaching or removing evidence',t=>{
  const f=fixture(t),run=f.make('1');f.newer();
  const report=pruneRawCosts({...f.options,inventoryOnly:true});
  assert.deepEqual(report.removed,[]);assert.ok(existsSync(join(run,'costs/events.jsonl')));
  assert.equal(existsSync(join(run,'.cost-retention.json')),false);
  assert.ok(report.kept.some(row=>row.run===run&&row.reason.includes('inventory only')));
  assert.deepEqual(report.eligible,[{run,allocatedBytes:4096,expired:[]}]);
});

test('malformed ignored case population retains the only raw evidence',t=>{
  const f=fixture(t),run=f.make('1');f.newer();const file=join(run,'summary.json');
  writeFileSync(file,readFileSync(file,'utf8').slice(0,-1)+',"ignored":[1,]}');
  const report=pruneRawCosts(f.options);assert.deepEqual(report.removed,[]);
  assert.ok(report.kept.some(row=>row.run===run&&!row.routine));
});


for(const control of ['red interrupted','red cleanup error','red both','red missing timestamp',
  'green interrupted','green cleanup error','unknown verdict','missing verdict','unreadable summary',
  'red future schema','red running lifecycle','red held','red live measurement'])
test('policy keep classification: '+control,t=>{
  const f=fixture(t),run=f.make('1',control.startsWith('red')?'red':'green');f.newer();
  const file=join(run,'summary.json'),summary=JSON.parse(readFileSync(file,'utf8'));
  if(control.endsWith('interrupted')||control==='red both')summary.interrupted='signal SIGTERM';
  if(control.endsWith('cleanup error')||control==='red both')summary.scope_cleanup.state='error';
  if(control==='red missing timestamp')delete summary.started;
  if(control==='unknown verdict')summary.verdict='future-verdict';
  if(control==='missing verdict')delete summary.verdict;
  if(control==='red future schema')summary.schema=99;
  writeFileSync(file,control==='unreadable summary'?'{':JSON.stringify(summary));
  if(control==='red running lifecycle')writeFileSync(join(run,'run-lifecycle.json'),JSON.stringify({version:1,events:1,running:['test']}));
  if(control==='red held')writeFileSync(join(run,'measurement-hold.txt'),'held');
  if(control==='red live measurement')writeFileSync(join(run,'measurement-progress.json'),JSON.stringify({version:1,live:true}));
  const report=pruneRawCosts(f.options),row=report.kept.find(row=>row.run===run);
  assert.ok(row,JSON.stringify(report));assert.deepEqual(report.removed,[]);
  assert.equal(row.routine,['red interrupted','red cleanup error','red both','red missing timestamp'].includes(control),JSON.stringify(row));
  assert.ok(existsSync(join(run,'costs/events.jsonl')));
});

for(const state of ['interrupted','cleanup error','both'])test('a red without completion facts does not displace a green: '+state,t=>{
  const f=fixture(t),greens=['1','10','11'].map(name=>f.make(name)),red=f.make('12','red');
  const file=join(red,'summary.json'),summary=JSON.parse(readFileSync(file,'utf8'));
  if(state!=='cleanup error')summary.interrupted='signal SIGTERM';
  if(state!=='interrupted')summary.scope_cleanup.state='error';
  writeFileSync(file,JSON.stringify(summary));
  const report=pruneRawCosts(f.options);
  assert.deepEqual(report.removed,[]);
  for(const run of [...greens,red])assert.ok(existsSync(join(run,'costs/events.jsonl')));
  const row=report.kept.find(row=>row.run===red);assert.ok(row?.routine);
  assert.match(row.reason,/without completion facts/);
});

test('three newer stopped reds cannot push a completed green out of the retained window',t=>{
  const f=fixture(t),green=f.make('1'),reds=['12','13','14'].map(name=>f.make(name,'red'));
  for(const red of reds){
    const file=join(red,'summary.json'),summary=JSON.parse(readFileSync(file,'utf8'));
    summary.interrupted='signal SIGTERM';summary.scope_cleanup.state='error';writeFileSync(file,JSON.stringify(summary));
  }
  const report=pruneRawCosts(f.options);assert.deepEqual(report.removed,[]);
  for(const run of [green,...reds])assert.ok(existsSync(join(run,'costs/events.jsonl')));
  assert.ok(report.kept.every(row=>row.routine),JSON.stringify(report));
});

test('a normally completed red still counts toward the newest three completed runs',t=>{
  const f=fixture(t),old=f.make('1');f.make('10');f.make('11');const red=f.make('12','red');
  const report=pruneRawCosts(f.options);
  assert.deepEqual(report.removed.map(row=>row.run),[old]);assert.ok(existsSync(join(red,'costs/events.jsonl')));
  assert.ok(report.kept.find(row=>row.run===red)?.routine);
});


// The ledger: each summary is read in full once, and only a keep is ever
// decided from it. Every removal reads its summary again.
function reading(f:ReturnType<typeof fixture>){
  const reads:string[]=[];
  return {reads,options:{...f.options,onRead:(file:string)=>reads.push(file)}};
}
const ledgerRows=(runs:string)=>JSON.parse(readFileSync(costLedger(runs),'utf8')) as {version:number;rows:Record<string,{decision:Record<string,unknown>}>};

test('a second pass over unchanged runs reads no summary, and a changed summary is read again',t=>{
  const f=fixture(t);f.newer();const red=f.make('5','red'),r=reading(f);
  const first=pruneRawCosts(r.options);
  assert.equal(r.reads.length,4);assert.deepEqual(first.removed,[]);
  assert.deepEqual(first.inventory,[{root:f.runs,parsed:4,ledgered:0,unread:0,deferredRemovals:0}]);
  assert.equal(ledgerRows(f.runs).version,COST_LEDGER_VERSION);
  r.reads.length=0;
  const second=pruneRawCosts(r.options);
  assert.deepEqual(r.reads,[]);assert.deepEqual(second.kept,first.kept);
  assert.deepEqual(second.inventory,[{root:f.runs,parsed:0,ledgered:4,unread:0,deferredRemovals:0}]);
  const file=join(red,'summary.json');writeFileSync(file,readFileSync(file,'utf8').replace('"red"','"green"'));
  const third=pruneRawCosts(r.options);
  assert.deepEqual(r.reads,[file],'only the changed summary is read');
  assert.deepEqual(third.removed.map(row=>row.run),[red],'and its new decision is the one used');
});

test('a removal reads its summary again: a ledger that disagrees with an unchanged summary removes nothing',t=>{
  for(const wrong of ['summaryDigest','verdict'] as const){
    const f=fixture(t),old=f.make('1',wrong==='verdict'?'red':'green');f.newer();
    const file=join(old,'summary.json');
    pruneRawCosts({...f.options,inventoryOnly:true});
    const ledger=ledgerRows(f.runs),row=ledger.rows[file]!;
    assert.equal(row.decision.verdict,wrong==='verdict'?'red':'green');
    row.decision[wrong]=wrong==='verdict'?'green':'0'.repeat(64);
    writeFileSync(costLedger(f.runs),JSON.stringify(ledger));
    const r=reading(f),report=pruneRawCosts(r.options);
    assert.deepEqual(report.removed,[],wrong);assert.ok(existsSync(join(old,'costs/events.jsonl')),wrong);
    assert.deepEqual(r.reads,[file],'only the removal candidate is read again: '+wrong);
    assert.ok(report.kept.some(row=>row.run===old&&!row.routine&&/ledger disagrees with the summary/.test(row.reason)),JSON.stringify(report.kept));
    // The reread replaced the wrong row.
    const healed=pruneRawCosts(f.options);
    if(wrong==='summaryDigest')assert.deepEqual(healed.removed.map(row=>row.run),[old]);
    else{assert.deepEqual(healed.removed,[]);assert.ok(healed.kept.some(row=>row.run===old&&row.routine&&/non-green/.test(row.reason)));}
  }
});

test('past its deadline a pass reads nothing more, removes nothing in that root, and the next pass completes it',t=>{
  const f=fixture(t),old=f.make('1');f.newer();
  let clock=0;const host={...f.options.host,now:()=>clock},r=reading(f);
  const cut=pruneRawCosts({...r.options,host,deadline:0});
  assert.deepEqual(r.reads,[]);assert.deepEqual(cut.removed,[]);
  assert.deepEqual(cut.inventory,[{root:f.runs,parsed:0,ledgered:0,unread:4,deferredRemovals:0}]);
  assert.ok(cut.kept.every(row=>row.routine),'an unread summary is routine, not a refusal');
  // A deadline met partway: two summaries are learned and kept for the next pass.
  r.reads.length=0;
  const partial=pruneRawCosts({...r.options,host:{...host,now:()=>r.reads.length>=2?1:0},deadline:1});
  assert.equal(r.reads.length,2);assert.deepEqual(partial.removed,[]);assert.equal(partial.inventory[0]!.unread,2);
  assert.ok(existsSync(join(old,'costs/events.jsonl')));
  r.reads.length=0;
  const done=pruneRawCosts({...r.options,host,deadline:++clock+1});
  assert.equal(r.reads.length,3,'two unread summaries, then the removal candidate read again');
  assert.deepEqual(done.removed.map(row=>row.run),[old]);
});

test('a removal the deadline reaches is deferred, not refused',t=>{
  const f=fixture(t),old=f.make('1');f.newer();
  pruneRawCosts({...f.options,inventoryOnly:true});
  const r=reading(f),report=pruneRawCosts({...r.options,host:{...f.options.host,now:()=>1},deadline:1});
  assert.deepEqual(r.reads,[]);assert.deepEqual(report.removed,[]);
  assert.equal(report.inventory[0]!.deferredRemovals,1);
  assert.ok(report.kept.some(row=>row.run===old&&row.routine&&/deferred/.test(row.reason)));
});

test('each summary learned is durable before the next is read, so a killed pass keeps its progress',t=>{
  const f=fixture(t);f.newer();f.make('1');
  const seen:number[]=[];
  pruneRawCosts({...f.options,onRead:()=>{seen.push(existsSync(costLedger(f.runs))?Object.keys(ledgerRows(f.runs).rows).length:0);}});
  assert.deepEqual(seen,[0,1,2,3]);
});

for(const ledger of ['corrupt','future version','wrong row shape'])test('an unusable ledger is rebuilt by reading: '+ledger,t=>{
  const f=fixture(t),old=f.make('1');f.newer();
  const file=join(old,'summary.json');
  writeFileSync(costLedger(f.runs),ledger==='corrupt'?'{':JSON.stringify(ledger==='future version'?{version:99,rows:{}}:
    {version:COST_LEDGER_VERSION,rows:{[file]:{identity:{},decision:{kind:'terminal',verdict:'green'}}}}));
  const r=reading(f),report=pruneRawCosts(r.options),rebuilt=ledger!=='wrong row shape';
  assert.equal(r.reads.length,4);assert.equal(report.inventory[0]!.rebuilt!==undefined,rebuilt);
  // A rebuilt ledger's pass is an inventory; a dropped row is only read again.
  assert.deepEqual(report.removed.map(row=>row.run),rebuilt?[]:[old]);
  assert.equal(ledgerRows(f.runs).version,COST_LEDGER_VERSION);
  if(rebuilt){
    assert.ok(report.kept.some(row=>row.run===old&&row.routine&&/ledger rebuilt/.test(row.reason)),JSON.stringify(report.kept));
    assert.deepEqual(pruneRawCosts(f.options).removed.map(row=>row.run),[old]);
  }
});

test('rows of summaries that are gone leave the ledger',t=>{
  const f=fixture(t),gone=f.make('1','red');f.newer();
  pruneRawCosts(f.options);assert.ok(ledgerRows(f.runs).rows[join(gone,'summary.json')]);
  rmSync(gone,{recursive:true});pruneRawCosts(f.options);
  assert.equal(ledgerRows(f.runs).rows[join(gone,'summary.json')],undefined);
});


// The owner's ages (#1699). Each keep ages from the run's recorded end,
// started + wall_s, on the host's wall clock; the first reason that applies,
// in RAW_COST_KEEP_DAYS's order, sets the age.
const DAY=86_400_000,YEAR=365*DAY;
const edit=(run:string,change:(summary:Record<string,any>)=>void)=>{
  const file=join(run,'summary.json'),summary=JSON.parse(readFileSync(file,'utf8'));change(summary);writeFileSync(file,JSON.stringify(summary));
};
const unmaterialized=(summary:Record<string,any>)=>{summary.case_costs={...summary.case_costs,status:'partial',error_count:1,errors:['check telemetry']};};
/** Every file of a run outside its raw-cost directories, with its bytes. */
function outsideCosts(run:string):Map<string,Buffer>{
  const files=new Map<string,Buffer>();
  const walk=(dir:string)=>{for(const entry of readdirSync(dir,{withFileTypes:true})){
    const path=join(dir,entry.name);
    if(entry.isDirectory()){if(entry.name!=='costs')walk(path);}else files.set(path,readFileSync(path));
  }};
  walk(run);return files;
}

// Counterexamples first: inputs a wrong policy would accept stay kept at any age.
test('a run still writing its summary keeps raw costs at any age',t=>{
  const f=fixture(t),run=f.make('1','red');f.newer();rmSync(join(run,'summary.json'));f.at('1',YEAR);
  const report=pruneRawCosts(f.options);
  assert.deepEqual(report.removed,[]);assert.ok(existsSync(join(run,'costs/events.jsonl')));
  assert.match(report.kept.find(row=>row.run===run)?.reason??'',/no summary.json/);
});

test('a ledger decision the summary no longer agrees with removes nothing at any age',t=>{
  for(const wrong of ['verdict','finished','summaryDigest'] as const){
    const f=fixture(t),run=f.make('1','red');f.newer();
    // The summary: a red a day past its end, so kept, except for the digest
    // case, where it has expired and only the digest is wrong.
    f.at('1',wrong==='summaryDigest'?YEAR:DAY);
    pruneRawCosts({...f.options,inventoryOnly:true});
    const file=join(run,'summary.json'),ledger=ledgerRows(f.runs),row=ledger.rows[file]!;
    row.decision[wrong]=wrong==='verdict'?'green':wrong==='finished'?0:'0'.repeat(64);
    writeFileSync(costLedger(f.runs),JSON.stringify(ledger));
    const report=pruneRawCosts(f.options);
    assert.deepEqual(report.removed,[],wrong);assert.ok(existsSync(join(run,'costs/events.jsonl')),wrong);
    assert.ok(report.kept.some(row=>row.run===run&&!row.routine&&/ledger disagrees/.test(row.reason)),wrong+JSON.stringify(report.kept));
  }
});

for(const verdict of ['green','red'])test(`an unknown case_costs version keeps a ${verdict} run's raw costs at any age, as a logged refusal`,t=>{
  const f=fixture(t),run=f.make('1',verdict);f.newer();f.at('1',YEAR);
  edit(run,summary=>{summary.case_costs.version=99;});
  const report=pruneRawCosts(f.options),row=report.kept.find(row=>row.run===run);
  assert.deepEqual(report.removed,[]);assert.ok(existsSync(join(run,'costs/events.jsonl')));
  assert.ok(row&&!row.routine,JSON.stringify(row));assert.match(row.reason,/unknown case_costs version/);
});

test('a summary rewritten as the removal starts keeps raw costs at any age',t=>{
  const f=fixture(t),run=f.make('1','red');f.newer();f.at('1',YEAR);
  const report=pruneRawCosts({...f.options,ownership:()=>edit(run,summary=>{summary.verdict='green';})});
  assert.deepEqual(report.removed,[]);assert.ok(existsSync(join(run,'costs/events.jsonl')));
  assert.ok(report.kept.some(row=>row.run===run&&!row.routine&&/terminal record changed/.test(row.reason)),JSON.stringify(report.kept));
});

test('an expired older red goes while the newest three completed greens stay at any age',t=>{
  const f=fixture(t),red=f.make('1','red');f.newer();f.at('1',YEAR);
  const report=pruneRawCosts(f.options);
  assert.deepEqual(report.removed,[{run:red,allocatedBytes:4096,expired:['red']}]);
  for(const name of ['10','11','12']){
    assert.ok(existsSync(join(f.runs,name,'costs/events.jsonl')));
    assert.ok(report.kept.some(row=>row.run===join(f.runs,name)&&row.routine&&/newest three/.test(row.reason)));
  }
});

test('an unreadable proof attempt summary keeps that attempt\'s raw costs at any age',t=>{
  const f=fixture(t),old=f.proof('1');f.newer();f.at('2',YEAR);
  rmSync(join(old.retry,'summary.json'));mkdirSync(join(old.retry,'summary.json'));
  const report=pruneRawCosts(f.options);
  assert.ok(existsSync(join(old.retry,'costs/events.jsonl')));
  assert.ok(report.kept.some(row=>row.run===old.run&&!row.routine&&/regular record/.test(row.reason)),JSON.stringify(report.kept));
});

// Fail closed on time: a keep whose age cannot be computed never expires.
for(const [fault,change,named] of [
  ['started missing',(s:Record<string,any>)=>{delete s.started;},/started is missing/],
  ['started unparsable',(s:Record<string,any>)=>{s.started='yesterday-ish';},/started is not a time/],
  ['wall_s missing',(s:Record<string,any>)=>{delete s.wall_s;},/wall_s is missing/],
  ['wall_s not a number',(s:Record<string,any>)=>{s.wall_s='12';},/wall_s is not a number/],
  ['wall_s negative',(s:Record<string,any>)=>{s.wall_s=-1;},/wall_s is negative/],
] as const)for(const kind of ['red','noncanonical','unmaterialized'])test(`a ${kind} keep with ${fault} is a routine keep naming the fact`,t=>{
  const f=fixture(t),run=f.make('1',kind==='red'?'red':'green');f.newer();f.at('1',YEAR);
  edit(run,summary=>{change(summary);if(kind==='noncanonical')summary.environment.canonical=false;if(kind==='unmaterialized')unmaterialized(summary);});
  const report=pruneRawCosts(f.options),row=report.kept.find(row=>row.run===run);
  assert.deepEqual(report.removed,[]);assert.ok(existsSync(join(run,'costs/events.jsonl')));
  assert.ok(row?.routine,JSON.stringify(row));assert.match(row.reason,named);assert.match(row.reason,/without a recorded end/);
});

test('a green run with nothing to age and no recorded end remains a refusal',t=>{
  const f=fixture(t),run=f.make('1');f.newer();edit(run,summary=>{delete summary.started;});
  const row=pruneRawCosts(f.options).kept.find(row=>row.run===run);
  assert.ok(row&&!row.routine,JSON.stringify(row));assert.match(row.reason,/terminal timestamp/);
});

test('a recorded end later than the wall clock never expires',t=>{
  for(const kind of ['red','noncanonical','unmaterialized']){
    const f=fixture(t),run=f.make('1',kind==='red'?'red':'green');f.newer();
    edit(run,summary=>{if(kind==='noncanonical')summary.environment.canonical=false;if(kind==='unmaterialized')unmaterialized(summary);});
    f.at('1',-1);
    const report=pruneRawCosts(f.options),row=report.kept.find(row=>row.run===run);
    assert.deepEqual(report.removed,[],kind);assert.ok(row?.routine,kind);assert.match(row!.reason,/after the wall clock/);
  }
});

// Each keep: kept a millisecond before its age past the run's end, removed a millisecond after.
const kinds:{name:string;verdict?:string;change?:(s:Record<string,any>)=>void;days:number;expired:string[]}[]=[
  {name:'red',verdict:'red',days:7,expired:['red']},
  {name:'red without completion facts',verdict:'red',change:s=>{s.interrupted='signal SIGTERM';s.scope_cleanup.state='error';},days:7,expired:['red']},
  {name:'hand-run (noncanonical) green',change:s=>{s.environment.canonical=false;},days:3,expired:['noncanonical']},
  {name:'unknown environment green',change:s=>{delete s.environment;},days:3,expired:['noncanonical']},
  {name:'unmaterialized green',change:unmaterialized,days:14,expired:['unmaterialized']},
  {name:'green without case_costs',change:s=>{delete s.case_costs;},days:14,expired:['unmaterialized']},
  // Combined kinds: the first reason sets the age, never a longer later one.
  {name:'hand-run red',verdict:'red',change:s=>{s.environment.canonical=false;},days:7,expired:['red']},
  {name:'unmaterialized red',verdict:'red',change:unmaterialized,days:7,expired:['red']},
  {name:'unmaterialized hand-run green',change:s=>{unmaterialized(s);s.environment.canonical=false;},days:3,expired:['noncanonical']},
  {name:'unmaterialized hand-run red',verdict:'red',change:s=>{unmaterialized(s);s.environment.canonical=false;},days:7,expired:['red']},
];
for(const kind of kinds)test(`${kind.name}: raw costs kept ${kind.days} days past the run's end, then removed`,t=>{
  const f=fixture(t),run=f.make('1',kind.verdict);f.newer();if(kind.change)edit(run,kind.change);
  f.at('1',kind.days*DAY-1);
  const before=pruneRawCosts(f.options),row=before.kept.find(row=>row.run===run);
  assert.deepEqual(before.removed,[]);assert.ok(existsSync(join(run,'costs/events.jsonl')));
  assert.ok(row?.routine,JSON.stringify(row));assert.match(row.reason,new RegExp(`kept ${kind.days} days \\(${kind.expired[0]}\\), until`));
  const files=outsideCosts(run);
  f.at('1',kind.days*DAY+1);
  const after=pruneRawCosts(f.options);
  assert.deepEqual(after.removed,[{run,allocatedBytes:4096,expired:kind.expired}]);
  assert.equal(existsSync(join(run,'costs')),false);
  // Only costs/ goes: summary.json, logs and every other file stay byte for byte.
  assert.deepEqual(outsideCosts(run),files);
  for(const name of ['10','11','12'])assert.ok(existsSync(join(f.runs,name,'costs/events.jsonl')));
});

test('a proof attempt whose case costs did not materialize keeps them 14 days past its own end',t=>{
  const f=fixture(t),old=f.proof('1');f.newer();edit(old.retry,unmaterialized);
  f.at('2',14*DAY-1);
  const before=pruneRawCosts(f.options);
  assert.ok(existsSync(join(old.retry,'costs/events.jsonl')));
  assert.ok(before.kept.some(row=>row.run===old.run&&row.routine&&/kept 14 days/.test(row.reason)),JSON.stringify(before.kept));
  const files=outsideCosts(old.run);
  f.at('2',14*DAY+1);
  const after=pruneRawCosts(f.options);
  assert.equal(existsSync(join(old.retry,'costs')),false);
  assert.deepEqual(after.removed,[{run:old.run,allocatedBytes:4096,expired:['unmaterialized']}]);
  assert.deepEqual(outsideCosts(old.run),files);
});

test('a version-1 ledger is rebuilt in a pass that removes nothing, and the next pass releases the expired keeps',t=>{
  const f=fixture(t),red=f.make('1','red'),green=f.make('2');f.newer();f.at('1',YEAR);
  writeFileSync(costLedger(f.runs),JSON.stringify({version:1,rows:{[join(red,'summary.json')]:{identity:{dev:'1',ino:'1',uid:0,size:'1',mtimeNs:'1',ctimeNs:'1'},
    decision:{kind:'terminal',verdict:'green',reason:null,summaryDigest:'0'.repeat(64),finished:0}}}}));
  const r=reading(f),rebuild=pruneRawCosts(r.options);
  assert.equal(r.reads.length,5);assert.match(rebuild.inventory[0]!.rebuilt??'',/unknown ledger version/);
  assert.deepEqual(rebuild.removed,[]);
  for(const run of [red,green])assert.ok(rebuild.kept.some(row=>row.run===run&&row.routine&&/ledger rebuilt/.test(row.reason)));
  for(const run of [red,green,...['10','11','12'].map(name=>join(f.runs,name))])assert.ok(existsSync(join(run,'costs/events.jsonl')));
  assert.equal(ledgerRows(f.runs).version,COST_LEDGER_VERSION);
  const next=pruneRawCosts(f.options);
  assert.deepEqual(next.removed.map(row=>row.run).sort(),[red,green].sort());
});
