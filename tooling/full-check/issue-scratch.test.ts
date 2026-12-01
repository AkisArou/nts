import assert from 'node:assert/strict';
import {existsSync,lstatSync,mkdirSync,readdirSync,readFileSync,renameSync,writeFileSync,utimesSync} from 'node:fs';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {test,type TestContext} from 'node:test';
import {durableRecord} from '../gate/durable-record.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {count,countLines,readKeep,sweep,type CountInput,type Keep} from './count.ts';
import {layout} from './layout.ts';
import {liveIssueScratch,parseStates,stateQuery,type Closer,type IssueScratchObservations,type IssueState,type Verified} from './issue-scratch.ts';
import {scratchMentions} from './keep.ts';
import {readOpenIssueTexts,type OpenIssueText} from './open-issues.ts';

const NOW=Date.parse('2026-11-29T12:00:00Z'),DAY=86_400_000;
const ROOT=fileURLToPath(new URL('../..',import.meta.url));
const KEEP:Record<string,Keep>={'nts-scratch':{kind:'issue-scratch',why:'issues',folders:{agent:{kind:'kept',why:'non-issue exception'}}}};
const closed=(days:number,kind:'issue'|'pull request'='issue',closer:Closer=null):IssueState=>({kind,open:false,closedAt:NOW-days*DAY,closer});
const LANDED='c'.repeat(40);
const opened=(kind:'issue'|'pull request'='issue'):IssueState=>({kind,open:true});
const at=(path:string,days:number)=>{const when=new Date(NOW-days*DAY);utimesSync(path,when,when);};

type Facts={main:Map<string,string>;branches:Map<string,string>;states:Map<number,IssueState>;texts:OpenIssueText[];
  inUse:Set<string>;verified:Map<string,Verified>;reverted:Map<string,string>;
  fail:{main?:string;branches?:string;states?:string;texts?:string;verified?:string;reverted?:string}};
function fixture(t:TestContext,open:number[]|{error:string}=[]){
  const cache=testScratch(t,'issue-scratch');
  const facts:Facts={main:new Map(),branches:new Map(),states:new Map(),texts:[],inUse:new Set(),verified:new Map(),reverted:new Map(),fail:{}};
  const reads={texts:0,states:0};
  const folder=(name:string,contentDays=10,days=contentDays)=>{
    const path=join(cache,name),file=join(path,'raw.json');
    mkdirSync(path,{recursive:true});writeFileSync(file,'{}');at(file,contentDays);at(path,days);return path;
  };
  const observe:IssueScratchObservations={
    main:()=>{if(facts.fail.main)throw Error(facts.fail.main);return facts.main;},
    branches:()=>{if(facts.fail.branches)throw Error(facts.fail.branches);return facts.branches;},
    states:numbers=>{reads.states++;if(facts.fail.states)throw Error(facts.fail.states);
      return new Map(numbers.map(n=>[n,facts.states.get(n)??{error:`no issue or pull request #${n}`}]));},
    verified:commit=>{if(facts.fail.verified)throw Error(facts.fail.verified);return facts.verified.get(commit)??{contained:false};},
    reverted:commit=>{if(facts.fail.reverted)throw Error(facts.fail.reverted);return facts.reverted.get(commit)??null;},
    assertUnused:path=>{if(facts.inUse.has(path))throw Error('process 42 owns cwd');},
  };
  const input:CountInput={plan:'',local:[],remote:[],pulls:[],issues:open,worktrees:[],shared:ROOT,cache,root:ROOT,main:null,verified:null,
    slices:[],activeUnits:[],now:NOW,issueScratch:observe,
    readOpenIssues:()=>{reads.texts++;if(facts.fail.texts)throw Error(facts.fail.texts);return facts.texts;}};
  return {cache,facts,reads,folder,input,count:()=>count(input,KEEP)};
}
const text=(result:ReturnType<typeof count>)=>countLines(result).join('\n');
const named=(result:ReturnType<typeof count>,folder:string,reason:string|RegExp)=>
  [...result.notes,...(result.notices??[])].some(line=>line.includes(`~/.cache/${folder}:`)&&(typeof reason==='string'?line.includes(reason):reason.test(line)));

