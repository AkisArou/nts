// Issue-named scratch (~/.cache/nts-scratch/<N> and ~/.cache/nts-<N>-scratch):
// the hourly sweep's issue-scratch kind (docs/workflow.md, The machine: "the
// full check sweeps its approved leftovers"). A folder goes once its issue
// (or pull request) N has been closed for three days, nothing inside it
// changed for three days, no live process uses it, and nothing cites it:
// no committed file on main, no file an open issue's local branch changed,
// and no open issue's body or comment. Every other folder is kept and named
// with its reason; an observation that cannot be read keeps the folder as a
// note. The sweep reads every guard again just before each removal.
import {spawnSync} from 'node:child_process';
import {lstatSync,realpathSync} from 'node:fs';
import {dirname,resolve} from 'node:path';
import {acceptedRevision,acceptedRevisionData} from '../gate/accepted-revision-data.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {issueOfBranch} from '../tasks/branch.ts';
import type {Removable} from './count.ts';
import {SCRATCH_FOLDER_PATTERN,scratchMentions} from './keep.ts';
import type {OpenIssueText} from './open-issues.ts';
import {assertUnusedFolder} from './run-retention.ts';
import {settled} from './settled.ts';

const DAY=86_400_000;
/** How long an issue stays closed, and its folder unchanged, before the sweep removes the folder. */
export const CLOSED_DAYS=3;
const TREE=acceptedRevisionData(new URL('../..',import.meta.url));

/** An issue folder the count found: its path, cache-relative name and issue number. */
export type IssueFolder={path:string;folder:string;issue:number};
/** Folder name to the first place that cites it, said as a reason. */
export type ScratchCitations=ReadonlyMap<string,string>;
export type IssueKind='issue'|'pull request';
/** What GitHub says of number N, or why it could not say. */
export type IssueState={kind:IssueKind;open:true}|{kind:IssueKind;open:false;closedAt:number}|{error:string};

/** The facts the kind reads. Each throws when its source cannot be read whole. */
export type IssueScratchObservations={
  /** Mentions in committed files of accepted main. */
  main():ScratchCitations;
  /** Mentions in the files the local branches of these open issues changed against main. */
  branches(open:readonly number[]):ScratchCitations;
  /** GitHub's state of each number; one it cannot resolve is that number's error. */
  states(numbers:readonly number[]):ReadonlyMap<number,IssueState>;
  /** Refuses a folder a live process uses or a mount reaches into. */
  assertUnused(path:string):void;
};

export type IssueScratchContext={
  now:number;
  display:(path:string)=>string;
  /** The numbers of open issues, or why they could not be read. */
  open:readonly number[]|{error:string};
  /** The open issues' texts for this count, read once for every kind. */
  openIssues:()=>readonly OpenIssueText[];
  /** A fresh read of the open issues' texts, for the guards before each removal. */
  readOpenIssues:()=>readonly OpenIssueText[];
  observe?:IssueScratchObservations;
};
export type IssueScratchLines={red:string[];notes:string[];notices:string[];removable:Removable[]};

const message=(error:unknown)=>error instanceof Error?error.message:String(error);
const age=(ms:number)=>(ms/DAY).toFixed(1);

/** Every folder cited anywhere retention looks, with the first reason: main,
 * then open issues' branches, then open issues' texts. */
export function scratchCitations(observe:IssueScratchObservations,texts:readonly OpenIssueText[]):Map<string,string>{
  const cited=new Map(observe.main());
  for(const [folder,why] of observe.branches(texts.map(issue=>issue.number)))if(!cited.has(folder))cited.set(folder,why);
  for(const issue of texts)for(const {folder} of scratchMentions(issue.text))if(!cited.has(folder))cited.set(folder,`mentioned by open issue #${issue.number}`);
  return cited;
}

/** The folder is an owned, physical directory on its parent's device. */
function physicalFolder(path:string){
  const info=lstatSync(path);
  if(!info.isDirectory()||info.uid!==process.getuid?.()||realpathSync(path)!==resolve(path)||info.dev!==lstatSync(dirname(path)).dev)
    throw Error('not an owned physical directory on its parent\'s device');
  return info;
}

