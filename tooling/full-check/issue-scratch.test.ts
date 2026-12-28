import assert from 'node:assert/strict';
import {chmodSync,closeSync,existsSync,linkSync,rmdirSync,lstatSync,lutimesSync,mkdirSync,openSync,readdirSync,readFileSync,readSync,renameSync,rmSync,symlinkSync,writeFileSync,utimesSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {dirname,join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {test,type TestContext} from 'node:test';
import {durableRecord} from '../gate/durable-record.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {count,countLines,readKeep,sweep,type CountInput,type Keep} from './count.ts';
import {layout} from './layout.ts';
import {cargoTag,classifyHead,emittedHeaders,planBuildOutput,removeBuildOutput,type Output} from './build-output.ts';
import {ANNOUNCED_MS,citedPaths,judgeIssueScratch,liveAnnouncements,liveIssueScratch,parseStates,stateQuery,type Closer,type IssueScratchObservations,type IssueState,type ScratchCitations,type Verified} from './issue-scratch.ts';
import {citationTokens,readLinkedRecords,scratchMentions,textSpellings} from './keep.ts';
import {acceptedRevision} from '../gate/accepted-revision-data.ts';
import {readOpenIssueTexts,type OpenIssueText} from './open-issues.ts';
import {countOnce} from './service.ts';

const NOW=Date.parse('2026-11-29T12:00:00Z'),DAY=86_400_000;
/** The owned wall clock, a second later at every read; `observe` sees the tree at each read. */
const ticking=(observe=()=>{})=>{let at=NOW;return {wallNow:()=>{observe();return at+=1000;}};};
const ROOT=fileURLToPath(new URL('../..',import.meta.url));
const KEEP:Record<string,Keep>={'nts-scratch':{kind:'issue-scratch',why:'issues',folders:{agent:{kind:'kept',why:'non-issue exception'}}}};
const closed=(days:number,kind:'issue'|'pull request'='issue',closer:Closer=null):IssueState=>({kind,open:false,closedAt:NOW-days*DAY,closer});
const LANDED='c'.repeat(40);
const opened=(kind:'issue'|'pull request'='issue'):IssueState=>({kind,open:true});
const at=(path:string,days:number)=>{const when=new Date(NOW-days*DAY);utimesSync(path,when,when);};

/** Citations as the observations give them: each folder's reason and its citing texts. */
const citing=(reasons:Map<string,string>,texts:Map<string,string[]>)=>new Map([...reasons].map(([folder,why])=>
  [folder,{why,texts:()=>(texts.get(folder)??[]).map(text=>({where:why,text}))}] as const));
type Facts={main:Map<string,string>;mainTexts:Map<string,string[]>;branches:Map<string,string>;states:Map<number,IssueState>;texts:OpenIssueText[];
  inUse:Set<string>;verified:Map<string,Verified>;reverted:Map<string,string>;
  fail:{main?:string;branches?:string;states?:string;texts?:string;verified?:string;reverted?:string}};
function fixture(t:TestContext,open:number[]|{error:string}=[]){
  const cache=testScratch(t,'issue-scratch');
  const facts:Facts={main:new Map(),mainTexts:new Map(),branches:new Map(),states:new Map(),texts:[],inUse:new Set(),verified:new Map(),reverted:new Map(),fail:{}};
  const reads={texts:0,states:0};
  const folder=(name:string,contentDays=10,days=contentDays)=>{
    const path=join(cache,name),file=join(path,'raw.json');
    mkdirSync(path,{recursive:true});writeFileSync(file,'{}');at(file,contentDays);at(path,days);return path;
  };
  const observe:IssueScratchObservations={
    main:()=>{if(facts.fail.main)throw Error(facts.fail.main);return citing(facts.main,facts.mainTexts);},
    branches:()=>{if(facts.fail.branches)throw Error(facts.fail.branches);return citing(facts.branches,new Map());},
    states:numbers=>{reads.states++;if(facts.fail.states)throw Error(facts.fail.states);
      return new Map(numbers.map(n=>[n,facts.states.get(n)??{error:`no issue or pull request #${n}`}]));},
    verified:commit=>{if(facts.fail.verified)throw Error(facts.fail.verified);return facts.verified.get(commit)??{contained:false};},
    reverted:commit=>{if(facts.fail.reverted)throw Error(facts.fail.reverted);return facts.reverted.get(commit)??null;},
    assertUnused:path=>{if(facts.inUse.has(path))throw Error('process 42 owns cwd');},
  };
  const input:CountInput={plan:'',local:[],remote:[],pulls:[],issues:open,worktrees:[],shared:ROOT,cache,root:ROOT,main:null,verified:null,
    slices:[],activeUnits:[],now:NOW,issueScratch:observe,pruneAnnouncements:liveAnnouncements(layout(cache).issueScratchAnnounced),
    readOpenIssues:()=>{reads.texts++;if(facts.fail.texts)throw Error(facts.fail.texts);return facts.texts;}};
  // A published count an announcement's wait before this one: what it names, this count's sweep may prune.
  const announce=()=>{const result=count({...input,now:NOW-ANNOUNCED_MS},KEEP);result.announce?.({at:NOW-ANNOUNCED_MS,lines:[...result.red,...result.notes]});return result;};
  return {cache,facts,reads,folder,input,announce,count:()=>count(input,KEEP)};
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
  const swept=sweep(counted.removable,f.cache,ticking());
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
  const present:boolean[]=[];
  const [line]=sweep(counted.removable,f.cache,ticking(()=>present.push(existsSync(uncited))));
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
  // Each stamp is its own read of the owned clock: the authorization before the removal, the removal time after it.
  assert.deepEqual([authorizedAt,removedAt],[new Date(NOW+1000).toISOString(),new Date(NOW+2000).toISOString()]);
  assert.deepEqual(present,[true,false],'authorized while the folder stood, stamped removed once it was gone');
  assert.ok(line?.includes(`receipt ${file}`),line??'missing sweep log');
});

test('an issue scratch folder stays intact if the sweep cannot write its removal receipt',t=>{
  const f=fixture(t),path=f.folder('nts-scratch/834');
  f.facts.states.set(834,closed(5));
  const counted=f.count();
  assert.deepEqual(counted.removable.map(row=>row.path),[path]);
  const service=layout(f.cache);
  mkdirSync(service.home);writeFileSync(service.issueScratchReceipts,'occupied');
  const [line]=sweep(counted.removable,f.cache,ticking());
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
  assert.deepEqual(sweep(counted.removable,f.cache,ticking()),[]);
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
    const [line]=sweep(counted.removable,f.cache,ticking(),changeDuringPublication && ((file,record)=>{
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
  const swept=sweep(counted.removable,f.cache,ticking());
  assert.equal(swept.filter(line=>line.startsWith('swept ')).length,3,swept.join('\n'));
  assert.equal(f.reads.texts,2,'one sweep-time read for both kinds and every folder');
  assert.equal(runCitations,2);assert.equal(f.reads.states,3,'each removal reads its state again');
});

test('main and open branches are read from commits, never from working edits',t=>{
  const repo=scratchRepo(t,'issue-scratch-citations'),live=liveIssueScratch(repo.root);
  const reasons=(cited:ScratchCitations)=>[...cited].map(([folder,{why}])=>[folder,why]);
  assert.deepEqual([...live.main()],[]);
  repo.commit({'tests/refusals/x/src/main.ts':'// one\n// ~/.cache/nts-scratch/90900/boundary/\n','docs/records/r.md':'nts-91037-scratch\n'},'main citations');
  writeFileSync(join(repo.root,'docs/records/r.md'),'dirty nts-scratch/901\n');
  assert.deepEqual(reasons(live.main()),[['nts-91037-scratch','cited on main by docs/records/r.md:1'],['nts-scratch/90900','cited on main by tests/refusals/x/src/main.ts:2']]);
  assert.deepEqual(live.main().get('nts-scratch/90900')?.texts(),[{where:'tests/refusals/x/src/main.ts',text:'// one\n// ~/.cache/nts-scratch/90900/boundary/\n'}],'a citation carries its committed text, never the working edit');
  repo.git(['checkout','-q','--','docs/records/r.md']);
  repo.git(['switch','-qc','91200-memory-trial']);
  repo.commit({'docs/records/trial.md':'# Trial\n\ncompares with ~/.cache/nts-scratch/91144/raw/\n'},'trial record');
  repo.git(['switch','-qc','91201']);repo.commit({'docs/records/other.md':'nts-scratch/91145\n'},'closed task record');
  repo.git(['switch','-qc','notes/91202']);repo.commit({'docs/records/notes.md':'nts-scratch/91146\n'},'not a task branch');
  repo.git(['switch','-q','main']);
  assert.deepEqual(reasons(live.branches([91200,91202])),[['nts-scratch/91144','cited by branch 91200-memory-trial of open issue #91200 in docs/records/trial.md:3']]);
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
  assert.match(sweep(again.removable,f.cache,ticking())[0]!,/^kept .*90790: .*reverted on main by aaaaaaaaaaaa/,'the sweep reads the revert again');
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

// ---------------------------------------------------------------------------
// A cited closed folder loses only its regenerable build output (kind 15).
// ---------------------------------------------------------------------------
/** An ELF64 header of this e_type: 1 relocatable, 2 executable, 4 core. */
const elf=(type:number,tail='')=>{
  const header=Buffer.alloc(128);
  header.write('\x7fELF','latin1');header[4]=2;header[5]=1;header[6]=1;
  header.writeUInt16LE(type,16);header.writeUInt16LE(0x3e,18);header.writeUInt32LE(1,20);header.writeUInt16LE(64,52);header.writeUInt16LE(64,58);
  return Buffer.concat([header,Buffer.from(tail)]);
};
/** The first line nts's C emitter writes, as the classifier reads it from the emitter. */
const EMITTED_C=emittedHeaders().c;
const CARGO_TAG='Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n# For information about cache directory tags see https://bford.info/cachedir/\n';
const PRUNED=91840,CITING_ISSUE=91900,DIGESTED=elf(2,'measured binary');
/** Every case of the rule in one closed folder; the comment says what keeps each. */
const TREE:Record<string,string|Buffer>={
  'run1/out/count-settle/bench':elf(2),                 // a directory cited by an absolute path on main
  'run1/out/count-settle/bench.o':elf(1),
  'cap-card.md':'# cap card\n',
  'keep/cited.o':elf(1),                                // a file cited by its path
  'keep/digest.out':DIGESTED,                           // a file cited only by its SHA-256
  'bench/x.o':elf(1),                                   // a directory cited relative to the folder
  'crash/core':elf(4),                                  // a core dump is crash evidence
  'names/text.o':'not an object\n','names/a.out':'{"rows":3}\n',   // names that look like build output
  'run2/out/prog.o':elf(1),'run2/out/prog':elf(2),'run2/out/prog.bc':Buffer.from([0x42,0x43,0xc0,0xde,1,2,3,4]),
  'run2/out/prog.c':EMITTED_C+'int main(void){return 0;}\n','run2/out/prog.ll':"; ModuleID = 'prog'\n",
  'run2/out/hand.c':'int hand(void){return 1;}\n',     // hand-written C beside an object
  'run2/out/log.txt':'ran\n','run2/out/results.csv':'a,b\n','run2/out/rows.jsonl':'{}\n','run2/out/notes.md':'# n\n','run2/out/summary.json':'{}\n',
  'lone/program.c':EMITTED_C,                           // emitted C with no object beside it
  'emit/nts_runtime_c.o':elf(1),'emit/program.c':EMITTED_C,   // emitted C beside its only object
  'target/CACHEDIR.TAG':CARGO_TAG,'target/release/tool':elf(2),'target/release/deps/tool.d':'deps\n',
  'target/release/deps/libtool.rmeta':'rmeta\n',      // hard-linked from the incremental session below
  'tagged/CACHEDIR.TAG':'Signature: 8a477f597d28d172789f06886806bc55\n# made by another tool\n','tagged/cache.json':'{}\n',
  'run3/bin/prog':elf(2),                               // cited through the link latest -> run3
};
const GONE=['emit/nts_runtime_c.o','emit/program.c','run2/out/prog','run2/out/prog.bc','run2/out/prog.c','run2/out/prog.ll','run2/out/prog.o','target'];
/** The receipt's order: binaries and targets first, then emitted text beside them. */
const REMOVED=['emit/nts_runtime_c.o','run2/out/prog','run2/out/prog.bc','run2/out/prog.o','target','emit/program.c','run2/out/prog.c','run2/out/prog.ll'];
const MAIN_TEXT=`{"store": "/home/u/.cache/nts-scratch/${PRUNED}/run1/out/count-settle", "card": "~/.cache/nts-scratch/${PRUNED}/cap-card.md"}`;
const ISSUE_TEXT=[`See \`~/.cache/nts-scratch/${PRUNED}/keep/cited.o\`.`,
  `The measured binary's sha256 is ${createHash('sha256').update(DIGESTED).digest('hex')}.`,
  `Raw in \`~/.cache/nts-scratch/${PRUNED}/\`; binaries in \`bench/\`. Newest: ~/.cache/nts-scratch/${PRUNED}/latest/bin`].join('\n');

/** Write TREE under the folder, with links in and out of it, and age every entry. */
function prunedFolder(f:ReturnType<typeof fixture>){
  const root=join(f.cache,`nts-scratch/${PRUNED}`),outside=join(f.cache,'elsewhere');
  mkdirSync(outside,{recursive:true});writeFileSync(join(outside,'tool'),elf(2));
  for(const [path,content] of Object.entries(TREE)){mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),content);}
  symlinkSync(join(outside,'tool'),join(root,'outside'));symlinkSync('run3',join(root,'latest'));
  // Cargo hard-links an incremental session's metadata to its deps output.
  mkdirSync(join(root,'target/release/incremental/s'),{recursive:true});
  linkSync(join(root,'target/release/deps/libtool.rmeta'),join(root,'target/release/incremental/s/metadata.rmeta'));
  // A cited directory keeps another link of the target's tool: removing the target frees none of its blocks.
  linkSync(join(root,'target/release/tool'),join(root,'bench/tool-link'));
  age(root);age(outside);
  f.facts.states.set(PRUNED,closed(9));
  f.facts.main.set(`nts-scratch/${PRUNED}`,'cited on main by results/benchmarks/x.json:1');
  f.facts.mainTexts.set(`nts-scratch/${PRUNED}`,[MAIN_TEXT]);
  f.facts.texts=[{number:CITING_ISSUE,text:ISSUE_TEXT}];
  return {root,outside};
}
function age(path:string){
  const info=lstatSync(path),when=new Date(NOW-10*DAY);
  if(info.isDirectory())for(const name of readdirSync(path))age(join(path,name));
  (info.isSymbolicLink()?lutimesSync:utimesSync)(path,when,when);
}
const present=(root:string)=>Object.keys(TREE).filter(path=>existsSync(join(root,path)));

test('a cited closed folder loses only its uncited build output, listed in a receipt before it goes',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root,outside}=prunedFolder(f);
  const first=f.announce();
  assert.deepEqual(first.removable,[],'the first count that finds build output only announces it');
  const announced=first.red.find(line=>line.includes(`nts-scratch/${PRUNED}:`))??'';
  assert.ok(announced.endsWith('shown first here, a sweep 30 minutes after this count is published removes them (deletion kind 15)'),announced);
  const counted=f.count();
  assert.equal(counted.removable.length,1,text(counted));
  const [row]=counted.removable;
  assert.equal(row!.path,root);assert.equal(row!.prune,true);
  const red=counted.red.find(line=>line.includes(`nts-scratch/${PRUNED}:`))??'';
  assert.ok(red.includes('8 regenerable build outputs (0.00 GiB, newest 10.0 days old: 1 bitcode, 1 cargo-target, 3 elf, 2 emitted-c, 1 emitted-ll)'),red);
  assert.ok(red.includes('outside its cited paths (bench, cap-card.md, keep/cited.o, run1/out/count-settle)'),red);
  assert.ok(red.includes('7 cited build outputs stay')&&red.endsWith('the sweep removes them (deletion kind 15)'),red);
  assert.equal(counted.verdict,'FAIL');
  // The line links the manifest of exactly what goes, by path and SHA-256.
  const linked=/proposed paths in ~\/\.cache\/(\S+) \(sha256 ([0-9a-f]{64})\)/.exec(red);
  assert.ok(linked,red);
  const manifestText=readFileSync(join(f.cache,linked[1]!),'utf8');
  assert.equal(createHash('sha256').update(manifestText).digest('hex'),linked[2]);
  assert.deepEqual(JSON.parse(manifestText).entries.map((entry:{path:string})=>entry.path),GONE);
  // A file's blocks count once, and only when its last link goes: the
  // target's metadata pair once, its tool (kept in bench/) not at all.
  const expected=(()=>{
    const seen=new Set<string>(),tool=lstatSync(join(root,'target/release/tool')).ino;
    const walk=(path:string):number=>{
      const info=lstatSync(path),key=String(info.ino);
      let bytes=info.ino===tool||seen.has(key)?0:info.blocks*512;seen.add(key);
      if(info.isDirectory())for(const name of readdirSync(path))bytes+=walk(join(path,name));
      return bytes;
    };
    return walk(join(root,'target'));
  })();

  const present:boolean[][]=[];
  const [line]=sweep(counted.removable,f.cache,ticking(()=>present.push(GONE.map(path=>existsSync(join(root,path))))));
  assert.match(line!,new RegExp(`^pruned ~/\\.cache/nts-scratch/${PRUNED} \\(8 build outputs, [0-9.]+ MiB\\): `),line!);
  assert.deepEqual(Object.keys(TREE).filter(path=>!existsSync(join(root,path))),
    Object.keys(TREE).filter(path=>GONE.some(gone=>path===gone||path.startsWith(gone+'/'))),line!);
  for(const kept of ['run1/out/count-settle/bench','keep/cited.o','keep/digest.out','bench/x.o','bench/tool-link','crash/core','names/text.o','names/a.out',
    'run2/out/hand.c','run2/out/log.txt','run2/out/results.csv','lone/program.c','tagged/CACHEDIR.TAG','tagged/cache.json','run3/bin/prog'])
    assert.ok(existsSync(join(root,kept)),kept);
  assert.ok(lstatSync(join(root,'outside')).isSymbolicLink()&&existsSync(join(outside,'tool')),'a link out of the folder and its target stay');

  const receipts=layout(f.cache).issueScratchReceipts,[name]=readdirSync(receipts);
  const receipt=JSON.parse(readFileSync(join(receipts,name!),'utf8'));
  assert.equal(receipt.action,'prune-build-output');assert.equal(receipt.deletionKind,15);
  assert.equal(receipt.citations,'cited');assert.equal(receipt.issue,PRUNED);
  assert.deepEqual(receipt.cited,['bench','cap-card.md','keep/cited.o','run1/out/count-settle']);
  // Every build output a citation keeps, with how: a digest and a link included.
  assert.deepEqual(receipt.kept,[
    {path:'bench/tool-link',kind:'elf',by:'name'},
    {path:'bench/x.o',kind:'elf',by:'name'},
    {path:'keep/cited.o',kind:'elf',by:'name'},
    {path:'keep/digest.out',kind:'elf',by:'digest',digest:createHash('sha256').update(DIGESTED).digest('hex')},
    {path:'run1/out/count-settle/bench',kind:'elf',by:'name'},
    {path:'run1/out/count-settle/bench.o',kind:'elf',by:'name'},
    {path:'run3/bin/prog',kind:'elf',by:'link',link:'latest'},
  ]);
  assert.deepEqual(receipt.entries.map((entry:{path:string})=>entry.path),GONE);
  for(const entry of receipt.entries){assert.ok(entry.bytes>0,entry.path);assert.equal(entry.mtime,new Date(NOW-10*DAY).toISOString(),entry.path);}
  assert.equal(receipt.entries.find((entry:{path:string})=>entry.path==='target').bytes,expected);
  assert.deepEqual(receipt.removed,REMOVED);
  // Each stamp is its own read of the owned clock: the authorization before any removal, the removal time after the last.
  assert.deepEqual([receipt.authorizedAt,receipt.removedAt],[new Date(NOW+1000).toISOString(),new Date(NOW+2000).toISOString()]);
  assert.deepEqual(present,[GONE.map(()=>true),GONE.map(()=>false)],'authorized while every entry stood, stamped removed once all were gone');
  assert.ok(line!.includes(`receipt ${join(receipts,name!)}`));
});

test('an open issue, an unknown citation, an unreadable file or a recent close leaves the cited folder untouched',t=>{
  const cases=['open','texts unreadable','main unreadable','unreadable file','closed recently','fresh entry','in use'] as const;
  for(const change of cases){
    const f=fixture(t,change==='open'?[PRUNED,CITING_ISSUE]:[CITING_ISSUE]),{root}=prunedFolder(f);
    const before=present(root);
    switch(change){
      case 'open': break;
      case 'texts unreadable': f.facts.fail.texts='open issue citations unavailable (gh offline)';break;
      case 'main unreadable': f.facts.fail.main='accepted main unreadable';break;
      case 'unreadable file': chmodSync(join(root,'names/text.o'),0);break;
      case 'closed recently': f.facts.states.set(PRUNED,closed(1));break;
      case 'in use': f.facts.inUse.add(root);break;
      case 'fresh entry': {const fresh=join(root,'run2/out/log.txt'),dir=join(root,'run2/out');
        writeFileSync(fresh,'ran again\n');utimesSync(fresh,new Date(NOW-DAY),new Date(NOW-DAY));utimesSync(dir,new Date(NOW-10*DAY),new Date(NOW-10*DAY));break;}
    }
    f.announce();
    const counted=f.count();
    const shown=`nts-scratch/${PRUNED}`;
    if(change==='in use'){
      // The sweep reads use, before and after its receipt; the count does not.
      const [line]=sweep(counted.removable,f.cache,ticking());
      assert.match(line!,new RegExp(`^kept ~/\\.cache/${shown}: process 42 owns cwd`),line!);
      assert.deepEqual(present(root),before,change);
      continue;
    }
    assert.deepEqual(counted.removable,[],`${change}\n${text(counted)}`);
    if(change==='open')assert.ok((counted.notices??[]).some(line=>line.includes(`whose issue is open: ${shown}`)),change);
    if(change==='texts unreadable'||change==='main unreadable')assert.ok(named(counted,shown,'retention not counted (citations:'),change);
    if(change==='unreadable file')assert.ok(counted.notes.some(line=>line.includes(`${shown}: cited on main`)&&/build output not judged \(EACCES/.test(line)),text(counted));
    if(change==='closed recently')assert.ok(named(counted,shown,'removed 3 days after the close'),change);
    if(change==='fresh entry')assert.ok(named(counted,shown,'cited on main by results/benchmarks/x.json:1; an entry changed within 3 days'),text(counted));
    assert.deepEqual(sweep(counted.removable,f.cache,ticking()),[]);
    assert.deepEqual(present(root),before,change);
  }
});

test('the sweep prunes only what is still uncited and unchanged since the count',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f);
  f.announce();
  const counted=f.count();
  assert.equal(counted.removable.length,1);
  // A citation that arrives after the count, and an entry replaced by the same bytes under its old time.
  f.facts.texts=[{number:CITING_ISSUE,text:ISSUE_TEXT+`\nAlso ~/.cache/nts-scratch/${PRUNED}/run2/out/prog.o`}];
  const replaced=join(root,'run2/out/prog');
  rmSync(replaced);writeFileSync(replaced,elf(2));
  // Only the new file and its folder are given back their old time: touching
  // a sibling's time changes its identity too.
  for(const path of [replaced,join(root,'run2/out')])utimesSync(path,new Date(NOW-10*DAY),new Date(NOW-10*DAY));
  const [line]=sweep(counted.removable,f.cache,ticking());
  assert.match(line!,/^pruned .*\(6 build outputs, .*6 of 8 planned build outputs still uncited and unchanged/,line!);
  assert.deepEqual(['run2/out/prog','run2/out/prog.o'].filter(path=>existsSync(join(root,path))),['run2/out/prog','run2/out/prog.o']);
  assert.deepEqual(['run2/out/prog.c','run2/out/prog.ll','run2/out/prog.bc','target'].filter(path=>existsSync(join(root,path))),[]);
});

test('a write into the folder between the count and the sweep keeps the prune',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f),before=present(root);
  f.announce();
  const counted=f.count();
  assert.equal(counted.removable.length,1);
  const fresh=join(root,'crash/new.log');
  writeFileSync(fresh,'new\n');utimesSync(join(root,'crash'),new Date(NOW-10*DAY),new Date(NOW-10*DAY));
  const [line]=sweep(counted.removable,f.cache,ticking());
  assert.match(line!,new RegExp(`^kept ~/\\.cache/nts-scratch/${PRUNED}: an entry changed within 3 days`),line!);
  assert.deepEqual(present(root),before);
});

