// Issue-named scratch (~/.cache/nts-scratch/<N> and ~/.cache/nts-<N>-scratch):
// the hourly sweep's issue-scratch kind (docs/workflow.md, The machine: "the
// full check sweeps its approved leftovers"). A folder goes once its issue
// (or pull request) N has been closed for three days, nothing inside it
// changed for three days, no live process uses it, and nothing cites it:
// no committed file on main, no file an open issue's local branch changed,
// and no open issue's body or comment. A folder that passes every other
// guard but is cited loses only its regenerable build output outside the
// paths its citations name (build-output.ts, deletion kind 15); it is never
// removed whole. A published count names each such entry in a manifest its
// report links, and a sweep removes it only half an hour after that
// publication (ANNOUNCED_MS). Every other folder is kept and named with its reason; an
// observation that cannot be read keeps the folder as a note. An issue a landed commit closed waits for verified instead: its
// three days start when the full check's verified ref first contained that
// commit, since a red full check reverts it and reopens the issue; a commit
// main has reverted keeps its folder. The sweep reads the open issues once
// per sweep, shared with the other kinds, and every other guard again just
// before each removal.
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {existsSync,lstatSync,readdirSync,readFileSync,realpathSync,rmSync} from 'node:fs';
import {dirname,join,posix,resolve} from 'node:path';
import {acceptedRevision,acceptedRevisionData} from '../gate/accepted-revision-data.ts';
import {besideBinaries,planBuildOutput,reclaimable,removeBuildOutput,type BuildPlan,type Cited,type DigestMemo,type Kept,type Output,type Settled} from './build-output.ts';
import {durableBytes,durableRecord} from '../gate/durable-record.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {issueOfBranch} from '../tasks/branch.ts';
import type {PrepareSweep,Removable} from './count.ts';
import {revertedBy} from './git.ts';
import {absoluteSpellings,expandBraces,readLinkedRecords,SCRATCH_FOLDER_PATTERN,scratchMentions,textSpellings,variants} from './keep.ts';
import type {OpenIssueText} from './open-issues.ts';
import {assertUnusedFolder} from './run-retention.ts';
import {settled} from './settled.ts';

const DAY=86_400_000;
/** How long an issue stays closed, and its folder unchanged, before the sweep removes the folder. */
export const CLOSED_DAYS=3;
const TREE=acceptedRevisionData(new URL('../..',import.meta.url));

/** An issue folder the count found: its path, cache-relative name and issue number. */
export type IssueFolder={path:string;folder:string;issue:number};
/** One text that cites a folder, and where it stands. */
export type CitingText={where:string;text:string};
/** Where a folder is cited: the first place, said as a reason, and every
 * citing text, read when a prune needs them; reading them may throw. */
export type Citing={why:string;texts:()=>readonly CitingText[]};
/** Folder name to its citations. */
export type ScratchCitations=ReadonlyMap<string,Citing>;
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
  /** The counts' announced prunes. Without it a cited folder is kept whole
   * and its build output is not judged (a reader that removes nothing). */
  announcements?:PruneAnnouncements;
};

/** How long after a published count names an entry a sweep may remove
 * it: half the hourly count's period, so the pass that first names an
 * entry only reports it and the next pass's sweep removes it. */
export const ANNOUNCED_MS=30*60_000;
/** A manifest of a folder's proposed removals, by its path and SHA-256. */
export type Manifest={path:string;sha256:string};
/** A published count: when its report was written, and its lines. */
export type Publication={at:number;lines:readonly string[]};
/** Each folder's announced build output: an entry's key (announcementKey)
 * and when a published count first named it. */
export type PruneAnnouncements={
  /** The folder's announced entries, empty when none; throws when unreadable. */
  read(folder:string):ReadonlyMap<string,number>;
  /** Writes the exact proposed entries of a folder, content-addressed, for
   * the count's report to link before anything starts their wait. */
  manifest(folder:string,outputs:readonly Output[]):Manifest;
  /** The folder's announced entries now; an empty map forgets the folder.
   * Only a published count writes (IssueScratchLines' `announce`). */
  write(folder:string,entries:ReadonlyMap<string,number>):void;
  /** Forgets every folder and manifest but these. */
  retain(folders:ReadonlySet<string>,manifests:ReadonlySet<string>):void;
};
/** An entry as announced: its path, kind and identity, and a cargo target's whole inventory. */
export const announcementKey=(output:Output)=>[output.kind,output.path,output.identity,
  output.inside?createHash('sha256').update(JSON.stringify(output.inside)).digest('hex'):''].join('\0');

