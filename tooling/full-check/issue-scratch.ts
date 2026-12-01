// Issue-named scratch (~/.cache/nts-scratch/<N> and ~/.cache/nts-<N>-scratch):
// the hourly sweep's issue-scratch kind (docs/workflow.md, The machine: "the
// full check sweeps its approved leftovers"). A folder goes once its issue
// (or pull request) N has been closed for three days, nothing inside it
// changed for three days, no live process uses it, and nothing cites it:
// no committed file on main, no file an open issue's local branch changed,
// and no open issue's body or comment. Every other folder is kept and named
// with its reason; an observation that cannot be read keeps the folder as a
// note. An issue a landed commit closed waits for verified instead: its
// three days start when the full check's verified ref first contained that
// commit, since a red full check reverts it and reopens the issue; a commit
// main has reverted keeps its folder. The sweep reads the open issues once
// per sweep, shared with the other kinds, and every other guard again just
// before each removal.
import {spawnSync} from 'node:child_process';
import {lstatSync,realpathSync} from 'node:fs';
import {dirname,resolve} from 'node:path';
import {acceptedRevision,acceptedRevisionData} from '../gate/accepted-revision-data.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {issueOfBranch} from '../tasks/branch.ts';
import type {PrepareSweep,Removable} from './count.ts';
import {revertedBy} from './git.ts';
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
/** The commit that closed an issue (a landing, or a merged pull request's merge
 * commit); null for a close by hand; an error for a closer GitHub names but
 * this cannot resolve to a commit. */
export type Closer=string|null|{error:string};
/** What GitHub says of number N, or why it could not say. */
export type IssueState={kind:IssueKind;open:true}|{kind:IssueKind;open:false;closedAt:number;closer:Closer}|{error:string};
/** Whether the full check's verified ref contains a commit, and since when. */
export type Verified={contained:false}|{contained:true;since:number};

/** The facts the kind reads. Each throws when its source cannot be read whole. */
export type IssueScratchObservations={
  /** Mentions in committed files of accepted main. */
  main():ScratchCitations;
  /** Mentions in the files the local branches of these open issues changed against main. */
  branches(open:readonly number[]):ScratchCitations;
  /** GitHub's state of each number; one it cannot resolve is that number's error. */
  states(numbers:readonly number[]):ReadonlyMap<number,IssueState>;
  /** Whether verified contains this commit and when it first did; throws when
   * verified, the commit or that time cannot be read. */
  verified(commit:string):Verified;
  /** The commit on main that reverts this one (git.ts's revertedBy reads its
   * message), or null; throws when main cannot be read. */
  reverted(commit:string):string|null;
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
  /** A fresh read of the open issues' texts, once per sweep (SweepShared). */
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

type Closed=Extract<IssueState,{open:false}>;
/** Facts the sweep checked immediately before authorizing an issue folder's removal. */
export type IssueScratchRemoval={
  issue:number;
  state:Closed;
  citations:'uncited';
  reason:string;
  /** Revalidate the local guards after publishing the removal receipt. */
  assertFolder():void;
};
/** When the three days of a closed issue start, and how to say it; or why it
 * is kept, as a note (unknown) or a notice (known and kept). */
type Window={start:number;said:string}|{keep:'note'|'notice';why:string};
function closedWindow(state:Closed,issue:number,now:number,observe:IssueScratchObservations):Window{
  const closed=`${state.kind} #${issue} closed ${age(now-state.closedAt)} days ago`;
  const {closer}=state;
  if(closer===null)return {start:state.closedAt,said:closed};
  if(typeof closer==='object')return {keep:'note',why:`closer of #${issue} unresolved (${closer.error})`};
  const sha=closer.slice(0,12);
  let verified:Verified;
  try{verified=observe.verified(closer);}
  catch(error){return {keep:'note',why:`#${issue} landed as ${sha}; verified containment unknown (${message(error)})`};}
  if(!verified.contained)return {keep:'notice',why:`${closed}; landed as ${sha}, not yet verified`};
  let revert:string|null;
  try{revert=observe.reverted(closer);}
  catch(error){return {keep:'note',why:`#${issue} landed as ${sha}; its revert on main unknown (${message(error)})`};}
  if(revert)return {keep:'notice',why:`${closed}; landed as ${sha}, reverted on main by ${revert.slice(0,12)}`};
  const start=Math.max(state.closedAt,verified.since);
  return {start,said:`${closed}; landed as ${sha}, verified ${age(now-verified.since)} days ago`};
}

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
  // The sweep's one read of the open issues, which recheck reads its
  // open-issue state and mentions from.
  let snapshot:readonly OpenIssueText[]|undefined;
  const prepareSweep:PrepareSweep=shared=>{snapshot=undefined;snapshot=shared(context.readOpenIssues);return ()=>{};};
  const texts=()=>{if(!snapshot)throw Error('open issue texts not read for this sweep');return snapshot;};
  let states:ReadonlyMap<number,IssueState>;
  try{states=observe.states([...new Set(rest.map(row=>row.issue))]);}
  catch(error){note(rest,`retention not counted (issue state: ${message(error)})`);return out;}
  for(const row of rest){
    const state=states.get(row.issue)??{error:'not read'};
    if('error' in state){note([row],`state of #${row.issue} unknown (${state.error})`);continue;}
    if(state.open){out.notices.push(`kept ${display(row.path)}: ${state.kind} #${row.issue} is open`);continue;}
    const window=closedWindow(state,row.issue,now,observe);
    if('keep' in window){(window.keep==='note'?out.notes:out.notices).push(`kept ${display(row.path)}: ${window.why}`);continue;}
    if(now-window.start<=CLOSED_DAYS*DAY){
      out.notices.push(`kept ${display(row.path)}: ${window.said}; removed ${CLOSED_DAYS} days after ${window.start===state.closedAt?'the close':'verified contained it'}`);continue;
    }
    let identity:ReturnType<typeof physicalFolder>;
    try{identity=physicalFolder(row.path);settledFor(row.path,now,identity.dev,identity.mtimeMs);observe.assertUnused(row.path);}
    catch(error){out.notices.push(`kept ${display(row.path)}: ${message(error)}`);continue;}
    const why=`${window.said}; nothing on main, an open issue's branch or an open issue cites it`;
    out.red.push(`${display(row.path)}: ${why}; the sweep removes it`);
    out.removable.push({path:row.path,why,prepareSweep,recheck:()=>recheck(row,identity,context,observe,texts())});
  }
  return out;
}