test('a prune whose receipt cannot be written removes nothing',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f),before=present(root);
  f.announce();
  const counted=f.count(),service=layout(f.cache);
  mkdirSync(service.home,{recursive:true});writeFileSync(service.issueScratchReceipts,'occupied');
  const [line]=sweep(counted.removable,f.cache,ticking());
  assert.match(line!,new RegExp(`^kept ~/\\.cache/nts-scratch/${PRUNED}: could not write removal receipt `));
  assert.deepEqual(present(root),before);
});

test('dry first: the hourly pass that first finds build output only announces it, and the next pass prunes it',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f),before=present(root),logs:string[]=[];
  const file=join(f.cache,'count.json');
  // The production maintenance pass: count, sweep what it found, count again.
  const pass=(now:number)=>countOnce({count:()=>count({...f.input,now},KEEP),sweep:rows=>sweep(rows,f.cache,ticking()),stopSlices:()=>[],file,
    now:()=>new Date(now),log:line=>logs.push(line)});
  pass(NOW);
  assert.deepEqual(present(root),before,logs.join('\n'));
  assert.ok(!logs.some(line=>line.startsWith('pruned ')),logs.join('\n'));
  const published=JSON.parse(readFileSync(file,'utf8')) as {lines:string[]};
  assert.ok(published.lines.some(line=>line.includes(`nts-scratch/${PRUNED}:`)&&line.endsWith('shown first here, a sweep 30 minutes after this count is published removes them (deletion kind 15)')),published.lines.join('\n'));
  // An object that appears between the passes is announced by the second and stays until the third.
  const later=join(root,'crash/later.o');
  writeFileSync(later,elf(1));
  for(const path of [later,join(root,'crash')])utimesSync(path,new Date(NOW-10*DAY),new Date(NOW-10*DAY));
  pass(NOW+ANNOUNCED_MS);
  assert.ok(logs.some(line=>line.startsWith(`pruned ~/.cache/nts-scratch/${PRUNED} (8 build outputs`)),logs.join('\n'));
  assert.ok(existsSync(later),'announced only by this pass');
  // The prune's own removals changed the folder: it waits to settle again,
  // and a count that does not announce a folder forgets its announcements.
  pass(NOW+2*ANNOUNCED_MS);
  assert.ok(existsSync(later),'the pruned folder settles again first');
  for(const dir of [root,join(root,'emit'),join(root,'run2/out')])utimesSync(dir,new Date(NOW-10*DAY),new Date(NOW-10*DAY));
  pass(NOW+3*ANNOUNCED_MS);
  assert.ok(existsSync(later),'announced again once settled');
  pass(NOW+4*ANNOUNCED_MS);
  assert.ok(logs.some(line=>line.startsWith(`pruned ~/.cache/nts-scratch/${PRUNED} (1 build outputs`)),logs.join('\n'));
  assert.ok(!existsSync(later));
});