test('a closed, settled, uncited issue folder is removed and no longer reported',t=>{
  const f=fixture(t);
  const issue=f.folder('nts-scratch/90700'),legacy=f.folder('nts-90701-scratch'),pull=f.folder('nts-scratch/90702');
  f.facts.states.set(90700,closed(4));f.facts.states.set(90701,closed(5));f.facts.states.set(90702,closed(4,'pull request'));
  const counted=f.count();
  assert.deepEqual(counted.removable.map(row=>row.path).sort(),[issue,pull,legacy].sort());
  assert.equal(counted.verdict,'FAIL');
  assert.ok(counted.red.some(line=>line.includes('nts-scratch/90702: pull request #90702 closed 4.0 days ago')),text(counted));
  const swept=sweep(counted.removable,f.cache);
  assert.equal(swept.filter(line=>/^swept .*: issue #9070[01]|^swept .*pull request #90702/.test(line)&&line.includes('uncited, settled and unused')).length,3,swept.join('\n'));
  for(const path of [issue,legacy,pull])assert.equal(existsSync(path),false,path);
  const recounted=count(f.input,{...KEEP,'nts-full-check':readKeep()['nts-full-check']!});
  assert.equal(recounted.verdict,'PASS',text(recounted));
  assert.ok(!/nts-scratch\/9070[02]|nts-90701-scratch/.test(text(recounted)),text(recounted));
});

test('an open issue body keeps a closed folder cited through a nested file, while its uncited sibling leaves a receipt',t=>{
  const f=fixture(t,[1051]);
  const cited=f.folder('nts-scratch/832'),uncited=f.folder('nts-scratch/833');
  const sub=join(cited,'sub'),proof=join(sub,'file.json');
  mkdirSync(sub);writeFileSync(proof,'{"rows":60}');
  for(const path of [proof,sub,cited])at(path,10);
  for(const n of [832,833])f.facts.states.set(n,closed(5));
  f.input.readOpenIssues=()=>readOpenIssueTexts(()=>JSON.stringify({data:{repository:{issues:{
    nodes:[{number:1051,body:'The reviewer fixture (60 rows; ~/.cache/nts-scratch/832/sub/file.json) has 30 lexical controls.',
      comments:{nodes:[],pageInfo:{hasNextPage:false,endCursor:null}}}],
    pageInfo:{hasNextPage:false,endCursor:null},
  }}}}));

  const counted=f.count();
  assert.ok(named(counted,'nts-scratch/832','mentioned by open issue #1051'),text(counted));
  assert.deepEqual(counted.removable.map(row=>row.path),[uncited]);
  const [line]=sweep(counted.removable,f.cache);
  assert.equal(readFileSync(proof,'utf8'),'{"rows":60}');
  assert.equal(existsSync(uncited),false);

  const receipts=layout(f.cache).issueScratchReceipts,files=readdirSync(receipts);
  assert.equal(files.length,1);
  const file=join(receipts,files[0]!);
  const {authorizedAt,removedAt,...receipt}=JSON.parse(readFileSync(file,'utf8'));
  assert.deepEqual(receipt,{
    version:1,path:uncited,issue:833,
    state:{kind:'issue',open:false,closedAt:new Date(NOW-5*DAY).toISOString(),closer:null},
    citations:'uncited',reason:'issue #833 closed 5.0 days ago; uncited, settled and unused',
    actor:{uid:process.getuid?.(),pid:process.pid},
  });
  assert.ok(Date.parse(removedAt)>=Date.parse(authorizedAt),'the receipt was completed');
  assert.ok(line?.includes(`receipt ${file}`),line??'missing sweep log');
});

test('an issue scratch folder stays intact if the sweep cannot write its removal receipt',t=>{
  const f=fixture(t),path=f.folder('nts-scratch/834');
  f.facts.states.set(834,closed(5));
  const counted=f.count();
  assert.deepEqual(counted.removable.map(row=>row.path),[path]);
  const service=layout(f.cache);
  mkdirSync(service.home);writeFileSync(service.issueScratchReceipts,'occupied');
  const [line]=sweep(counted.removable,f.cache);
  assert.match(line!,/^kept ~\/\.cache\/nts-scratch\/834: could not write removal receipt /);
  assert.equal(readFileSync(join(path,'raw.json'),'utf8'),'{}');
  assert.equal(readFileSync(service.issueScratchReceipts,'utf8'),'occupied');
});

test('every kept issue folder is named with its reason',t=>{
  const f=fixture(t,[90710]);
  const gh=(args:string[])=>{
    if(args.includes('number=91176'))return JSON.stringify({data:{repository:{issue:{comments:{nodes:[{body:'raw in nts-scratch/90714 too'}],pageInfo:{hasNextPage:false,endCursor:null}}}}}});
    return JSON.stringify({data:{repository:{issues:{pageInfo:{hasNextPage:false,endCursor:null},nodes:[
      {number:91175,body:'see ~/.cache/nts-scratch/90713/raw.json',comments:{nodes:[],pageInfo:{hasNextPage:false,endCursor:null}}},
      {number:91176,body:'no path here',comments:{nodes:[],pageInfo:{hasNextPage:true,endCursor:'c1'}}}]}}}});
  };
  f.facts.texts=readOpenIssueTexts(gh);
  const paths=Object.fromEntries([90710,90711,90712,90713,90714,90715,90716,90717,90718,90719,90720,90721].map(n=>[n,f.folder(`nts-scratch/${n}`)]));
  f.facts.main.set('nts-scratch/90711','cited on main by tests/refusals/x/src/main.ts:2');
  f.facts.branches.set('nts-scratch/90712','cited by branch 91200-trial of open issue #91200 in docs/records/x.md:3');
  for(const n of [90711,90712,90713,90714,90719,90720])f.facts.states.set(n,closed(9));
  f.facts.states.set(90715,opened());f.facts.states.set(90716,closed(1));f.facts.states.set(90717,opened('pull request'));
  f.facts.states.set(90721,{error:'pull request state CLOSED without its closing event'});
  f.folder('nts-scratch/90719',1,9);f.facts.inUse.add(paths[90720]!);
  const counted=f.count(),all=text(counted);
  assert.deepEqual(counted.removable,[],all);
  assert.ok((counted.notices??[]).some(line=>line.includes('whose issue is open: nts-scratch/90710')),all);
  for(const [n,reason] of [[90711,'cited on main by tests/refusals/x/src/main.ts:2'],[90712,'cited by branch 91200-trial of open issue #91200'],
    [90713,'mentioned by open issue #91175'],[90714,'mentioned by open issue #91176'],[90715,'issue #90715 is open'],
    [90716,'issue #90716 closed 1.0 days ago; removed 3 days after the close'],[90717,'pull request #90717 is open'],
    [90718,'state of #90718 unknown (no issue or pull request #90718)'],[90719,'an entry changed within 3 days'],[90720,'process 42 owns cwd'],
    [90721,'state of #90721 unknown']] as const)assert.ok(named(counted,`nts-scratch/${n}`,reason),`${n}: ${reason}\n${all}`);
  assert.equal(counted.verdict,'INSTRUMENT','an unknown state is a note');
  assert.deepEqual(sweep(counted.removable,f.cache),[]);
  for(const path of Object.values(paths))assert.ok(existsSync(path),path);
});

test('the three-day window is strict on the close and on the folder\'s own time',t=>{
  const f=fixture(t),edge=f.folder('nts-scratch/90730'),fresh=f.folder('nts-scratch/90731',10,2);
  f.facts.states.set(90730,closed(3));f.facts.states.set(90731,closed(9));
  const counted=f.count();
  assert.deepEqual(counted.removable,[]);
  assert.ok(named(counted,'nts-scratch/90730','closed 3.0 days ago; removed 3 days after the close'));
  assert.ok(named(counted,'nts-scratch/90731','an entry changed within 3 days'));
  assert.ok(existsSync(edge)&&existsSync(fresh));
});

test('an unreadable source keeps every closed issue folder as a note',t=>{
  for(const fail of [{open:{error:'gh offline'}},{main:'accepted main unreadable'},{branches:'git merge-base: unrelated'},
    {texts:'open issue citations unavailable (gh offline)'},{states:'GitHub error: rate limited'}] as const){
    const f=fixture(t,'open' in fail?fail.open:[]),path=f.folder('nts-scratch/90740');
    f.facts.states.set(90740,closed(9));
    if(!('open' in fail))Object.assign(f.facts.fail,fail);
    const counted=f.count(),reason=Object.values(fail)[0]!;
    const shown=typeof reason==='string'?reason:reason.error;
    assert.deepEqual(counted.removable,[],shown);
    assert.equal(counted.verdict,'INSTRUMENT',shown);
    assert.ok(counted.notes.some(line=>line.includes('kept ~/.cache/nts-scratch/90740: retention not counted')&&line.includes(shown)),counted.notes.join('\n'));
    assert.ok(existsSync(path));
  }
  const f=fixture(t),path=f.folder('nts-scratch/90741');
  delete f.input.issueScratch;
  assert.ok(f.count().notes.some(line=>line.includes('nts-scratch/90741')&&line.includes('observations unavailable')));
  assert.ok(existsSync(path));
});

test('a citation keeps exactly the folder it names, by either form',t=>{
  assert.deepEqual(scratchMentions(['nts-91037-scratch','nts-191037-scratch/raw','nts-scratch/909000','~/.cache/nts-scratch/90900/raw.json',
    'xnts-scratch/5','nts-scratch/17jun','nts-scratch/018','nts-12-scratchy','see nts-scratch/19.'].join('\n')),
  [{folder:'nts-91037-scratch',line:1},{folder:'nts-191037-scratch',line:2},{folder:'nts-scratch/909000',line:3},{folder:'nts-scratch/90900',line:4},{folder:'nts-scratch/19',line:9}]);
  const f=fixture(t);
  const folders=['nts-scratch/90900','nts-90900-scratch','nts-scratch/91037','nts-91037-scratch','nts-scratch/909000'].map(name=>[name,f.folder(name)] as const);
  for(const n of [90900,91037,909000])f.facts.states.set(n,closed(9));
  f.facts.texts=[{number:91300,text:'nts-scratch/90900 nts-191037-scratch nts-91037-scratch nts-scratch/9090000'}];
  const counted=f.count(),removed=new Set(counted.removable.map(row=>row.path));
  assert.ok(named(counted,'nts-scratch/90900','mentioned by open issue #91300'));
  assert.ok(named(counted,'nts-91037-scratch','mentioned by open issue #91300'));
  for(const [name,path] of folders)assert.equal(removed.has(path),['nts-90900-scratch','nts-scratch/91037','nts-scratch/909000'].includes(name),name);
});

test('the sweep reads every guard again just before each removal',t=>{
  const changes=['reopened','reopened by text','reclosed','unknown','main','branch','issue text','texts unreadable',
    'nested write','nested write during receipt','in use','in use during receipt','replaced',
    'landed, not verified','verified unreadable'] as const;
  for(const change of changes){
    const f=fixture(t),path=f.folder('nts-scratch/90750'),raw=join(path,'raw.json');
    f.facts.states.set(90750,closed(9));
    const counted=f.count();
    assert.equal(counted.removable.length,1,change);
    const rewrite=()=>{writeFileSync(raw,'{"fresh":true}');at(raw,0);};
    const use=()=>f.facts.inUse.add(path);
    let duringReceipt:(()=>void)|undefined;
    switch(change){
      case 'reopened': f.facts.states.set(90750,opened());break;
      case 'reopened by text': f.facts.texts=[{number:90750,text:'reopened'}];break;
      case 'reclosed': f.facts.states.set(90750,closed(1));break;
      case 'unknown': f.facts.fail.states='GitHub error: rate limited';break;
      case 'main': f.facts.main.set('nts-scratch/90750','cited on main by docs/records/new.md:1');break;
      case 'branch': f.facts.branches.set('nts-scratch/90750','cited by branch 91200-trial of open issue #91200 in docs/records/x.md:1');break;
      case 'issue text': f.facts.texts=[{number:91200,text:'compares against ~/.cache/nts-scratch/90750/sub/file.json'}];break;
      case 'texts unreadable': f.facts.fail.texts='open issue citations unavailable (gh offline)';break;
      case 'nested write': rewrite();break;
      case 'nested write during receipt': duringReceipt=rewrite;break;
      case 'in use': use();break;
      case 'in use during receipt': duringReceipt=use;break;
      case 'replaced': renameSync(path,join(f.cache,'original'));f.folder('nts-scratch/90750');break;
      case 'landed, not verified': f.facts.states.set(90750,closed(9,'issue',LANDED));break;
      case 'verified unreadable': f.facts.states.set(90750,closed(9,'issue',LANDED));f.facts.verified.set(LANDED,{contained:true,since:NOW-9*DAY});f.facts.fail.verified='git rev-parse: verified is gone';break;
    }
    const root=lstatSync(path),changeDuringPublication=duringReceipt;
    let receiptPath:string|undefined;
    const [line]=sweep(counted.removable,f.cache,changeDuringPublication && ((file,record)=>{
      durableRecord(file,record);
      if(receiptPath===undefined){
        receiptPath=file;
        changeDuringPublication();
      }
    }));
    assert.match(line!,/^kept ~\/\.cache\/nts-scratch\/90750: /,change);
    assert.ok(existsSync(raw),change);
    if(changeDuringPublication){
      const current=lstatSync(path);
      assert.deepEqual([current.dev,current.ino,current.mtimeMs],[root.dev,root.ino,root.mtimeMs],change);
      assert.ok(receiptPath,change);
      assert.equal(JSON.parse(readFileSync(receiptPath,'utf8')).removedAt,null,change);
    }
    if(change==='nested write during receipt'){
      assert.match(line!,/an entry changed within 3 days/);
      assert.equal(readFileSync(raw,'utf8'),'{"fresh":true}');
    }
    if(change==='in use during receipt')assert.match(line!,/process 42 owns cwd/);
  }
});

test('the count and the sweep each read the open issues once, for every kind',t=>{
  const f=fixture(t),runs=layout(f.cache).runs,run=join(runs,'old-run');
  mkdirSync(run,{recursive:true});writeFileSync(join(run,'summary.json'),'{}');at(join(run,'summary.json'),9);at(run,9);
  let runCitations=0;
  f.input.fullCheckRuns={citations:openIssues=>{runCitations++;openIssues();return {records:[],issues:[]};},references:()=>new Map(),assertUnused:()=>{}};
  for(const n of [90760,90761])f.facts.states.set(n,closed(9)),f.folder(`nts-scratch/${n}`);
  const counted=count(f.input,{...KEEP,'nts-full-check':readKeep()['nts-full-check']!});
  assert.equal(counted.removable.length,3,text(counted));
  assert.equal(f.reads.texts,1,'one count-time read for both kinds');assert.equal(f.reads.states,1,'one batched state read');
  const swept=sweep(counted.removable,f.cache);
  assert.equal(swept.filter(line=>line.startsWith('swept ')).length,3,swept.join('\n'));
  assert.equal(f.reads.texts,2,'one sweep-time read for both kinds and every folder');
  assert.equal(runCitations,2);assert.equal(f.reads.states,3,'each removal reads its state again');
});

test('main and open branches are read from commits, never from working edits',t=>{
  const repo=scratchRepo(t,'issue-scratch-citations'),live=liveIssueScratch(repo.root);
  assert.deepEqual([...live.main()],[]);
  repo.commit({'tests/refusals/x/src/main.ts':'// one\n// ~/.cache/nts-scratch/90900/boundary/\n','docs/records/r.md':'nts-91037-scratch\n'},'main citations');
  writeFileSync(join(repo.root,'docs/records/r.md'),'dirty nts-scratch/901\n');
  assert.deepEqual([...live.main()],[['nts-91037-scratch','cited on main by docs/records/r.md:1'],['nts-scratch/90900','cited on main by tests/refusals/x/src/main.ts:2']]);
  repo.git(['checkout','-q','--','docs/records/r.md']);
  repo.git(['switch','-qc','91200-memory-trial']);
  repo.commit({'docs/records/trial.md':'# Trial\n\ncompares with ~/.cache/nts-scratch/91144/raw/\n'},'trial record');
  repo.git(['switch','-qc','91201']);repo.commit({'docs/records/other.md':'nts-scratch/91145\n'},'closed task record');
  repo.git(['switch','-qc','notes/91202']);repo.commit({'docs/records/notes.md':'nts-scratch/91146\n'},'not a task branch');
  repo.git(['switch','-q','main']);
  assert.deepEqual([...live.branches([91200,91202])],[['nts-scratch/91144','cited by branch 91200-memory-trial of open issue #91200 in docs/records/trial.md:3']]);
  assert.deepEqual([...live.branches([])],[]);
  assert.ok(!live.main().has('nts-scratch/91144'),'a branch citation is not on main');
  repo.git(['update-ref','-d','refs/heads/main']);
  assert.throws(()=>live.main(),/accepted main unreadable/);
  assert.throws(()=>live.branches([91200]),/git rev-parse/);
});

test('a closed, aged folder cited only by an open issue\'s branch is kept, and the notice names the branch',t=>{
  const repo=scratchRepo(t,'issue-scratch-branch'),live=liveIssueScratch(repo.root);
  repo.git(['switch','-qc','91200-memory-trial']);
  repo.commit({'docs/records/trial.md':'compares with ~/.cache/nts-scratch/91144/raw/\n'},'trial record');
  repo.git(['switch','-q','main']);
  const f=fixture(t);
  f.input.issueScratch={...live,states:numbers=>new Map(numbers.map(n=>[n,closed(9)])),assertUnused:()=>{}};
  f.facts.texts=[{number:91200,text:'second memory trial'}];
  const path=f.folder('nts-scratch/91144'),other=f.folder('nts-scratch/91143');
  const counted=f.count();
  assert.deepEqual(counted.removable.map(row=>row.path),[other]);
  assert.ok(named(counted,'nts-scratch/91144','cited by branch 91200-memory-trial of open issue #91200 in docs/records/trial.md:1'),text(counted));
  f.facts.texts=[];
  assert.deepEqual(f.count().removable.map(row=>row.path),[other,path],'the branch cites only while its issue is open');
});

test('an issue a landed commit closed waits for verified, and its three days start when verified first contained it',t=>{
  const f=fixture(t),sha=LANDED.slice(0,12);
  const unverified=f.folder('nts-scratch/90770'),aged=f.folder('nts-scratch/90771'),recent=f.folder('nts-scratch/90772'),byHand=f.folder('nts-scratch/90773');
  const later='d'.repeat(40),unresolved=f.folder('nts-scratch/90774');
  f.facts.states.set(90770,closed(5,'issue',LANDED));
  f.facts.states.set(90771,closed(9,'issue',later));f.facts.verified.set(later,{contained:true,since:NOW-4*DAY});
  f.facts.states.set(90772,closed(9,'issue','e'.repeat(40)));f.facts.verified.set('e'.repeat(40),{contained:true,since:NOW-DAY});
  f.facts.states.set(90773,closed(5));
  f.facts.states.set(90774,closed(9,'issue',{error:'closer ProjectV2 names no commit'}));
  const counted=f.count();
  assert.deepEqual(counted.removable.map(row=>row.path).sort(),[aged,byHand].sort());
  assert.ok(named(counted,'nts-scratch/90770',`issue #90770 closed 5.0 days ago; landed as ${sha}, not yet verified`),text(counted));
  assert.ok(named(counted,'nts-scratch/90772','verified 1.0 days ago; removed 3 days after verified contained it'),text(counted));
  assert.ok(named(counted,'nts-scratch/90774','closer of #90774 unresolved (closer ProjectV2 names no commit)'),text(counted));
  assert.ok(counted.red.some(line=>line.includes('nts-scratch/90771: issue #90771 closed 9.0 days ago; landed as dddddddddddd, verified 4.0 days ago')),text(counted));
  assert.equal(counted.verdict,'FAIL');
  f.facts.verified.set(LANDED,{contained:true,since:NOW-4*DAY});
  assert.ok(f.count().removable.some(row=>row.path===unverified),'the same commit, verified for over three days, frees its folder');
  f.facts.fail.verified='git rev-parse: verified is gone';
  const blind=f.count();
  assert.deepEqual(blind.removable.map(row=>row.path),[byHand],'only a close by hand is decided without verified');
  assert.equal(blind.verdict,'FAIL');
  for(const n of [90770,90771,90772])assert.ok(blind.notes.some(line=>line.includes(`nts-scratch/${n}: #${n} landed as`)&&line.includes('verified containment unknown (git rev-parse: verified is gone)')),blind.notes.join('\n'));
  delete f.facts.fail.verified;f.facts.states.delete(90773);
  const notes=f.count().notes.join('\n');
  assert.match(notes,/nts-scratch\/90774: closer of #90774 unresolved/,'an unresolved closer is a note');
  for(const path of [unverified,aged,recent,byHand,unresolved])assert.ok(existsSync(path));
});

test('a landed commit main has reverted keeps its folder, whatever verified says',t=>{
  const f=fixture(t),path=f.folder('nts-scratch/90790'),revert='a'.repeat(40);
  f.facts.states.set(90790,closed(9,'issue',LANDED));f.facts.verified.set(LANDED,{contained:true,since:NOW-5*DAY});
  assert.equal(f.count().removable[0]?.path,path);
  f.facts.reverted.set(LANDED,revert);
  const counted=f.count();
  assert.deepEqual(counted.removable,[]);
  assert.ok(named(counted,'nts-scratch/90790',`landed as ${LANDED.slice(0,12)}, reverted on main by aaaaaaaaaaaa`),text(counted));
  f.facts.reverted.clear();f.facts.fail.reverted='git log: main is gone';
  assert.ok(f.count().notes.some(line=>line.includes('nts-scratch/90790')&&line.includes('its revert on main unknown (git log: main is gone)')));
  delete f.facts.fail.reverted;
  const again=f.count();f.facts.reverted.set(LANDED,revert);
  assert.match(sweep(again.removable,f.cache)[0]!,/^kept .*90790: .*reverted on main by aaaaaaaaaaaa/,'the sweep reads the revert again');
  assert.ok(existsSync(path));
});

test('verified containment is read from the verified ref\'s reflog, the full check\'s record of each advance',t=>{
  const repo=scratchRepo(t,'issue-scratch-verified'),live=liveIssueScratch(repo.root);
  const first=repo.commit({'a.txt':'a\n'},'first'),landed=repo.commit({'b.txt':'b\n'},'landing of #90780'),after=repo.commit({'c.txt':'c\n'},'after');
  assert.throws(()=>live.verified(landed),/git rev-parse/,'no verified ref is unreadable, never unverified');
  const advance=(commit:string,day:number)=>{
    repo.env.GIT_COMMITTER_DATE=`${Math.floor((NOW-day*DAY)/1000)} +0000`;
    repo.git(['update-ref','-m','full check: the core is green','refs/heads/verified',commit]);
  };
  advance(first,6);
  assert.deepEqual(live.verified(landed),{contained:false});
  advance(landed,4);advance(after,2);
  assert.deepEqual(live.verified(landed),{contained:true,since:NOW-4*DAY});
  assert.deepEqual(live.verified(first),{contained:true,since:NOW-6*DAY},'a reflog that ends still containing it gives its oldest entry');
  assert.throws(()=>live.verified('f'.repeat(40)),/git merge-base/,'a closer Git cannot resolve is unknown');
  repo.git(['reflog','expire','--expire=all','refs/heads/verified']);
  assert.throws(()=>live.verified(landed),/verified reflog does not end at verified/);
  assert.equal(live.reverted(landed),null);
  const revert=repo.commit({'b.txt':null},`Revert "landing of #90780"\n\nThis reverts commit ${landed}.`);
  assert.equal(live.reverted(landed),revert);
  assert.equal(live.reverted(first),null,'a revert names exactly its commit');
  const merge=repo.commit({'c.txt':null},`Revert "after"\n\nThis reverts commit ${after}, reversing\nchanges made to ${first}.`);
  assert.equal(live.reverted(after),merge,'git revert -m 1 names the commit with a comma');
  advance(merge,5);
  const f=fixture(t),path=f.folder('nts-scratch/90781');
  f.input.issueScratch={...live,states:numbers=>new Map(numbers.map(n=>[n,closed(9,'issue',after)])),assertUnused:()=>{}};
  const counted=f.count();
  assert.deepEqual(counted.removable,[],text(counted));
  assert.ok(named(counted,'nts-scratch/90781',`landed as ${after.slice(0,12)}, reverted on main by ${merge.slice(0,12)}`),text(counted));
  assert.ok(existsSync(path));
  repo.commit({'d.txt':'d\n'},`Mentions This reverts commit ${first}x in prose`);
  assert.equal(live.reverted(first),null,'a mention that is not the revert line is not a revert');
});

test('GitHub states: issues and pull requests by their last closing event, unknown only by name',()=>{
  const event=(type:string,day:number)=>({nodes:[{__typename:type,createdAt:new Date(NOW-day*DAY).toISOString()}]});
  const body=JSON.stringify({data:{repository:{
    n1:{__typename:'Issue',state:'CLOSED',timelineItems:{nodes:[{...event('ClosedEvent',5).nodes[0],closer:null}]}},
    n8:{__typename:'Issue',state:'CLOSED',timelineItems:{nodes:[{...event('ClosedEvent',5).nodes[0],closer:{__typename:'Commit',oid:LANDED}}]}},
    n9:{__typename:'Issue',state:'CLOSED',timelineItems:{nodes:[{...event('ClosedEvent',5).nodes[0],closer:{__typename:'PullRequest',mergeCommit:{oid:LANDED}}}]}},
    n10:{__typename:'Issue',state:'CLOSED',timelineItems:event('ClosedEvent',5)},
    n2:{__typename:'Issue',state:'OPEN',timelineItems:event('ReopenedEvent',1)},
    n3:{__typename:'Issue',state:'CLOSED',timelineItems:event('ReopenedEvent',1)},
    n4:{__typename:'PullRequest',state:'MERGED',mergeCommit:{oid:LANDED},timelineItems:event('MergedEvent',4)},
    n5:{__typename:'PullRequest',state:'CLOSED',timelineItems:event('ClosedEvent',6)},
    n6:{__typename:'PullRequest',state:'OPEN',timelineItems:{nodes:[]}},
    n7:null}},errors:[{type:'NOT_FOUND',path:['repository','n7'],message:'Could not resolve'}]});
  assert.deepEqual([...parseStates([1,2,3,4,5,6,7,8,9,10],body)],[
    [1,closed(5)],[2,opened()],[3,{error:'issue state CLOSED without its closing event'}],[4,closed(4,'pull request',LANDED)],
    [5,closed(6,'pull request')],[6,opened('pull request')],[7,{error:'no issue or pull request #7'}],
    [8,closed(5,'issue',LANDED)],[9,closed(5,'issue',LANDED)],[10,closed(5,'issue',{error:'close event without its closer'})]]);
  assert.throws(()=>parseStates([1],JSON.stringify({data:{repository:{n1:null}},errors:[{type:'RATE_LIMITED',path:['repository','n1']}]})),/GitHub error/);
  assert.throws(()=>parseStates([1],JSON.stringify({errors:[{type:'FORBIDDEN'}]})),/incomplete GitHub response/);
  const query=stateQuery([925]);
  assert.match(query,/n925: issueOrPullRequest\(number:925\)/);
  assert.doesNotMatch(/\.\.\. on Issue \{[^\n]*/.exec(query)![0],/MergedEvent/,'GitHub refuses a MergedEvent fragment on an issue\'s timeline');
});