/** Announcements as one durable file per folder under `dir`, and the
 * manifests the counts link under `dir/manifests`, named by their SHA-256. */
export function liveAnnouncements(dir:string):PruneAnnouncements{
  const file=(folder:string)=>join(dir,encodeURIComponent(folder)+'.json'),manifests=join(dir,'manifests');
  const read=(folder:string)=>{
    let text:string;
    try{text=readFileSync(file(folder),'utf8');}
    catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return new Map<string,number>();throw error;}
    const record=JSON.parse(text) as {version?:number;folder?:string;entries?:Record<string,string>};
    if(record.version!==1||record.folder!==folder||typeof record.entries!=='object'||record.entries===null)throw Error(`announcement ${file(folder)} unreadable`);
    const entries=new Map<string,number>();
    for(const [key,at] of Object.entries(record.entries)){
      const when=Date.parse(at);
      if(!Number.isFinite(when))throw Error(`announcement ${file(folder)} unreadable`);
      entries.set(key,when);
    }
    return entries;
  };
  return {
    read,
    manifest:(folder,outputs)=>{
      const text=JSON.stringify({version:1,folder,entries:outputs.map(output=>({path:output.path,kind:output.kind,bytes:output.bytes,
        mtime:new Date(output.mtimeMs).toISOString(),identity:output.identity,...(output.inside?{inside:output.inside.length}:{})}))})+'\n';
      const sha256=createHash('sha256').update(text).digest('hex'),path=join(manifests,sha256+'.json');
      if(!existsSync(path))durableBytes(path,text);
      return {path,sha256};
    },
    write:(folder,entries)=>{
      if(!entries.size){rmSync(file(folder),{force:true});return;}
      const known=read(folder);
      if(known.size===entries.size&&[...entries].every(([key,at])=>known.get(key)===at))return;
      durableRecord(file(folder),{version:1,folder,entries:Object.fromEntries([...entries].map(([key,at])=>[key,new Date(at).toISOString()]))},{compact:true});
    },
    retain:(folders,kept)=>{
      const names=(at:string)=>{try{return readdirSync(at);}catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return [];throw error;}};
      for(const name of names(dir)){
        if(!name.endsWith('.json'))continue;
        let folder:string;try{folder=decodeURIComponent(name.slice(0,-'.json'.length));}catch{continue;}
        if(!folders.has(folder))rmSync(join(dir,name),{force:true});
      }
      for(const name of names(manifests))if(/^[0-9a-f]{64}\.json$/.test(name)&&!kept.has(name.slice(0,64)))rmSync(join(manifests,name),{force:true});
    },
  };
}
/** `removable` holds whole uncited folders, `prunable` the cited folders
 * whose build output goes; a cited folder is never in `removable`.
 * `announce`, present with an announcement store, records this judgment's
 * announcements once the report that names them is published: only a
 * folder whose line (linking its manifest) the published lines hold, each
 * new entry stamped with the publication's time, so no entry's wait starts
 * before a published report has shown it. */
export type IssueScratchLines={red:string[];notes:string[];notices:string[];removable:Removable[];prunable:Removable[];announce?:(published:Publication)=>void};

const message=(error:unknown)=>error instanceof Error?error.message:String(error);
const age=(ms:number)=>(ms/DAY).toFixed(1);

/** Every folder cited anywhere retention looks, with the first reason: main,
 * then open issues' branches, then open issues' texts. */
export function scratchCitations(observe:IssueScratchObservations,texts:readonly OpenIssueText[]):Map<string,Citing>{
  const cited=new Map<string,Citing>();
  const add=(folder:string,citing:Citing)=>{
    const known=cited.get(folder);
    cited.set(folder,known?{why:known.why,texts:()=>[...known.texts(),...citing.texts()]}:citing);
  };
  for(const [folder,citing] of observe.main())add(folder,citing);
  for(const [folder,citing] of observe.branches(texts.map(issue=>issue.number)))add(folder,citing);
  for(const issue of texts){
    const where=`open issue #${issue.number}`,text=[{where,text:issue.text}];
    for(const folder of new Set(scratchMentions(issue.text).map(mention=>mention.folder)))add(folder,{why:`mentioned by ${where}`,texts:()=>text});
  }
  return cited;
}