test('a count whose report is not published announces nothing: the next pass only announces',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f),before=present(root),logs:string[]=[];
  const pass=(now:number,fail:{swept?:true;file?:true}={})=>countOnce({count:()=>count({...f.input,now},KEEP),sweep:rows=>sweep(rows,f.cache,ticking()),stopSlices:()=>[],
    // An unwritable count file: a directory stands where it goes.
    file:fail.file?f.cache:join(f.cache,'count.json'),now:()=>new Date(now),log:line=>logs.push(line),
    ...(fail.swept?{swept:()=>{throw Error('count-sweep.json not written');}}:{})});
  const announced=()=>existsSync(layout(f.cache).issueScratchAnnounced)?readdirSync(layout(f.cache).issueScratchAnnounced).filter(name=>name.endsWith('.json')):[];
  assert.equal(pass(NOW-2*ANNOUNCED_MS,{swept:true}).record.verdict,'INSTRUMENT');
  assert.deepEqual(announced(),[],'a pass that stops before publishing records no announcement');
  assert.throws(()=>pass(NOW-ANNOUNCED_MS,{file:true}));
  assert.deepEqual(announced(),[],'nor does one whose report cannot be written');
  pass(NOW);
  assert.deepEqual(present(root),before,'the first published count only announces');
  assert.equal(announced().length,1);
  pass(NOW+ANNOUNCED_MS);
  assert.ok(logs.some(line=>line.startsWith(`pruned ~/.cache/nts-scratch/${PRUNED} (8 build outputs`)),logs.join('\n'));
  assert.ok(!existsSync(join(root,'target')),'the hard-linked cargo target goes whole');
});