function settledFor(path:string,now:number,dev:number,mtimeMs:number):void{
  const since=now-CLOSED_DAYS*DAY;
  if(mtimeMs>since||!settled(path,since,dev))throw Error(`an entry changed within ${CLOSED_DAYS} days`);
}

const closedFor=(state:{kind:IssueKind;closedAt:number},issue:number,now:number)=>
  `${state.kind} #${issue} closed ${age(now-state.closedAt)} days ago`;

/** The kind's lines and removals for the issue folders of one count. */
export function judgeIssueScratch(folders:readonly IssueFolder[],context:IssueScratchContext):IssueScratchLines{
  const out:IssueScratchLines={red:[],notes:[],notices:[],removable:[]};
  if(!folders.length)return out;
  const {display,now,observe}=context;
  const note=(rows:readonly IssueFolder[],why:string)=>out.notes.push(...rows.map(row=>`kept ${display(row.path)}: ${why}`));
  if('error' in context.open){note(folders,`retention not counted (issue state: ${context.open.error})`);return out;}
  const open=new Set(context.open);
  const opened=folders.filter(row=>open.has(row.issue));
  if(opened.length)out.notices.push(`kept ${opened.length} issue scratch folder(s) whose issue is open: ${opened.map(row=>row.folder).join(', ')}`);
  let rest=folders.filter(row=>!open.has(row.issue));
  if(!rest.length)return out;
  if(!observe){note(rest,'retention not counted (issue scratch observations unavailable)');return out;}
  let cited:Map<string,string>;
  try{cited=scratchCitations(observe,context.openIssues());}
  catch(error){note(rest,`retention not counted (citations: ${message(error)})`);return out;}
  for(const row of rest){const why=cited.get(row.folder);if(why)out.notices.push(`kept ${display(row.path)}: ${why}`);}
  rest=rest.filter(row=>!cited.has(row.folder));
  if(!rest.length)return out;
  let states:ReadonlyMap<number,IssueState>;
  try{states=observe.states([...new Set(rest.map(row=>row.issue))]);}
  catch(error){note(rest,`retention not counted (issue state: ${message(error)})`);return out;}
  for(const row of rest){
    const state=states.get(row.issue)??{error:'not read'};
    if('error' in state){note([row],`state of #${row.issue} unknown (${state.error})`);continue;}
    if(state.open){out.notices.push(`kept ${display(row.path)}: ${state.kind} #${row.issue} is open`);continue;}
    if(now-state.closedAt<=CLOSED_DAYS*DAY){
      out.notices.push(`kept ${display(row.path)}: ${closedFor(state,row.issue,now)}; removed once closed ${CLOSED_DAYS} days`);continue;
    }
    let identity:ReturnType<typeof physicalFolder>;
    try{identity=physicalFolder(row.path);settledFor(row.path,now,identity.dev,identity.mtimeMs);observe.assertUnused(row.path);}
    catch(error){out.notices.push(`kept ${display(row.path)}: ${message(error)}`);continue;}
    const why=`${closedFor(state,row.issue,now)}; nothing on main, an open issue's branch or an open issue cites it`;
    out.red.push(`${display(row.path)}: ${why}; the sweep removes it`);
    out.removable.push({path:row.path,why,recheck:()=>recheck(row,identity,context,observe)});
  }
  return out;
}

/** Every guard, read again just before the removal: a change since the count keeps the folder. */
function recheck(row:IssueFolder,identity:{dev:number;ino:number},context:IssueScratchContext,observe:IssueScratchObservations):string{
  // The count's clock: time only moves on, so its ages are the cautious ones.
  const {now}=context,texts=context.readOpenIssues();
  if(texts.some(issue=>issue.number===row.issue))throw Error(`issue #${row.issue} is open`);
  const cited=scratchCitations(observe,texts).get(row.folder);
  if(cited)throw Error(cited);
  const state=observe.states([row.issue]).get(row.issue)??{error:'not read'};
  if('error' in state)throw Error(`state of #${row.issue} unknown (${state.error})`);
  if(state.open)throw Error(`${state.kind} #${row.issue} is open`);
  if(now-state.closedAt<=CLOSED_DAYS*DAY)throw Error(closedFor(state,row.issue,now));
  const current=physicalFolder(row.path);
  if(current.dev!==identity.dev||current.ino!==identity.ino)throw Error('folder changed since count');
  settledFor(row.path,now,current.dev,current.mtimeMs);
  observe.assertUnused(row.path);
  return `${closedFor(state,row.issue,now)}; uncited, settled and unused`;
}