/** What one citing text names relative to any folder, read once per text. */
type TextFacts={relative:ReadonlySet<string>;globs:readonly {regexp:RegExp;depth:number}[];digests:ReadonlySet<string>};
const textFacts=new WeakMap<CitingText,TextFacts>();
/** A spelling as a path inside a folder, or null when it leaves the folder or names its root. */
function cleanPath(path:string):string|null{
  const normal=posix.normalize(path.replace(/^\.\//,'')).replace(/\/+$/,'');
  return normal===''||normal==='.'||normal.startsWith('/')||normal.split('/').includes('..')?null:normal;
}
const globOf=(path:string)=>new RegExp('^'+path.split('/').map(part=>
  part.replace(/[.+^${}()|[\]\\]/g,'\\$&').replace(/\*/g,'[^/]*').replace(/\?/g,'[^/]')).join('/')+'$');
/** Each spelling's variants, braces expanded, as literal paths or globs. */
function spellingPaths(raws:Iterable<string>,relative:boolean,literal:Set<string>,globs:{regexp:RegExp;depth:number}[]):void{
  for(const raw of raws)for(const variant of variants(raw)){
    if(relative&&(/\s|:\/\//.test(variant)||/^[/~$-]/.test(variant)||variant.length>4096))continue;
    for(const expanded of expandBraces(variant)){
      const path=cleanPath(expanded);
      if(path===null)continue;
      if(/[*?]/.test(path))globs.push({regexp:globOf(path),depth:path.split('/').length-1});else literal.add(path);
    }
  }
}
function factsOf(citing:CitingText):TextFacts{
  let facts=textFacts.get(citing);
  if(!facts){
    const {relative:raws,digests}=textSpellings(citing.text),relative=new Set<string>(),globs:{regexp:RegExp;depth:number}[]=[];
    spellingPaths(raws,true,relative,globs);
    facts={relative,globs,digests};
    textFacts.set(citing,facts);
  }
  return facts;
}

/** What a folder's citing texts name inside it (keep.ts's spellings, the
 * ones scratch-prune.ts resolves): a path after the folder in any home or
 * cache spelling; a relative path, against the folder root or a path the
 * texts name absolutely, braces expanded; `*` and `?` within one component;
 * and every SHA-256 the texts give. A bare mention of the folder is an
 * anchor that names nothing by itself. */
export function citedPaths(texts:readonly CitingText[],folder:string):Cited{
  const absolute=new Set<string>(),absoluteGlobs:{regexp:RegExp;depth:number}[]=[],digests=new Set<string>();
  const facts=texts.map(factsOf);
  for(const {text} of texts)spellingPaths(absoluteSpellings(text,folder).map(spelling=>spelling.path),false,absolute,absoluteGlobs);
  for(const fact of facts)for(const digest of fact.digests)digests.add(digest);
  // One set for the folder: every walked entry asks it.
  const spelled=new Set<string>(facts.length===1?facts[0]!.relative:facts.flatMap(fact=>[...fact.relative]));
  // A glob matches only paths of its own number of components: each path
  // tries only those, not every spelling a text gives that holds a `*`.
  const bucket=(globs:readonly {regexp:RegExp;depth:number}[])=>{
    const by=new Map<number,RegExp[]>();
    for(const {regexp,depth} of globs){const at=by.get(depth);if(at)at.push(regexp);else by.set(depth,[regexp]);}
    return by;
  };
  const depth=(path:string)=>{let n=0;for(let at=path.indexOf('/');at>=0;at=path.indexOf('/',at+1))n++;return n;};
  const globs=bucket(facts.flatMap(fact=>fact.globs)),baseGlobs=bucket(absoluteGlobs);
  const matches=(by:Map<number,RegExp[]>,path:string)=>by.size>0&&(by.get(depth(path))?.some(glob=>glob.test(path))??false);
  const relative=(path:string)=>spelled.has(path)||matches(globs,path);
  const base=(path:string)=>absolute.has(path)||matches(baseGlobs,path);
  const known=new Map<string,boolean>();
  const named=(path:string)=>{
    if(base(path)||relative(path))return true;
    for(let at=path.indexOf('/');at>0;at=path.indexOf('/',at+1))if(base(path.slice(0,at))&&relative(path.slice(at+1)))return true;
    return false;
  };
  return {digests,names:path=>{let found=known.get(path);if(found===undefined){found=named(path);known.set(path,found);}return found;}};
}

/** The folder is an owned, physical directory on its parent's device. */
function physicalFolder(path:string){
  const info=lstatSync(path);
  if(!info.isDirectory()||info.uid!==process.getuid?.()||realpathSync(path)!==resolve(path)||info.dev!==lstatSync(dirname(path)).dev)
    throw Error('not an owned physical directory on its parent\'s device');
  return info;
}

const UNSETTLED=`an entry changed within ${CLOSED_DAYS} days`;
function settledFor(path:string,now:number,dev:number,mtimeMs:number):void{
  const since=now-CLOSED_DAYS*DAY;
  if(mtimeMs>since||!settled(path,since,dev))throw Error(UNSETTLED);
}
/** A cited folder's settled proof is its plan's own walk; this is the folder's own time. */
function settledRoot(now:number,mtimeMs:number):Settled{
  const since=now-CLOSED_DAYS*DAY;
  if(mtimeMs>since)throw Error(UNSETTLED);
  return {since,why:UNSETTLED};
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
/** Facts the sweep checked immediately before pruning a cited folder's
 * build output: what goes, each entry unchanged and still uncited since the
 * count, and the cited paths that stay. */
export type IssueScratchPrune={
  issue:number;
  state:Closed;
  citations:'cited'|'uncited';
  /** The owner's approval this removal carries out. */
  deletionKind:15;
  reason:string;
  /** The topmost entries the citations name. */
  cited:string[];
  /** The build output a citation keeps, and how: by name, link or digest. */
  kept:Kept[];
  remove:Output[];
  /** Revalidate the local guards after publishing the removal receipt. */
  assertFolder():void;
  /** Removes `remove`, each entry checked just before it goes
   * (build-output.ts's removeBuildOutput), pushing each to `removed`. */
  removeAll(removed:Output[]):void;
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

const GIB=2**30;
const kinds=(outputs:readonly Output[])=>{
  const counts=new Map<string,number>();
  for(const output of outputs)counts.set(output.kind,(counts.get(output.kind)??0)+1);
  return [...counts].sort().map(([kind,n])=>`${n} ${kind}`).join(', ');
};
const listed=(paths:readonly string[],limit=8)=>paths.length?paths.slice(0,limit).join(', ')+(paths.length>limit?`, +${paths.length-limit} more`:''):'none';
/** One prune as the count says it: how much goes, how old, and what stays. */
export function describePrune(plan:BuildPlan,now:number):string{
  const bytes=plan.remove.reduce((sum,output)=>sum+output.bytes,0),newest=Math.max(...plan.remove.map(output=>output.mtimeMs));
  const kept=plan.keptCited.length?`; ${plan.keptCited.length} cited build outputs stay`:'';
  return `${plan.remove.length} regenerable build outputs (${(bytes/GIB).toFixed(2)} GiB, newest ${age(now-newest)} days old: ${kinds(plan.remove)}) outside its cited paths (${listed(plan.cited)})${kept}`;
}

/** The kind's lines and removals for the issue folders of one count. */
export function judgeIssueScratch(folders:readonly IssueFolder[],context:IssueScratchContext):IssueScratchLines{
  const out:IssueScratchLines={red:[],notes:[],notices:[],removable:[],prunable:[]};
  if(!folders.length)return out;
  const {display,now,observe}=context;
  const note=(rows:readonly IssueFolder[],why:string)=>out.notes.push(...rows.map(row=>`kept ${display(row.path)}: ${why}`));
  if('error' in context.open){note(folders,`retention not counted (issue state: ${context.open.error})`);return out;}
  const open=new Set(context.open);
  const opened=folders.filter(row=>open.has(row.issue));
  if(opened.length)out.notices.push(`kept ${opened.length} issue scratch folder(s) whose issue is open: ${opened.map(row=>row.folder).join(', ')}`);
  const rest=folders.filter(row=>!open.has(row.issue));
  if(!rest.length)return out;
  if(!observe){note(rest,'retention not counted (issue scratch observations unavailable)');return out;}
  let cited:Map<string,Citing>;
  try{cited=scratchCitations(observe,context.openIssues());}
  catch(error){note(rest,`retention not counted (citations: ${message(error)})`);return out;}
  // The sweep's one read of the open issues, which recheck reads its
  // open-issue state and mentions from.
  let snapshot:readonly OpenIssueText[]|undefined;
  const prepareSweep:PrepareSweep=shared=>{snapshot=undefined;snapshot=shared(context.readOpenIssues);return ()=>{};};
  const texts=()=>{if(!snapshot)throw Error('open issue texts not read for this sweep');return snapshot;};
  let states:ReadonlyMap<number,IssueState>;
  try{states=observe.states([...new Set(rest.map(row=>row.issue))]);}
  catch(error){
    for(const row of rest){const citing=cited.get(row.folder);if(citing)out.notices.push(`kept ${display(row.path)}: ${citing.why}`);}
    note(rest.filter(row=>!cited.has(row.folder)),`retention not counted (issue state: ${message(error)})`);return out;
  }
  const {announcements}=context;
  const announced:{folder:string;line:string;manifest:Manifest;keys:string[];before:ReadonlyMap<string,number>}[]=[];
  for(const row of rest){
    const citing=cited.get(row.folder);
    if(citing&&!announcements){out.notices.push(`kept ${display(row.path)}: ${citing.why}`);continue;}
    const kept=(why:string)=>`kept ${display(row.path)}: ${citing?citing.why+'; ':''}${why}`;
    const state=states.get(row.issue)??{error:'not read'};
    if('error' in state){out.notes.push(kept(`state of #${row.issue} unknown (${state.error})`));continue;}
    if(state.open){out.notices.push(kept(`${state.kind} #${row.issue} is open`));continue;}
    const window=closedWindow(state,row.issue,now,observe);
    if('keep' in window){(window.keep==='note'?out.notes:out.notices).push(kept(window.why));continue;}
    if(now-window.start<=CLOSED_DAYS*DAY){
      out.notices.push(kept(`${window.said}; removed ${CLOSED_DAYS} days after ${window.start===state.closedAt?'the close':'verified contained it'}`));continue;
    }
    let identity:ReturnType<typeof physicalFolder>;
    try{
      identity=physicalFolder(row.path);
      // A cited folder's plan walks it once, proving it settled on the way.
      if(citing)settledRoot(now,identity.mtimeMs);else{settledFor(row.path,now,identity.dev,identity.mtimeMs);observe.assertUnused(row.path);}
    }
    catch(error){out.notices.push(kept(message(error)));continue;}
    if(!citing){
      const why=`${window.said}; nothing on main, an open issue's branch or an open issue cites it`;
      out.red.push(`${display(row.path)}: ${why}; the sweep removes it`);
      out.removable.push({path:row.path,why,prepareSweep,recheck:()=>recheck(row,identity,context,observe,texts())});
      continue;
    }
    const memo:DigestMemo=new Map();
    let plan:BuildPlan;
    try{plan=planBuildOutput(row.path,citedPaths(citing.texts(),row.folder),memo,settledRoot(now,identity.mtimeMs));}
    catch(error){
      if(message(error)===UNSETTLED)out.notices.push(kept(UNSETTLED));
      else out.notes.push(kept(`build output not judged (${message(error)})`));
      continue;
    }
    if(!plan.remove.length){out.notices.push(kept(`nothing regenerable outside its cited paths (${listed(plan.cited)})`));continue;}
    // An entry goes only half an hour after a published count first showed
    // it, in the manifest this line links. Whether a process uses the
    // folder is read by the sweep, before and after its receipt.
    let ready:Output[],before:ReadonlyMap<string,number>,manifest:Manifest;
    try{
      before=announcements!.read(row.folder);
      ready=reclaimable(besideBinaries(plan.remove.filter(output=>(before.get(announcementKey(output))??Infinity)<=now-ANNOUNCED_MS)));
      manifest=announcements!.manifest(row.folder,plan.remove);
    }
    catch(error){out.notes.push(kept(`build output not judged (announcements: ${message(error)})`));continue;}
    const why=`${window.said}; ${citing.why}; ${describePrune(plan,now)}; proposed paths in ${display(manifest.path)} (sha256 ${manifest.sha256})`;
    const announcedPart=!ready.length||ready.length===plan.remove.length?'':`; ${ready.length} of them shown by a count published at least ${ANNOUNCED_MS/60_000} minutes ago`;
    const line=!ready.length?`${display(row.path)}: ${why}; shown first here, a sweep ${ANNOUNCED_MS/60_000} minutes after this count is published removes them (deletion kind 15)`
      :`${display(row.path)}: ${why}${announcedPart}; the sweep removes ${ready.length===plan.remove.length?'them':'those'} (deletion kind 15)`;
    out.red.push(line);
    announced.push({folder:row.folder,line,manifest,keys:plan.remove.map(announcementKey),before});
    if(!ready.length)continue;
    const offered={...plan,remove:ready};
    out.prunable.push({path:row.path,why:why+announcedPart,prune:true,prepareSweep,recheck:()=>recheckPrune(row,identity,offered,memo,context,observe,texts())});
  }
  // Recorded once the count is published, for exactly the folders whose
  // line it published: a new entry's wait starts at the publication. Every
  // other folder forgets its announcements, so a folder that is cited,
  // reopened or changed again is shown again before it waits again.
  if(announcements)out.announce=published=>{
    const lines=new Set(published.lines),shown=announced.filter(folder=>lines.has(folder.line));
    for(const {folder,keys,before} of shown)announcements.write(folder,new Map(keys.map(key=>[key,before.get(key)??published.at])));
    announcements.retain(new Set(shown.map(folder=>folder.folder)),new Set(shown.map(folder=>folder.manifest.sha256)));
  };
  // A cited folder is pruned at most, never removed whole, by any path above.
  const citedPaths_=new Set(rest.filter(row=>cited.has(row.folder)).map(row=>row.path));
  const whole=out.removable.find(row=>citedPaths_.has(row.path));
  if(whole)throw Error(`issue scratch: cited folder ${display(whole.path)} judged removable whole`);
  return out;
}

/** The issue's state and window, read again; throws what keeps the folder. */
function closedAgain(row:IssueFolder,context:IssueScratchContext,observe:IssueScratchObservations,texts:readonly OpenIssueText[]):{state:Closed;said:string}{
  // The count's clock: time only moves on, so its ages are the cautious ones.
  const {now}=context;
  if(texts.some(issue=>issue.number===row.issue))throw Error(`issue #${row.issue} is open`);
  const state=observe.states([row.issue]).get(row.issue)??{error:'not read'};
  if('error' in state)throw Error(`state of #${row.issue} unknown (${state.error})`);
  if(state.open)throw Error(`${state.kind} #${row.issue} is open`);
  const window=closedWindow(state,row.issue,now,observe);
  if('keep' in window)throw Error(window.why);
  if(now-window.start<=CLOSED_DAYS*DAY)throw Error(window.said);
  return {state,said:window.said};
}

/** The folder's own guards. A whole removal walks it for settledness; a
 * prune's settled walk is its fresh plan, and each entry is checked again
 * just before it goes. */
function folderGuards(row:IssueFolder,identity:{dev:number;ino:number},now:number,observe:IssueScratchObservations,walk=true){
  return ()=>{
    const current=physicalFolder(row.path);
    if(current.dev!==identity.dev||current.ino!==identity.ino)throw Error('folder changed since count');
    if(walk)settledFor(row.path,now,current.dev,current.mtimeMs);else settledRoot(now,current.mtimeMs);
    observe.assertUnused(row.path);
  };
}

/** Every guard, read again just before the removal: a change since the count
 * keeps the folder. The open issues' texts are this sweep's one snapshot. */
function recheck(row:IssueFolder,identity:{dev:number;ino:number},context:IssueScratchContext,observe:IssueScratchObservations,texts:readonly OpenIssueText[]):IssueScratchRemoval{
  if(texts.some(issue=>issue.number===row.issue))throw Error(`issue #${row.issue} is open`);
  const cited=scratchCitations(observe,texts).get(row.folder);
  if(cited)throw Error(cited.why);
  const {state,said}=closedAgain(row,context,observe,texts);
  const assertFolder=folderGuards(row,identity,context.now,observe);
  assertFolder();
  return {issue:row.issue,state,citations:'uncited',reason:`${said}; uncited, settled and unused`,assertFolder};
}

const sameInside=(a:Output,b:Output)=>JSON.stringify(a.inside??null)===JSON.stringify(b.inside??null);
/** A prune's guards, read again just before it: the issue, the citations of
 * main, open branches and this sweep's open issue texts, the folder, and a
 * fresh plan. Only an entry both plans remove, unchanged, goes. */
function recheckPrune(row:IssueFolder,identity:{dev:number;ino:number},plan:BuildPlan,memo:DigestMemo,context:IssueScratchContext,observe:IssueScratchObservations,texts:readonly OpenIssueText[]):IssueScratchPrune{
  const {state,said}=closedAgain(row,context,observe,texts);
  const citing=scratchCitations(observe,texts).get(row.folder);
  const assertFolder=folderGuards(row,identity,context.now,observe,false);
  assertFolder();
  const fresh=planBuildOutput(row.path,citedPaths(citing?citing.texts():[],row.folder),memo,{since:context.now-CLOSED_DAYS*DAY,why:UNSETTLED});
  const now=new Map(fresh.remove.map(output=>[output.path,output]));
  // Emitted text goes only beside a binary that still goes.
  const remove=reclaimable(besideBinaries(plan.remove.filter(output=>{
    const current=now.get(output.path);
    return current!==undefined&&current.kind===output.kind&&current.identity===output.identity&&sameInside(current,output);
  })));
  if(!remove.length)throw Error('no planned build output is still uncited and unchanged');
  return {issue:row.issue,state,citations:citing?'cited':'uncited',deletionKind:15,cited:fresh.cited,kept:fresh.keptCited,remove,assertFolder,
    removeAll:removed=>removeBuildOutput(row.path,remove,removed),
    reason:`${said}; ${remove.length} of ${plan.remove.length} planned build outputs still uncited and unchanged, settled and unused`};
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
/** Each folder the blobs mention: the first mention as its reason, and every
 * blob that mentions it, with the files `linked` adds when a prune reads them. */
function citationsOf(blobs:readonly Blob[],where:(path:string,line:number)=>string,linked:(blobs:readonly Blob[])=>CitingText[]=()=>[]):Map<string,Citing>{
  // One CitingText per blob, so each text is read for spellings once.
  const texts=new Map<Blob,CitingText>(),textOf=(blob:Blob)=>{let text=texts.get(blob);if(!text){text={where:blob.path,text:blob.text};texts.set(blob,text);}return text;};
  const found=new Map<string,{why:string;blobs:Blob[]}>();
  for(const blob of blobs)for(const {folder,line} of scratchMentions(blob.text)){
    const known=found.get(folder);
    if(!known)found.set(folder,{why:where(blob.path,line),blobs:[blob]});
    else if(known.blobs.at(-1)!==blob)known.blobs.push(blob);
  }
  const cited=new Map<string,Citing>();
  for(const [folder,{why,blobs:citing}] of found){
    let read:readonly CitingText[]|undefined;
    cited.set(folder,{why,texts:()=>read??=[...citing.map(textOf),...linked(citing)]});
  }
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

function liveVerified(repo:string,commit:string,contains:(ancestor:string,head:string)=>boolean,descendantsOf=new Map<string,Set<string>>()):Verified{
  const git=liveGit(repo);
  const head=git(['rev-parse','--verify',VERIFIED+'^{commit}']).trim();
  if(!contains(commit,head))return {contained:false};
  const entries=git(['log','-g','--format=%H%x00%gd','--date=unix',VERIFIED]).split('\n').filter(Boolean).map(line=>{
    const [sha,selector]=line.split('\0'),at=/@\{([0-9]+)\}$/.exec(selector??'');
    if(!sha||!COMMIT.test(sha)||!at)throw Error('unreadable verified reflog entry '+JSON.stringify(line.slice(0,120)));
    return {sha,at:Number(at[1])*1000};
  });
  if(entries[0]?.sha!==head)throw Error('verified reflog does not end at verified');
  // The commits of verified's history that descend from `commit`, in one
  // read, rather than one ancestry query per entry: an entry among them
  // contains it. An entry outside verified's present history (had verified
  // ever moved back) reads as not containing it, which ends the walk sooner,
  // so the window only waits longer.
  // Read once per commit and head; the reflog is read every time.
  let descendants=descendantsOf.get(commit+' '+head);
  if(!descendants){
    descendants=new Set(git(['rev-list','--ancestry-path',`${commit}..${head}`]).split('\n').filter(Boolean));
    descendants.add(git(['rev-parse','--verify',commit+'^{commit}']).trim());
    descendantsOf.set(commit+' '+head,descendants);
  }
  let since:number|undefined;
  for(const entry of entries){if(!descendants.has(entry.sha))break;since=entry.at;}
  return {contained:true,since:since!};
}

/** Each commit main reverts, to the newest commit on main whose message
 * reverts it by the repository's one revert rule (git.ts's revertedBy,
 * which also reads `git revert -m 1`'s "This reverts commit <sha>,
 * reversing changes made to ..."). One read of main for every folder; the
 * grep only narrows the candidates. */
function revertsOnMain(git:ReturnType<typeof liveGit>,main:string):Map<string,string>{
  const listed=git(['log','--format=%H%x00%B%x1e','--fixed-strings','--grep=This reverts commit',main]);
  const reverts=new Map<string,string>();
  for(const record of listed.split('\x1e')){
    const at=record.indexOf('\0');if(at<0)continue;
    const sha=record.slice(0,at).trim();
    if(!COMMIT.test(sha))continue;
    for(const reverted of revertedBy(record.slice(at+1)))if(!reverts.has(reverted))reverts.set(reverted,sha);
  }
  return reverts;
}

export function liveIssueScratch(repo:string):IssueScratchObservations{
  const git=liveGit(repo),contains=ancestry(repo);
  const mains=new Map<string,ScratchCitations>(),branches=new Map<string,ScratchCitations>();
  // By the commits read: a commit's descendants by verified's head, main's reverts by main's.
  const descendants=new Map<string,Set<string>>(),reverts=new Map<string,Map<string,string>>();
  return {
    main:()=>{
      const reader=acceptedRevision(repo);
      if('error' in reader)throw Error('accepted main unreadable ('+reader.error+')');
      let cited=mains.get(reader.revision);
      if(!cited){
        const blobs=reader.files(TREE,SCRATCH_FOLDER_PATTERN);
        if('error' in blobs)throw Error('main citations unreadable ('+blobs.error+')');
        // One hop of the committed files a citing Markdown record links, as
        // scratch-prune.ts reads them: a companion may give a digest.
        const read=new Map<string,string|null>(),linkedTexts=new Map<string,CitingText>();
        cited=citationsOf(blobs,(path,line)=>`cited on main by ${path}:${line}`,citing=>{
          const linked=readLinkedRecords(reader,citing,read);
          // A companion main holds but Git cannot read may give a digest: the folder is not judged.
          if('error' in linked)throw Error(`linked record unreadable (${linked.error})`);
          return linked.map(record=>{
          // One CitingText per linked file: several folders' records link the same nightly run.
          let text=linkedTexts.get(record.path);
          if(!text){text={where:`${record.path} (linked from ${record.linkedFrom})`,text:record.text};linkedTexts.set(record.path,text);}
          return text;
          });
        });
        mains.set(reader.revision,cited);
      }
      return cited;
    },
    branches:numbers=>{
      const open=new Set(numbers),cited=new Map<string,Citing>();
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
        for(const [folder,citing] of found){
          const known=cited.get(folder);
          cited.set(folder,known?{why:known.why,texts:()=>[...known.texts(),...citing.texts()]}:citing);
        }
      }
      return cited;
    },
    states:numbers=>readStates(repo,numbers),
    verified:commit=>liveVerified(repo,commit,contains,descendants),
    reverted:commit=>{
      const main=git(['rev-parse','--verify','refs/heads/main^{commit}']).trim();
      let index=reverts.get(main);
      if(!index){index=revertsOnMain(git,main);reverts.set(main,index);}
      return index.get(commit)??null;
    },
    assertUnused:assertUnusedFolder,
  };
}