test('an entry waits half an hour from the publication that first showed it, however long the survey took',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f),before=present(root);
  // The recorded live survey: 478.913 s from its start to its publication.
  const start=NOW-2*ANNOUNCED_MS,published=start+478_913;
  const first=count({...f.input,now:start},KEEP);
  first.announce!({at:published,lines:[...first.red,...first.notes]});
  const at=(now:number)=>count({...f.input,now},KEEP).removable;
  assert.deepEqual(at(start+ANNOUNCED_MS),[],'half an hour from the survey\'s start is too early');
  assert.deepEqual(at(published+ANNOUNCED_MS-1),[]);
  assert.equal(at(published+ANNOUNCED_MS).length,1);
  // A later publication keeps an entry's first time.
  const again=count({...f.input,now:published+ANNOUNCED_MS},KEEP);
  again.announce!({at:published+ANNOUNCED_MS+1000,lines:[...again.red,...again.notes]});
  assert.equal(at(published+ANNOUNCED_MS).length,1);
  assert.deepEqual(present(root),before);
});

test('only a published line starts a wait: a count alone, or a report without the line, records nothing',t=>{
  const f=fixture(t,[CITING_ISSUE]);prunedFolder(f);
  const store=layout(f.cache).issueScratchAnnounced,recorded=()=>existsSync(store)?readdirSync(store).filter(name=>name.endsWith('.json')):[];
  count({...f.input,now:NOW-ANNOUNCED_MS},KEEP);
  assert.deepEqual(recorded(),[],'a count that is never published');
  const shown=count({...f.input,now:NOW-ANNOUNCED_MS},KEEP);
  shown.announce!({at:NOW-ANNOUNCED_MS,lines:shown.red.filter(line=>!line.includes(`nts-scratch/${PRUNED}:`))});
  assert.deepEqual(recorded(),[],'a report that never showed the folder\'s proposed paths');
  assert.deepEqual(f.count().removable,[]);
});