// ---------------------------------------------------------------------------
// GitHub's issue and pull request states, by number.
// ---------------------------------------------------------------------------
type Timeline={nodes:{__typename:string;createdAt?:string}[]};
type Node={__typename:'Issue'|'PullRequest';state:string;timelineItems:Timeline}|null;
const BATCH=50;
// An issue's timeline has no MergedEvent: GitHub refuses that fragment on an issue.
const ISSUE_EVENTS='nodes { __typename ... on ClosedEvent { createdAt } ... on ReopenedEvent { createdAt } }';
const PULL_EVENTS='nodes { __typename ... on ClosedEvent { createdAt } ... on ReopenedEvent { createdAt } ... on MergedEvent { createdAt } }';
export function stateQuery(numbers:readonly number[]):string{
  const fields=numbers.map(n=>`n${n}: issueOrPullRequest(number:${n}) { __typename
    ... on Issue { state timelineItems(last:1,itemTypes:[CLOSED_EVENT,REOPENED_EVENT]) { ${ISSUE_EVENTS} } }
    ... on PullRequest { state timelineItems(last:1,itemTypes:[CLOSED_EVENT,REOPENED_EVENT,MERGED_EVENT]) { ${PULL_EVENTS} } } }`);
  return `query($owner:String!, $repo:String!) { repository(owner:$owner,name:$repo) { ${fields.join('\n')} } }`;
}

/** One response's states. A closed issue's time is its last close; a
 * reopened one is open; a merged or closed pull request's time is its last
 * merge or close. Only NOT_FOUND on one number is that number's own unknown;
 * any other error fails the read. */
export function parseStates(numbers:readonly number[],body:string):Map<number,IssueState>{
  const response=JSON.parse(body) as {data?:{repository?:Record<string,Node>|null};errors?:{type?:string;path?:unknown[]}[]};
  const repository=response.data?.repository;
  if(!repository)throw Error('incomplete GitHub response');
  const missing=new Set<string>();
  for(const error of response.errors??[]){
    const alias=error.path?.length===2&&error.path[0]==='repository'?error.path[1]:undefined;
    if(error.type!=='NOT_FOUND'||typeof alias!=='string')throw Error('GitHub error: '+JSON.stringify(error).slice(0,300));
    missing.add(alias);
  }
  const states=new Map<number,IssueState>();
  for(const number of numbers){
    const alias='n'+number,node=repository[alias];
    if(node===null&&missing.has(alias)){states.set(number,{error:`no issue or pull request #${number}`});continue;}
    if(!node||(node.__typename!=='Issue'&&node.__typename!=='PullRequest')){states.set(number,{error:'unexpected GitHub node'});continue;}
    const kind:IssueKind=node.__typename==='Issue'?'issue':'pull request';
    if(node.state==='OPEN'){states.set(number,{kind,open:true});continue;}
    const last=node.timelineItems?.nodes?.at(-1),closedAt=Date.parse(last?.createdAt??'');
    const closing=last?.__typename==='ClosedEvent'||kind==='pull request'&&last?.__typename==='MergedEvent';
    const ended=node.state==='CLOSED'||kind==='pull request'&&node.state==='MERGED';
    states.set(number,ended&&closing&&Number.isFinite(closedAt)?{kind,open:false,closedAt}:{error:`${kind} state ${node.state} without its closing event`});
  }
  return states;
}

/** gh prints a partial response and exits 1 when one number is not found. */
function readStates(repo:string,numbers:readonly number[]):Map<number,IssueState>{
  const states=new Map<number,IssueState>();
  for(let at=0;at<numbers.length;at+=BATCH){
    const batch=numbers.slice(at,at+BATCH);
    const result=spawnSync('gh',['api','graphql','-f','query='+stateQuery(batch),'-F','owner={owner}','-F','repo={repo}'],{cwd:repo,encoding:'utf8',maxBuffer:1<<26});
    if(result.error||!result.stdout?.trim())throw Error((result.error?.message??result.stderr?.trim())||`gh exit ${result.status}`);
    for(const [number,state] of parseStates(batch,result.stdout))states.set(number,state);
  }
  return states;
}

