import assert from 'node:assert/strict';
import {chmodSync,existsSync,lstatSync,lutimesSync,mkdirSync,readFileSync,renameSync,symlinkSync,unlinkSync,utimesSync,writeFileSync} from 'node:fs';
import {basename,join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {test,type TestContext} from 'node:test';
import {testScratch} from '../gate/test-scratch.ts';
import {removable as makeRemovable} from '../gate/run-temporary.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {count,countLines,readKeep,sweep,type CountInput} from './count.ts';
import {layout} from './layout.ts';
import {readOpenIssueTexts,type GhRead} from './open-issues.ts';
import {controllerRunReferences,liveRunRetention,type RunRetention} from './run-retention.ts';
import {emptyState,readState,writeState,type RunRecord} from './state.ts';

const NOW=Date.parse('2026-11-29T12:00:00Z'), DAY=86_400_000;
const CLOCK={wallNow:()=>NOW};
const ROOT=fileURLToPath(new URL('../..',import.meta.url));
const KEEP={'nts-full-check':readKeep()['nts-full-check']!};
const at=(path:string,age:number)=>{const time=new Date(NOW-age*DAY);utimesSync(path,time,time);};
const page=(nodes:unknown[],endCursor:string|null=null)=>({nodes,pageInfo:{hasNextPage:endCursor!==null,endCursor}});
const response=(repository:unknown)=>JSON.stringify({data:{repository}});

function fixture(t:TestContext){
  const cache=testScratch(t,'full-check-run-retention'), paths=layout(cache);
  mkdirSync(paths.runs,{recursive:true});
  const run=(name:string,age=4,logAge=age)=>{
    const dir=join(paths.runs,name), log=join(dir,'summary.json');
    mkdirSync(dir);writeFileSync(log,'{}');at(log,logAge);at(dir,age);return dir;
  };
  const retention:RunRetention={citations:()=>({records:[],issues:[]}),references:()=>new Map(),assertUnused:()=>{}};
  const input:CountInput={plan:'',local:[],remote:[],pulls:[],issues:[],worktrees:[],shared:ROOT,
    cache,root:ROOT,main:null,verified:null,slices:[],activeUnits:[],now:NOW,fullCheckRuns:retention};
  const openIssues=(gh:GhRead)=>{input.readOpenIssues=()=>readOpenIssueTexts(gh);};
  openIssues(()=>response({issues:page([])}));
  return {cache,paths,run,retention,openIssues,count:()=>count(input,KEEP)};
}

const runRecord=(run:string,verdict:RunRecord['verdict']='green'):RunRecord=>({run,verdict,commit:'b'.repeat(40),at:'2026-11-20T11:00:00Z',failed:[]});

test('the hourly sweep removes only settled old runs and names every protected old run on recount',t=>{
  const f=fixture(t), repo=scratchRepo(t,'retention-citations');
  const obsolete=f.run('cited-obsolete'), cited=f.run('cited'), bench=f.run('bench-abc123-1795762795298'), comment=f.run('wide-probe-comment');
  const latest=f.run('latest-target'), verified=f.run('verified-core'), records=f.run('records'), delta=f.run('delta');
  const search=f.run('search-base'), probe=f.run('search-probe'), held=f.run('held-probe'), cached=f.run('cached-probe');
  const heldWide=f.run('wide-held'), completedWide=f.run('wide-completed'), wideBoundary=f.run('wide-boundary');
  const cwd=f.run('cwd-owner'), descriptor=f.run('fd-owner'), unit=f.run('unit-owner');
  const young=f.run('young',2), boundary=f.run('exactly-three-days',3), recent=f.run('recent-write',4,1);
  symlinkSync(basename(latest),join(f.paths.runs,'latest'));
  const state=emptyState(), base=runRecord(search,'red');
  state.core.last_green=runRecord(verified);
  state.core.last_run={...base,search:{result:'held: waiting',at:base.at,probe_runs:[held]}};
  state.wide.records={commit:base.commit,at:base.at,run:records,delta:join(delta,'record.delta'),submitted:null,result:'waiting'};
  state.wide.last_run=runRecord(heldWide,'held');
  state.wide.last_completed={commit:base.commit,run:completedWide,coverage:{'compile-time':null}};
  state.wide.green_boundaries=[{commit:base.commit,run:wideBoundary,coverage:{interop:[JSON.stringify(['failed','winui-hello'])]}}];
  state.searching={part:'core',commit:base.commit,run:search,probes:{one:{base:base.commit,reverts:[],steps:[],verdict:'skip',failed:[],run:probe}}};
  state.probes=[{key:'cached',step:'build',verdict:'red',run:cached,at:base.at}];
  writeState(f.paths.state,state);
  const binary='/home/u/.cache/nts-full-check/runs/bench-abc123-1795762795298/nts';
  repo.commit({'docs/records/citations.md':'The run is **~/.cache/nts-full-check/runs/cited**.\n',
    'results/benchmarks/runs/2026-11-24-abc123-example.json':JSON.stringify({binary,version:`nts 0.0.0\n${binary}`})},'citations and provenance');
  writeFileSync(join(repo.root,'docs/records/citations.md'),'Dirty: `nts-full-check/runs/cited-obsolete/summary.json`');
  const live=liveRunRetention(repo.root,f.paths);
  f.openIssues(args=>{
    if(args.includes('number=1175'))return response({issue:{comments:page([{body:'See `~/.cache/nts-full-check/runs/wide-probe-*/summary.json`.'}])}});
    if(args.includes('cursor=more-issues'))return response({issues:page([{number:1175,body:'Discuss `nts-full-check/runs/*`',comments:page([],'more-comments')}])});
    return response({issues:page([],'more-issues')});
  });
  f.retention.citations=live.citations;
  f.retention.references=live.references;
  f.retention.assertUnused=run=>{
    if(run===cwd)throw Error('process 42 owns cwd');
    if(run===descriptor)throw Error('process 43 owns fd/3');
    if(run===unit)throw Error('unit example.service owns ExecStart argument');
  };
  const counted=f.count();
  assert.deepEqual(counted.removable.map(row=>row.path),[bench,obsolete]);
  const swept=sweep(counted.removable,f.cache,CLOCK);
  assert.match(swept[0]!,/swept .*bench-abc123.*uncited, unreferenced, unused and settled/);
  assert.match(swept[1]!,/swept .*cited-obsolete.*uncited, unreferenced, unused and settled/);
  const recounted=f.count(), lines=countLines(recounted).join('\n');
  assert.equal(recounted.verdict,'PASS');
  assert.equal(existsSync(obsolete),false);
  assert.equal(existsSync(bench),false);
  for(const [path,reason] of [[cited,'committed record'],[comment,'open issue #1175'],[latest,'target of latest'],
    [verified,'last green core run'],[records,'wide records run'],[delta,'wide records delta'],[search,'active culprit search'],[probe,'active culprit probe'],
    [heldWide,'last wide run'],[completedWide,'last completed wide run'],[wideBoundary,'wide fix-forward boundary'],
    [held,'held culprit search'],[cached,'cached culprit probe'],[cwd,'owns cwd'],[descriptor,'owns fd/3'],[unit,'owns ExecStart argument'],[recent,'changed within 3 days']] as const){
    assert.ok(existsSync(path),path);
    assert.ok(lines.split('\n').some(line=>line.includes(basename(path)+':')&&line.includes(reason)),lines);
  }
  for(const path of [young,boundary])assert.ok(existsSync(path)&&!lines.includes(basename(path)),lines);
  assert.ok(!lines.includes('obsolete'),lines);
  assert.ok(lstatSync(join(f.paths.runs,'latest')).isSymbolicLink());
  delete state.wide.last_completed;
  delete state.wide.green_boundaries;
  writeState(f.paths.state,state);
  assert.deepEqual(f.count().removable.map(row=>row.path),[wideBoundary,completedWide]);
});

test('the sweep rechecks age, citations, link, state, directory identity and owners before removal',t=>{
  for(const change of ['nested write','record','issue','latest','controller','owner','replacement','unreadable'] as const){
    const f=fixture(t), old=f.run('old');
    const counted=f.count();assert.equal(counted.removable.length,1);
    const facts=f.retention.citations(()=>[]);
    switch(change){
      case 'nested write': at(join(old,'summary.json'),0);break;
      case 'record': f.retention.citations=()=>({...facts,records:[/^old$/]});break;
      case 'issue': f.retention.citations=()=>({...facts,issues:[{number:1175,paths:[/^old$/]}]});break;
      case 'latest': symlinkSync(old,join(f.paths.runs,'latest'));break;
      case 'controller': f.retention.references=()=>new Map([['old','controller reference']]);break;
      case 'owner': f.retention.assertUnused=()=>{throw Error('active unit');};break;
      case 'replacement': renameSync(old,join(f.cache,'original'));f.run('old');break;
      case 'unreadable': f.retention.citations=()=>{throw Error('GitHub offline');};break;
    }
    assert.match(sweep(counted.removable,f.cache,CLOCK)[0]!,/^kept .*\/old:/,change);
    assert.equal(readFileSync(join(old,'summary.json'),'utf8'),'{}',change);
  }
});

test('the sweep reads citations once for the batch and rereads local references for each candidate',t=>{
  const f=fixture(t), old=f.run('old'), other=f.run('other');
  let citationReads=0, referenceReads=0, offline=false;
  f.retention.citations=()=>{
    citationReads++;
    if(offline)throw Error('GitHub offline');
    return {records:[],issues:[]};
  };
  f.retention.references=()=>{referenceReads++;return new Map();};
  const counted=f.count();
  assert.deepEqual(counted.removable.map(row=>row.path),[old,other]);
  assert.equal(citationReads,1);
  assert.equal(referenceReads,1);

  offline=true;
  const kept=sweep(counted.removable,f.cache,CLOCK);
  assert.deepEqual(kept.map(line=>line.split(': ').at(-1)),['GitHub offline','GitHub offline']);
  assert.equal(citationReads,2);
  assert.equal(referenceReads,1);
  assert.ok(existsSync(old)&&existsSync(other));

  offline=false;
  const swept=sweep(counted.removable,f.cache,CLOCK);
  assert.equal(swept.filter(line=>line.startsWith('swept ')).length,2);
  assert.equal(citationReads,3);
  assert.equal(referenceReads,3);
  assert.ok(!existsSync(old)&&!existsSync(other));
});

test('unknown citations, state and latest target withhold a removal grant and name the run',t=>{
  const f=fixture(t), old=f.run('old'), repo=scratchRepo(t,'retention-unknown');
  const live=liveRunRetention(repo.root,f.paths);
  const kept=(reason:RegExp)=>{
    const counted=f.count();
    assert.deepEqual(counted.removable,[]);
    assert.match(counted.notes.join('\n'),reason);
    assert.ok(existsSync(old));
  };
  f.retention.citations=live.citations;
  f.retention.references=live.references;
  const main=repo.git(['rev-parse','refs/heads/main']);
  repo.git(['update-ref','-d','refs/heads/main']);
  kept(/kept .*\/old: committed record citations unavailable/);
  repo.git(['update-ref','refs/heads/main',main]);
  kept(/kept .*\/old:.*ENOENT.*state.json/);
  writeState(f.paths.state,emptyState());
  f.openIssues(()=>{throw Error('gh offline');});
  kept(/kept .*\/old: open issue citations unavailable.*gh offline/);
  f.openIssues(()=>response({issues:page([])}));
  const link=join(f.paths.runs,'latest');symlinkSync('unknown-run',link);
  kept(/kept .*\/old:.*ENOENT.*latest/);
  unlinkSync(link);
  assert.equal(f.count().removable[0]?.path,old);
});

test('the sweep removes sealed run input directories without following symlinks',t=>{
  const f=fixture(t), run=f.run('sealed'), dir=join(run,'captured'), store=join(f.cache,'kept-store');
  mkdirSync(dir);mkdirSync(store);const precious=join(store,'keep');writeFileSync(precious,'keep');
  const link=join(dir,'store');symlinkSync(store,link);
  // Age the entry itself, leaving its destination entirely outside the walk.
  const old=new Date(NOW-4*DAY);
  lutimesSync(link,old,old);at(dir,4);at(run,4);
  chmodSync(dir,0o555);chmodSync(store,0o555);
  try{
    assert.match(sweep(f.count().removable,f.cache,CLOCK)[0]!,/^swept .*\/sealed/);
    assert.equal(existsSync(run),false);
    assert.equal(lstatSync(store).mode&0o777,0o555);
    assert.equal(readFileSync(precious,'utf8'),'keep');
  }finally{makeRemovable(f.cache);}
});

test('a cached mixed probe retains both subruns and releases them together',t=>{
  const f=fixture(t), root=f.run('core-probe-mixed-counts'), candidate=join(root,'candidate'), combined=join(root,'combined');
  mkdirSync(candidate);mkdirSync(combined);
  for(const name of ['summary.json','tooling.log','tooling-tests.raw.log']){
    const file=join(candidate,name);writeFileSync(file,name);at(file,4);
    const link=join(combined,name);symlinkSync('../candidate/'+name,link);
    const old=new Date(NOW-4*DAY);lutimesSync(link,old,old);
  }
  const counts=join(root,'native-counts.log');writeFileSync(counts,'count evidence');at(counts,4);
  at(candidate,4);at(combined,4);at(root,4);
  const state=emptyState();
  state.probes.push({key:'mixed',step:'tooling',run:combined,verdict:'red',at:'2026-11-20T11:00:00Z'});
  f.retention.references=()=>controllerRunReferences(state,f.paths.runs);
  f.run('unreferenced');
  assert.match(sweep(f.count().removable,f.cache,CLOCK)[0]!,/^swept .*\/unreferenced/);
  assert.equal(readFileSync(join(combined,'tooling.log'),'utf8'),'tooling.log');
  assert.equal(readFileSync(join(combined,'tooling-tests.raw.log'),'utf8'),'tooling-tests.raw.log');
  assert.equal(readFileSync(join(combined,'summary.json'),'utf8'),'summary.json');
  assert.equal(readFileSync(counts,'utf8'),'count evidence');
  state.probes=[];
  assert.match(sweep(f.count().removable,f.cache,CLOCK)[0]!,/^swept .*\/core-probe-mixed-counts/);
  assert.equal(existsSync(root),false);
});

test('settled records, finished searches and references outside the run root release their folders',()=>{
  const state=emptyState(), base=runRecord('/cache/nts-full-check/runs2/red','red');
  state.core.last_run={...base,search:{result:'explained',at:base.at,probe_runs:['/cache/nts-full-check/runs/old-probe']}};
  state.wide.records={commit:base.commit,at:base.at,run:'/cache/nts-full-check/runs/record',submitted:null,result:'landed',settled:base.at};
  assert.deepEqual([...controllerRunReferences(state,'/cache/nts-full-check/runs')],[]);
  assert.throws(()=>readOpenIssueTexts(()=>response({issues:page([],'same-cursor')})),/incomplete GitHub pagination/);
});

test('a pending benchmark record survives a sweep after a missed night and is released on landing', t => {
  const f = fixture(t), run = f.run('benchmark-awaiting-publication'), record = join(run, 'record.json');
  writeFileSync(record, '{}\n');
  at(record, 4); at(run, 4);
  const state = emptyState();
  const publication = { commit: 'a'.repeat(40), at: '2026-11-25T03:00:00Z', run, record, result: 'submitted',
    outcome: 'submitted' as const, submitted: 'b'.repeat(40), measured: true };
  state.bench_publication = publication;
  state.bench = { commit: 'c'.repeat(40), at: '2026-11-29T03:00:00Z', run: '', result: 'missed night', outcome: 'not-run', submitted: null, measured: false };
  writeState(f.paths.state, state);
  f.retention.references = () => controllerRunReferences(readState(f.paths.state), f.paths.runs);
  assert.deepEqual(sweep(f.count().removable,f.cache,CLOCK), []);
  assert.equal(readFileSync(record, 'utf8'), '{}\n');

  state.bench_publication = { ...publication, outcome: 'landed', settled: '2026-11-29T04:00:00Z' };
  writeState(f.paths.state, state);
  assert.match(sweep(f.count().removable,f.cache,CLOCK)[0]!, /^swept .*\/benchmark-awaiting-publication/);
  assert.equal(existsSync(record), false);
});