test('a cargo target that refuses part of its removal keeps its CACHEDIR.TAG',t=>{
  const f=fixture(t),root=join(f.cache,'nts-scratch/91843'),target=join(root,'target');
  for(const [path,content] of Object.entries({'CACHEDIR.TAG':CARGO_TAG,'nts-dev/deps/liba.rlib':elf(1),'nts-dev/deps/a.d':'deps\n','nts-dev/a':elf(2)})){
    mkdirSync(dirname(join(target,path)),{recursive:true});writeFileSync(join(target,path),content);
  }
  const plan=planBuildOutput(root,{names:()=>false,digests:new Set()});
  assert.deepEqual(plan.remove.map(output=>output.path),['target']);
  const removed:Output[]=[],late=join(target,'nts-dev/deps/late.log');
  // A log written into deps after its last listed file is gone.
  assert.throws(()=>removeBuildOutput(root,plan.remove,removed,{unlink:path=>{rmSync(path);if(path.endsWith('liba.rlib'))writeFileSync(late,'late\n');},rmdir:path=>rmdirSync(path)}),
    /target: 3 of 4 files removed, then ENOTEMPTY/);
  assert.deepEqual(removed,[]);
  assert.ok(existsSync(late)&&existsSync(join(target,'CACHEDIR.TAG')),'the target keeps its tag, so it is still a whole cargo target');
  assert.deepEqual(planBuildOutput(root,{names:()=>false,digests:new Set()}).remove.map(output=>output.kind),['cargo-target']);
});