// ---------------------------------------------------------------------------
// Citations in Git: accepted main and open issues' local branches. Both are
// read by commit, so a read of the same commits is reused within a process.
// ---------------------------------------------------------------------------
type Blob={path:string;text:string};
function citationsOf(blobs:readonly Blob[],where:(path:string,line:number)=>string):Map<string,string>{
  const cited=new Map<string,string>();
  for(const blob of blobs)for(const {folder,line} of scratchMentions(blob.text))if(!cited.has(folder))cited.set(folder,where(blob.path,line));
  return cited;
}

/** Git's output; a grep that matches nothing (exit 1) is an empty answer. */
function liveGit(repo:string){
  return (args:string[],maxBuffer=1<<28)=>{
    const result=spawnSync('git',gitArguments(args),{cwd:repo,encoding:'utf8',maxBuffer});
    if(!result.error&&args[0]==='grep'&&result.status===1&&!result.stderr?.trim())return '';
    if(result.error||result.status!==0)throw Error(`git ${args[0]}: ${(result.error?.message??result.stderr?.trim())||'exit '+result.status}`);
    return result.stdout;
  };
}

/** The files `head` changed against its merge base with main that mention an issue folder, whole. */
function branchBlobs(git:ReturnType<typeof liveGit>,main:string,head:string):Blob[]{
  const base=git(['merge-base',main,head]).trim();
  const changed=git(['diff','--name-only','-z','--no-renames','--diff-filter=d',base,head]).split('\0').filter(Boolean);
  const blobs:Blob[]=[];
  for(let at=0;at<changed.length;at+=500){
    const spec=changed.slice(at,at+500).map(path=>':(literal)'+path);
    const listed=git(['grep','--no-color','--no-textconv','-I','-l','-z','-E',SCRATCH_FOLDER_PATTERN,head,'--',...spec]);
    for(const name of listed.split('\0').filter(Boolean)){
      if(!name.startsWith(head+':'))throw Error('git grep named '+name+' outside '+head);
      const path=name.slice(head.length+1);
      blobs.push({path,text:git(['show',head+':'+path])});
    }
  }
  return blobs;
}

export function liveIssueScratch(repo:string):IssueScratchObservations{
  const git=liveGit(repo);
  const mains=new Map<string,ScratchCitations>(),branches=new Map<string,ScratchCitations>();
  return {
    main:()=>{
      const reader=acceptedRevision(repo);
      if('error' in reader)throw Error('accepted main unreadable ('+reader.error+')');
      let cited=mains.get(reader.revision);
      if(!cited){
        const blobs=reader.files(TREE,SCRATCH_FOLDER_PATTERN);
        if('error' in blobs)throw Error('main citations unreadable ('+blobs.error+')');
        cited=citationsOf(blobs,(path,line)=>`cited on main by ${path}:${line}`);
        mains.set(reader.revision,cited);
      }
      return cited;
    },
    branches:numbers=>{
      const open=new Set(numbers),cited=new Map<string,string>();
      const main=git(['rev-parse','--verify','refs/heads/main^{commit}']).trim();
      const refs=git(['for-each-ref','--format=%(refname:short)%00%(objectname)','refs/heads/']).split('\n').filter(Boolean);
      for(const ref of refs.sort()){
        const [branch,head]=ref.split('\0') as [string,string];
        const issue=issueOfBranch(branch);
        if(issue===null||!open.has(issue))continue;
        const key=main+' '+head;
        let found=branches.get(key);
        if(!found){
          found=citationsOf(branchBlobs(git,main,head),(path,line)=>`cited by branch ${branch} of open issue #${issue} in ${path}:${line}`);
          branches.set(key,found);
        }
        for(const [folder,why] of found)if(!cited.has(folder))cited.set(folder,why);
      }
      return cited;
    },
    states:numbers=>readStates(repo,numbers),
    assertUnused:assertUnusedFolder,
  };
}