/** Every guard, read again just before the removal: a change since the count
 * keeps the folder. The open issues' texts are this sweep's one snapshot. */
function recheck(row:IssueFolder,identity:{dev:number;ino:number},context:IssueScratchContext,observe:IssueScratchObservations,texts:readonly OpenIssueText[]):IssueScratchRemoval{
  // The count's clock: time only moves on, so its ages are the cautious ones.
  const {now}=context;
  if(texts.some(issue=>issue.number===row.issue))throw Error(`issue #${row.issue} is open`);
  const cited=scratchCitations(observe,texts).get(row.folder);
  if(cited)throw Error(cited);
  const state=observe.states([row.issue]).get(row.issue)??{error:'not read'};
  if('error' in state)throw Error(`state of #${row.issue} unknown (${state.error})`);
  if(state.open)throw Error(`${state.kind} #${row.issue} is open`);
  const window=closedWindow(state,row.issue,now,observe);
  if('keep' in window)throw Error(window.why);
  if(now-window.start<=CLOSED_DAYS*DAY)throw Error(window.said);
  const assertFolder=()=>{
    const current=physicalFolder(row.path);
    if(current.dev!==identity.dev||current.ino!==identity.ino)throw Error('folder changed since count');
    settledFor(row.path,now,current.dev,current.mtimeMs);
    observe.assertUnused(row.path);
  };
  assertFolder();
  return {issue:row.issue,state,citations:'uncited',reason:`${window.said}; uncited, settled and unused`,assertFolder};
}