/** A receipt writer that changes the folder once its first receipt is written. */
const afterReceipt=(change:()=>void)=>{let done=false;return (file:string,value:unknown)=>{durableRecord(file,value);if(!done){done=true;change();}};};

test('a cargo target that gains an entry after the receipt keeps the target and the entry',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f);
  f.announce();
  const counted=f.count(),fresh=join(root,'target/release/deps/new.log');
  const [line]=sweep(counted.removable,f.cache,ticking(),afterReceipt(()=>writeFileSync(fresh,'a new log\n')));
  assert.match(line!,/^kept .*: 4 of 8 build outputs removed, then target: its contents changed since the recheck/,line!);
  assert.ok(existsSync(fresh)&&existsSync(join(root,'target/release/tool')),'the target and its new entry stay');
  for(const path of ['emit/program.c','run2/out/prog.c','run2/out/prog.ll'])assert.ok(existsSync(join(root,path)),path);
});

test('a directory moved out of the folder with a link in its place is never removed through the link',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f);
  f.announce();
  const counted=f.count(),moved=join(f.cache,'moved-out');
  const [line]=sweep(counted.removable,f.cache,ticking(),afterReceipt(()=>{renameSync(join(root,'run2/out'),moved);symlinkSync(moved,join(root,'run2/out'));}));
  assert.match(line!,/^kept .*: 1 of 8 build outputs removed, then run2\/out is no longer the physical directory it was/,line!);
  for(const name of ['prog','prog.o','prog.bc','prog.c','prog.ll'])assert.ok(existsSync(join(moved,name)),name);
});

test('emitted text goes only beside a binary that itself passes every check',t=>{
  const replace=(root:string)=>{
    const object=join(root,'emit/nts_runtime_c.o');
    rmSync(object);writeFileSync(object,elf(1));
    for(const path of [object,join(root,'emit')])utimesSync(path,new Date(NOW-10*DAY),new Date(NOW-10*DAY));
  };
  {
    // The object replaced after the count, under its old time: the recheck drops it, and so the C beside it.
    const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f);
    f.announce();
    const counted=f.count();
    replace(root);
    const [line]=sweep(counted.removable,f.cache,ticking());
    assert.match(line!,/^pruned .*\(6 build outputs, .*6 of 8 planned build outputs/,line!);
    for(const path of ['emit/nts_runtime_c.o','emit/program.c'])assert.ok(existsSync(join(root,path)),path);
  }
  {
    // Replaced after the receipt: the final check refuses the object, and the C stays.
    const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f);
    f.announce();
    const counted=f.count();
    const [line]=sweep(counted.removable,f.cache,ticking(),afterReceipt(()=>replace(root)));
    assert.match(line!,/^kept .*: 0 of 8 build outputs removed, then emit\/nts_runtime_c\.o changed since the recheck/,line!);
    for(const path of ['emit/nts_runtime_c.o','emit/program.c'])assert.ok(existsSync(join(root,path)),path);
  }
});

test('a linked companion main holds but Git cannot read keeps the folder as a note; a missing link cites nothing',t=>{
  const f=fixture(t,[CITING_ISSUE]),{root}=prunedFolder(f);
  const repo=scratchRepo(t,'issue-scratch-linked');
  const digest=createHash('sha256').update(DIGESTED).digest('hex');
  repo.commit({'docs/records/r.md':`Raw in \`~/.cache/nts-scratch/${PRUNED}/\`; digests in [the companion](r.json), [gone](gone.json) and [a folder](sub/).\n`,
    'docs/records/r.json':JSON.stringify({binary:digest}),'docs/records/sub/x.md':'x\n'},'record');
  const read=()=>{const reader=acceptedRevision(repo.root);assert.ok(!('error' in reader));return reader;};
  const linked=readLinkedRecords(read(),[{path:'docs/records/r.md',text:repo.git(['show','main:docs/records/r.md'])+'\n'}]);
  assert.ok(Array.isArray(linked));
  assert.deepEqual(linked.map(record=>record.path),['docs/records/r.json'],'a missing file and a directory cite nothing');
  // The companion's blob lost from the object store: main still holds it, Git cannot read it.
  const blob=repo.git(['rev-parse','main:docs/records/r.json']);
  rmSync(join(repo.root,'.git/objects',blob.slice(0,2),blob.slice(2)));
  const unreadable=readLinkedRecords(read(),[{path:'docs/records/r.md',text:repo.git(['show','main:docs/records/r.md'])+'\n'}]);
  assert.ok(!Array.isArray(unreadable)&&/docs\/records\/r\.json, linked from docs\/records\/r\.md/.test(unreadable.error),JSON.stringify(unreadable));
  const live=liveIssueScratch(repo.root);
  f.input.issueScratch={...f.input.issueScratch!,main:live.main};
  f.facts.texts=[];
  const before=present(root);
  f.announce();
  const counted=f.count();
  assert.deepEqual(counted.removable,[],text(counted));
  assert.ok(counted.notes.some(line=>line.includes(`nts-scratch/${PRUNED}: cited on main by docs/records/r.md:1; build output not judged (linked record unreadable (docs/records/r.json`)),text(counted));
  assert.deepEqual(present(root),before);
});

test('a link in the folder is recorded, never followed, and the folder must be its physical path',t=>{
  const f=fixture(t),root=join(f.cache,'nts-scratch/91842'),outside=join(f.cache,'elsewhere2');
  mkdirSync(join(root,'a'),{recursive:true});mkdirSync(outside);writeFileSync(join(outside,'x.o'),elf(1));
  const cited={names:()=>false,digests:new Set<string>()};
  symlinkSync(root,join(f.cache,'linked-root'));
  assert.throws(()=>planBuildOutput(join(f.cache,'linked-root'),cited),/is not its physical path/);
  rmSync(join(root,'a'),{recursive:true});symlinkSync(outside,join(root,'a'));
  assert.deepEqual(planBuildOutput(root,cited).remove,[],'a link is recorded, never followed');
});