// ---------------------------------------------------------------------------
// GitHub's issue and pull request states, by number.
// ---------------------------------------------------------------------------
type CloserNode={__typename:string;oid?:string;mergeCommit?:{oid?:string}|null}|null;
type Timeline={nodes:{__typename:string;createdAt?:string;closer?:CloserNode}[]};
type Node={__typename:'Issue'|'PullRequest';state:string;mergeCommit?:{oid?:string}|null;timelineItems:Timeline}|null;
const COMMIT=/^[0-9a-f]{40}$/;
/** An issue's closer as a commit: a landing names the commit, a pull request its merge commit. */
function closerOf(node:Node&{},last:Timeline['nodes'][number]):Closer{
  if(node.__typename==='PullRequest'){
    if(node.state!=='MERGED')return null;
    const oid=node.mergeCommit?.oid;
    return oid&&COMMIT.test(oid)?oid:{error:'merged pull request without its merge commit'};
  }
  if(!('closer' in last))return {error:'close event without its closer'};
  const closer=last.closer;
  if(closer===null||closer===undefined)return null;
  const oid=closer.__typename==='Commit'?closer.oid:closer.__typename==='PullRequest'?closer.mergeCommit?.oid:undefined;
  return oid&&COMMIT.test(oid)?oid:{error:`closer ${closer.__typename} names no commit`};
}
const BATCH=50;
// An issue's timeline has no MergedEvent: GitHub refuses that fragment on an issue.
const CLOSER='closer { __typename ... on Commit { oid } ... on PullRequest { mergeCommit { oid } } }';
const ISSUE_EVENTS=`nodes { __typename ... on ClosedEvent { createdAt ${CLOSER} } ... on ReopenedEvent { createdAt } }`;
const PULL_EVENTS='nodes { __typename ... on ClosedEvent { createdAt } ... on ReopenedEvent { createdAt } ... on MergedEvent { createdAt } }';
export function stateQuery(numbers:readonly number[]):string{
  const fields=numbers.map(n=>`n${n}: issueOrPullRequest(number:${n}) { __typename
    ... on Issue { state timelineItems(last:1,itemTypes:[CLOSED_EVENT,REOPENED_EVENT]) { ${ISSUE_EVENTS} } }
    ... on PullRequest { state mergeCommit { oid } timelineItems(last:1,itemTypes:[CLOSED_EVENT,REOPENED_EVENT,MERGED_EVENT]) { ${PULL_EVENTS} } } }`);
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
    states.set(number,ended&&closing&&Number.isFinite(closedAt)?{kind,open:false,closedAt,closer:closerOf(node,last!)}:{error:`${kind} state ${node.state} without its closing event`});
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

// ---------------------------------------------------------------------------
// When verified first contained a commit. The full check is verified's one
// writer (service.ts: update-ref -m "full check: the core is green", a
// compare-and-swap), and each update leaves a reflog entry with the commit
// and the time it moved. Walking the reflog from its newest entry back while
// each entry contains the commit gives the first move that brought it in. A
// reflog that ends while still containing it gives its oldest entry's time,
// which is no earlier than the truth, so the window only waits longer.
// ---------------------------------------------------------------------------
const VERIFIED='refs/heads/verified';
/** Whether `ancestor` is in `head`, by Git; a commit Git cannot resolve fails the read. */
function ancestry(repo:string){
  const known=new Map<string,boolean>();
  return (ancestor:string,head:string)=>{
    const key=ancestor+' '+head;
    let found=known.get(key);
    if(found===undefined){
      const result=spawnSync('git',gitArguments(['merge-base','--is-ancestor',ancestor,head]),{cwd:repo,encoding:'utf8'});
      if(result.error||result.status!==0&&result.status!==1)throw Error(`git merge-base: ${(result.error?.message??result.stderr?.trim())||'exit '+result.status}`);
      found=result.status===0;known.set(key,found);
    }
    return found;
  };
}

function liveVerified(repo:string,commit:string,contains:(ancestor:string,head:string)=>boolean):Verified{
  const git=liveGit(repo);
  const head=git(['rev-parse','--verify',VERIFIED+'^{commit}']).trim();
  if(!contains(commit,head))return {contained:false};
  const entries=git(['log','-g','--format=%H%x00%gd','--date=unix',VERIFIED]).split('\n').filter(Boolean).map(line=>{
    const [sha,selector]=line.split('\0'),at=/@\{([0-9]+)\}$/.exec(selector??'');
    if(!sha||!COMMIT.test(sha)||!at)throw Error('unreadable verified reflog entry '+JSON.stringify(line.slice(0,120)));
    return {sha,at:Number(at[1])*1000};
  });
  if(entries[0]?.sha!==head)throw Error('verified reflog does not end at verified');
  let since:number|undefined;
  for(const entry of entries){if(!contains(commit,entry.sha))break;since=entry.at;}
  return {contained:true,since:since!};
}

/** The commit on main whose message reverts `commit` by the repository's one
 * revert rule (git.ts's revertedBy, which also reads `git revert -m 1`'s
 * "This reverts commit <sha>, reversing changes made to ..."). The grep only
 * narrows the candidates. */
function revertOnMain(git:ReturnType<typeof liveGit>,commit:string):string|null{
  const listed=git(['log','--format=%H%x00%B%x1e','--fixed-strings','--grep=This reverts commit '+commit,'refs/heads/main']);
  for(const record of listed.split('\x1e')){
    const at=record.indexOf('\0');if(at<0)continue;
    const sha=record.slice(0,at).trim();
    if(COMMIT.test(sha)&&revertedBy(record.slice(at+1)).includes(commit))return sha;
  }
  return null;
}

export function liveIssueScratch(repo:string):IssueScratchObservations{
  const git=liveGit(repo),contains=ancestry(repo);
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
    verified:commit=>liveVerified(repo,commit,contains),
    reverted:commit=>revertOnMain(git,commit),
    assertUnused:assertUnusedFolder,
  };
}