test('a cited folder is never judged removable whole',t=>{
  const f=fixture(t),path=f.folder('nts-scratch/91841');
  f.facts.states.set(91841,closed(9));
  const observe=f.input.issueScratch!;
  const announcements=f.input.pruneAnnouncements!;
  const judge=(main:Map<string,string>)=>judgeIssueScratch([{path,folder:'nts-scratch/91841',issue:91841}],{now:NOW,display:p=>p,open:[],
    openIssues:()=>[],readOpenIssues:()=>[],observe:{...observe,main:()=>citing(main,new Map())},announcements});
  assert.deepEqual(judge(new Map()).removable.map(row=>row.path),[path],'the control: uncited, it goes whole');
  const cited=judge(new Map([['nts-scratch/91841','cited on main by docs/records/x.md:1']]));
  assert.deepEqual([cited.removable,cited.prunable],[[],[]]);
  assert.ok(cited.notices.some(line=>line.includes('cited on main by docs/records/x.md:1; nothing regenerable outside its cited paths (none)')),cited.notices.join('\n'));
});

test('build output is told by content, never by name',()=>{
  const head=(path:string)=>{const fd=openSync(path,'r');try{const buffer=Buffer.alloc(4096);return buffer.subarray(0,readSync(fd,buffer,0,4096,0));}finally{closeSync(fd);}};
  const none=()=>Buffer.alloc(0);
  assert.equal(classifyHead(head(process.execPath),lstatSync(process.execPath).size,none),'elf','a real executable: the node that runs this test');
  assert.equal(classifyHead(elf(1),128,none),'elf');
  assert.equal(classifyHead(elf(4),128,none),null,'a core dump');
  assert.equal(classifyHead(Buffer.from('not an object\n'),14,none),null);
  const macho=(type:number)=>{const b=Buffer.alloc(32);b.writeUInt32BE(0xcffaedfe,0);b.writeUInt32LE(0x01000007,4);b.writeUInt32LE(type,12);return b;};
  assert.equal(classifyHead(macho(1),32,none),'mach-o');assert.equal(classifyHead(macho(4),32,none),null,'a Mach-O core');
  const coff=(name:Buffer)=>{const b=Buffer.alloc(80);b.writeUInt16LE(0x8664,0);b.writeUInt16LE(1,2);b.writeUInt32LE(60,8);name.copy(b,20);return b;};
  assert.equal(classifyHead(coff(Buffer.from('.text\0\0\0')),80,none),'coff');
  assert.equal(classifyHead(coff(Buffer.from([0x2e,0x01,0,0,0,0,0,0])),80,none),null,'data that only starts with a machine number');
  const pe=Buffer.alloc(0x80);pe.write('MZ','latin1');pe.writeUInt32LE(0x40,0x3c);pe.write('PE\0\0',0x40,'latin1');
  assert.equal(classifyHead(pe,0x80,none),'pe');
  assert.equal(classifyHead(Buffer.from('MZ is a text that starts like a DOS header, padded to sixty-four bytes long...'),80,none),null);
  assert.equal(classifyHead(Buffer.from([0xde,0xc0,0x17,0x0b,0,0,0,0]),8,none),'bitcode');
  assert.equal(classifyHead(Buffer.from(EMITTED_C),EMITTED_C.length,none),'emitted-c');
  // LLVM IR nts's emitter wrote, by the line it writes first, and IR LLVM printed.
  const ll=emittedHeaders().ll+'declare ptr @nts_object_to_string(ptr) nounwind\n';
  assert.match(emittedHeaders().ll,/^; Generated by nts/);
  assert.equal(classifyHead(Buffer.from(ll),ll.length,none),'emitted-ll');
  assert.equal(classifyHead(Buffer.from("; ModuleID = 'x'\n"),17,none),'emitted-ll');
  const hand='; hand-written notes on the IR\ndefine i32 @main() {\n  ret i32 0\n}\n';
  assert.equal(classifyHead(Buffer.from(hand),hand.length,none),null,'a hand-written .ll with neither header');
  assert.equal(classifyHead(Buffer.from('/* Generated by hand. */\n'),25,none),null);
  assert.ok(cargoTag(CARGO_TAG));assert.ok(!cargoTag('Signature: 8a477f597d28d172789f06886806bc55\n# made by another tool\n'));
});

test('cited paths: absolute and relative spellings, braces and globs, a root that names nothing, and digests',()=>{
  const digest='a'.repeat(64);
  const cited=citedPaths([{where:'x',text:[
    'raw in ~/.cache/nts-scratch/5/ and `$HOME/.cache/nts-scratch/5/base/`',
    'tables: `rel/file`, nts-scratch/5/{a,b}/x and nts-scratch/5/run*/out.',
    `escape nts-scratch/5/../6/x; digest ${digest}`].join('\n')}],'nts-scratch/5');
  for(const path of ['base','base/rel/file','rel/file','a/x','b/x','run2/out'])assert.ok(cited.names(path),path);
  for(const path of ['','c/x','run2/in','6/x','base/other'])assert.ok(!cited.names(path),path);
  assert.deepEqual([...cited.digests],[digest]);
});

test('the prune reads the same spellings scratch-prune does, once per text',()=>{
  const digest='b'.repeat(64);
  for(const text of ['| run | `bin/x.o` |\n|---|---|\nraw in ~/.cache/nts-scratch/5/out/ "a b/c" (d/e.o), sha '+digest,
    JSON.stringify({store:'/home/u/.cache/nts-scratch/5/run1',files:['x/y.o','z (1).o'],[digest]:'k'})]){
    const tokens=citationTokens(text,'nts-scratch/5'),spellings=textSpellings(text);
    const raw=new Set(tokens.tokens.filter(token=>token.form!=='absolute').map(token=>token.variants[0]!));
    assert.deepEqual([...spellings.relative].sort(),[...raw].sort(),text);
    assert.deepEqual([...spellings.digests],[...new Set(tokens.digests.map(mark=>mark.value))],text);
  }
});
