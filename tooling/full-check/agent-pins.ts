// Workers' compiler pins (~/.cache/nts-pins/<key>, built by tooling/conformance/pin.ts):
// the hourly sweep's agent-pin kind (docs/workflow.md, The machine: "the
// full check sweeps its approved leftovers"; the owner's standing rule of
// 2026-12-19). A pin the full check did not build goes once all of these hold:
// its commit is neither main's nor verified's and no records run holds it;
// its folder and everything inside are more than three days old (pin.ts
// stamps the folder each time it hands a cached pin out, so this is the time
// since its last use); no live process or unit uses it; and nothing cites it.
//
// A citation is the pin's sha12 (the first twelve hex digits of its commit)
// not preceded by a hex digit: the path form `nts-pins/<key>`, the bare key
// and the full sha all match. It is read from the open issues' bodies and
// comments, every file on accepted main, the files an open issue's local
// branch changed and the commits it owns, and, through a per-file index
// (pin-citations.json, which rereads only files whose identity or ctime
// changed), the open issues' scratch and the summaries of the gate, landing
// and full-check runs that still exist. Any source that cannot be read whole keeps
// every agent pin, with one note. A pin whose provenance cannot be read, or
// does not name its own commit, is kept; a folder that is plainly no pin is
// only reported.
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {closeSync,lstatSync,openSync,readFileSync,readSync,readdirSync,readlinkSync,realpathSync,type BigIntStats} from 'node:fs';
import {dirname,join,relative,resolve} from 'node:path';
import {acceptedRevision} from '../gate/accepted-revision-data.ts';
import {durableRecord} from '../gate/durable-record.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {hostObservations} from '../gate/host-observations.ts';
import {issueOfBranch} from '../tasks/branch.ts';
import {layout as fullCheckLayout} from './layout.ts';
import type {OpenIssueText} from './open-issues.ts';
import {assertUnusedFolder} from './run-retention.ts';
import {assertNoUnitUsers} from '../gate/disk-reclamation.ts';
import {observeTreeProcesses,TreeOwnershipUnavailable} from '../landing/tree-users.ts';
import {settled,UnreadableEntry} from './settled.ts';

const DAY=86_400_000;
/** How long an agent pin, and everything in it, stays unchanged before the sweep removes it. */
export const AGENT_PIN_DAYS=3;
/** A pin folder's name: its commit's sha12, and its applied diff's when it has one (pin.ts keyOf). */
const PIN_KEY=/^([0-9a-f]{12})(?:\+[0-9a-f]{12})?$/;
/** A pin publishPin staged and never renamed into place. */
const PARTIAL=/^([0-9a-f]{12})(?:\+[0-9a-f]{12})?\.partial-[0-9]+$/;
const HEX=/[0-9a-f]{12,}/gi;
const message=(error:unknown)=>error instanceof Error?error.message:String(error);

/** Every sha12 a text names: each run of twelve or more hex digits, by its first twelve. */
export function sha12Mentions(text:string):Set<string>{
  const found=new Set<string>();
  for(const [run] of text.matchAll(HEX))found.add(run.slice(0,12).toLowerCase());
  return found;
}

/** sha12 to the first place that cites it, said as a reason. */
export type PinCitations=ReadonlyMap<string,string>;
/** The index pass's citations, or why it could not read its files whole this pass. */
export type IndexResult={cited:PinCitations;complete:true}|{complete:false;why:string};

/** The facts the agent-pin kind reads. Each throws when its source cannot be read whole. */
export type AgentPinObservations={
  /** Which of these sha12s a committed file of accepted main names. */
  main(sha12s:ReadonlySet<string>):PinCitations;
  /** Which of these sha12s an open issue's local branch names: a commit it owns, or a file it changed against main. */
  branches(open:readonly number[],sha12s:ReadonlySet<string>):PinCitations;
  /** The sha12s the open issues' scratch and the runs' summaries name, by the index pass. */
  files(open:readonly number[]):IndexResult;
  /** main, verified and the records runs' pins, read now. */
  refs():{main:string|null;verified:string|null;held:readonly string[]};
  /** Which of these folders a live process, a unit or a mount uses, each with why; throws when it cannot tell. */
  uses(paths:readonly string[]):ReadonlyMap<string,string>;
  /** Refuses a folder a live process, a unit or a mount uses (the sweep's recheck of one pin). */
  assertUnused(path:string):void;
};

/** One agent pin the count judged, by what the kind needs of it. */
export type AgentPin={path:string;name:string;sha12:string;mtimeMs:number};
export type AgentPinContext={
  now:number;
  display:(path:string)=>string;
  open:readonly number[]|{error:string};
  openIssues:()=>readonly OpenIssueText[];
  readOpenIssues:()=>readonly OpenIssueText[];
  observe?:AgentPinObservations;
};
export type AgentPinVerdict={line:string;removable?:{why:string;prepareSweep:(shared:<T>(read:()=>T)=>T)=>(path:string)=>void;recheck:()=>string}};

type Provenance={sha:string;built_by?:string};
/** The pin's own record, or why it cannot be trusted. */
export function pinProvenance(path:string):Provenance|{error:string}{
  let record:unknown;
  try{record=JSON.parse(readFileSync(join(path,'provenance.json'),'utf8'));}
  catch(error){return {error:`provenance unreadable (${(error as NodeJS.ErrnoException).code??message(error)})`};}
  const sha=(record as {sha?:unknown})?.sha;
  if(typeof sha!=='string'||!/^[0-9a-f]{40}$/.test(sha))return {error:'provenance names no commit'};
  return record as Provenance;
}

/** An entry of the pins folder that is neither pin.ts's own nor main's, verified's or held: what the kind makes of it. */
export type PinEntry={kind:'agent';pin:AgentPin}|{kind:'kept';why:string}|{kind:'full-check'}|{kind:'no-pin'};
export function classifyPin(path:string,name:string,mtimeMs:number):PinEntry{
  const partial=PARTIAL.exec(name);
  // publishPin writes provenance.json last: a staged pin that never moved has none.
  if(partial)return {kind:'agent',pin:{path,name,sha12:partial[1]!,mtimeMs}};
  const key=PIN_KEY.exec(name);
  if(!key)return {kind:'no-pin'};
  const record=pinProvenance(path);
  if('error' in record)return {kind:'kept',why:record.error};
  if(record.built_by==='full-check')return {kind:'full-check'};
  if(!record.sha.startsWith(key[1]!))return {kind:'kept',why:`provenance names commit ${record.sha.slice(0,12)}, not its folder's`};
  return {kind:'agent',pin:{path,name,sha12:key[1]!,mtimeMs}};
}

/** The folder's own time (pin.ts's use stamp) and every entry inside it are older than `since`. */
function unchangedSince(path:string,since:number):boolean{
  const info=lstatSync(path);
  return info.mtimeMs<since&&settled(path,since-1,info.dev);
}

function physicalPin(path:string){
  const info=lstatSync(path);
  if(!info.isDirectory()||info.uid!==process.getuid?.()||realpathSync(path)!==resolve(path)||info.dev!==lstatSync(dirname(path)).dev)
    throw Error('not an owned physical directory on its parent\'s device');
  return info;
}

/** Every source's citations of these sha12s, with the first reason: open issues, main, branches, then scratch and runs. */
function citationsOf(sha12s:ReadonlySet<string>,texts:readonly OpenIssueText[],observe:AgentPinObservations,files:PinCitations):Map<string,string>{
  const cited=new Map<string,string>();
  const add=(from:PinCitations)=>{for(const [sha12,why] of from)if(sha12s.has(sha12)&&!cited.has(sha12))cited.set(sha12,why);};
  for(const issue of texts){
    const mentions=sha12Mentions(issue.text);
    for(const sha12 of sha12s)if(mentions.has(sha12)&&!cited.has(sha12))cited.set(sha12,`cited by open issue #${issue.number}`);
  }
  add(observe.main(sha12s));
  add(observe.branches(texts.map(issue=>issue.number),sha12s));
  add(files);
  return cited;
}

/**
 * The kind's verdict for each agent pin of one count: a line naming why it is
 * kept, or a removal with its guards. `sources` notes go to the count's notes.
 */
export function judgeAgentPins(pins:readonly AgentPin[],context:AgentPinContext):{verdicts:Map<string,AgentPinVerdict>;notes:string[]}{
  const verdicts=new Map<string,AgentPinVerdict>(),notes:string[]=[];
  const keep=(pin:AgentPin,why:string)=>verdicts.set(pin.path,{line:`kept: ${why}`});
  const since=context.now-AGENT_PIN_DAYS*DAY;
  const old=pins.filter(pin=>{
    if(pin.mtimeMs>=since){keep(pin,`used or built within ${AGENT_PIN_DAYS} days`);return false;}
    return true;
  });
  if(!old.length)return {verdicts,notes};
  const unavailable=(why:string)=>{notes.push(`agent pins not judged, ${old.length} kept: ${why}`);for(const pin of old)keep(pin,why);};
  const {observe}=context;
  if(!observe){unavailable('agent pin observations unavailable');return {verdicts,notes};}
  if('error' in context.open){unavailable(`open issues unavailable (${context.open.error})`);return {verdicts,notes};}
  const sha12s=new Set(old.map(pin=>pin.sha12));
  let files:PinCitations,cited:Map<string,string>;
  try{
    const index=observe.files(context.open);
    if(!index.complete){unavailable(`open issues' scratch and runs' summaries not read whole (${index.why})`);return {verdicts,notes};}
    files=index.cited;
    cited=citationsOf(sha12s,context.openIssues(),observe,files);
  }catch(error){unavailable(`citations unavailable (${message(error)})`);return {verdicts,notes};}
  // The sweep's one read of the open issues; main and the branches are read again with it.
  // The index's files stand from the count: a run that uses a pin since is a live use or pin.ts's stamp.
  let current:Map<string,string>|undefined;
  const prepareSweep=(shared:<T>(read:()=>T)=>T)=>{
    current=undefined;
    current=citationsOf(sha12s,shared(context.readOpenIssues),observe,files);
    return (path:string)=>{
      const pin=old.find(one=>one.path===path),why=pin&&current!.get(pin.sha12);
      if(why)throw Error(why);
    };
  };
  const settledPins:{pin:AgentPin;identity:ReturnType<typeof physicalPin>}[]=[];
  for(const pin of old){
    const why=cited.get(pin.sha12);
    if(why){keep(pin,why);continue;}
    try{
      const identity=physicalPin(pin.path);
      if(!unchangedSince(pin.path,since)){keep(pin,`an entry changed within ${AGENT_PIN_DAYS} days`);continue;}
      settledPins.push({pin,identity});
    }catch(error){keep(pin,error instanceof UnreadableEntry?`not judged: ${error.message}`:message(error));continue;}
  }
  // One observation of the machine's processes and units for every pin left.
  let uses:ReadonlyMap<string,string>;
  try{uses=observe.uses(settledPins.map(({pin})=>pin.path));}
  catch(error){
    if(settledPins.length)notes.push(`agent pins not judged, ${settledPins.length} kept: live use unknown (${message(error)})`);
    for(const {pin} of settledPins)keep(pin,`live use unknown (${message(error)})`);
    return {verdicts,notes};
  }
  for(const {pin,identity} of settledPins){
    const used=uses.get(pin.path);
    if(used){keep(pin,used);continue;}
    const said=`an agent's pin, unchanged and unused for ${AGENT_PIN_DAYS} days, cited by no open issue, file on main, open issue's branch or scratch, or run`;
    verdicts.set(pin.path,{line:'the sweep removes it',removable:{why:said,prepareSweep,recheck:()=>{
      if(!current)throw Error('citations not read for this sweep');
      const {main,verified,held}=observe.refs();
      const used=[main,verified].flatMap(sha=>sha?[sha.slice(0,12)]:[]);
      if(used.includes(pin.name))throw Error('now the pin of main or verified');
      if(held.includes(pin.name))throw Error('a records run holds it now');
      const now=physicalPin(pin.path);
      if(now.dev!==identity.dev||now.ino!==identity.ino)throw Error('folder changed since count');
      if(!unchangedSince(pin.path,since))throw Error(`an entry changed within ${AGENT_PIN_DAYS} days`);
      observe.assertUnused(pin.path);
      return 'uncited, unused and unchanged; neither main\'s, verified\'s nor held';
    }}});
  }
  return {verdicts,notes};
}

// ---------------------------------------------------------------------------
// The open issues' scratch and the runs' summaries, through a per-file
// index. An entry is keyed by a
// digest of the file's path, device, inode, size, mtime and ctime in
// nanoseconds: any content change moves ctime, which no tool sets back, so a
// changed file is read again and an unchanged one is not. A file's entry
// holds the sha12s it names that are a commit of the repository (or a pin's),
// read when it was read: its name, a link's target, and a text file's bytes
// (one with a NUL in its first 8 KiB is binary and is skipped, as main's
// `git grep -I` skips it). A walk that ends before its deadline saves its
// progress and is incomplete; a complete walk drops the entries of files it
// no longer found. An unreadable entry makes the pass incomplete; the walk
// still goes on past it, so every other file's entry stays current.
// ---------------------------------------------------------------------------
export const PIN_INDEX_VERSION=1;
/** sha12s of the file's name and contents; the path is kept only for a file that cites. */
type IndexEntry=0|{p:string;t:string[]};
type PinIndex={version:typeof PIN_INDEX_VERSION;entries:Record<string,IndexEntry>};
export type IndexOptions={
  cache:string;
  /** The index file; fullCheckLayout(cache).pinCitations by default. */
  index?:string;
  /** The sha12s worth recording: the repository's commits and the pins'. */
  commits:()=>ReadonlySet<string>;
  /** True once the pass must stop. */
  expired:()=>boolean;
  /** Reads a file's sha12s; fileMentions, unless a control counts the reads. */
  read?:(path:string)=>Set<string>|null;
};

function readIndex(path:string):{index:PinIndex;why?:string}{
  const empty=():PinIndex=>({version:PIN_INDEX_VERSION,entries:{}});
  let text:string;
  try{text=readFileSync(path,'utf8');}
  catch(error){
    if((error as NodeJS.ErrnoException).code==='ENOENT')return {index:empty(),why:'index missing, rebuilt from empty'};
    throw error;
  }
  try{
    const parsed=JSON.parse(text) as Partial<PinIndex>;
    if(parsed?.version!==PIN_INDEX_VERSION||typeof parsed.entries!=='object'||parsed.entries===null||Array.isArray(parsed.entries))
      return {index:empty(),why:`index version ${JSON.stringify(parsed?.version)} unknown, rebuilt from empty`};
    return {index:parsed as PinIndex};
  }catch{return {index:empty(),why:'index unreadable, rebuilt from empty'};}
}

const identityOf=(path:string,info:BigIntStats)=>createHash('sha256')
  .update(`${path}\0${info.dev}\0${info.ino}\0${info.size}\0${info.mtimeNs}\0${info.ctimeNs}`).digest('base64url').slice(0,22);

const CHUNK=1<<22;
const hexByte=(byte:number)=>byte>=48&&byte<=57||byte>=97&&byte<=102||byte>=65&&byte<=70;
/**
 * The sha12s a regular file's text names, read in chunks; null for a binary
 * file. A run cut by a chunk's end continues in the next: shorter than twelve,
 * its start is carried; twelve or longer, it is counted and the rest of the
 * run is skipped, so a long hex run costs one pass.
 */
export function fileMentions(path:string):Set<string>|null{
  const fd=openSync(path,'r'),found=new Set<string>(),buffer=Buffer.allocUnsafe(CHUNK);
  try{
    let carry='',inside=false,first=true;
    for(;;){
      const read=readSync(fd,buffer,0,CHUNK,null);
      if(first&&buffer.subarray(0,Math.min(read,8192)).includes(0))return null;
      first=false;
      if(!read)break;
      let from=0,to=read;
      if(inside){
        while(from<read&&hexByte(buffer[from]!))from++;
        if(from===read)continue;
        inside=false;
      }
      while(to>from&&hexByte(buffer[to-1]!))to--;
      const tail=carry&&to===from?carry+buffer.toString('latin1',from,read):buffer.toString('latin1',to,read);
      const text=to===from?'':carry+buffer.toString('latin1',from,to);
      for(const sha12 of sha12Mentions(text))found.add(sha12);
      carry='';
      if(tail.length>=12){found.add(tail.slice(0,12).toLowerCase());inside=true;}
      else carry=tail;
    }
    return found;
  }finally{closeSync(fd);}
}

/** The open issues' scratch folders that exist: nts-scratch/<N> and the legacy nts-<N>-scratch. */
export function openScratchFolders(cache:string,open:readonly number[]):string[]{
  return open.flatMap(n=>[join(cache,'nts-scratch',String(n)),join(cache,`nts-${n}-scratch`)]).filter(path=>{
    try{return lstatSync(path).isDirectory();}
    catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return false;throw error;}
  }).sort();
}

/** The run folders whose summaries cite pins: the gate's, the landing's and the full check's. */
export const RUN_ROOTS=['nts-gate/runs','nts-landing/runs','nts-full-check/runs'] as const;

/**
 * One pass of the index over the open issues' scratch, walked whole, and each
 * existing run's own summary.json under RUN_ROOTS (never its logs). Each run
 * summary cites while its run exists.
 */
export function citationIndexPass(open:readonly number[],options:IndexOptions):IndexResult{
  const file=options.index??fullCheckLayout(options.cache).pinCitations;
  const {index,why:rebuilt}=readIndex(file);
  const next:Record<string,IndexEntry>={},cited=new Map<string,string>();
  let commits:ReadonlySet<string>|undefined,unreadable:string|undefined,others=0,stopped=false;
  const commit=()=>commits??=options.commits();
  const cite=(tokens:Iterable<string>,path:string)=>{
    const said=RUN_ROOTS.some(root=>path.startsWith(root+'/'))?'cited by run summary':'cited in open issue scratch by';
    for(const sha12 of tokens)if(!cited.has(sha12))cited.set(sha12,`${said} ~/.cache/${path}`);
  };
  const failed=(path:string,error:unknown)=>{if(unreadable)others++;else unreadable=`~/.cache/${relative(options.cache,path)} (${(error as NodeJS.ErrnoException).code??message(error)})`;};
  /** A regular file through its entry, read only when its identity is new. */
  const visit=(path:string,shown:string,info:BigIntStats):void=>{
    const key=identityOf(shown,info);
    let entry=index.entries[key];
    if(entry===undefined){
      let found:Set<string>|null;
      try{found=(options.read??fileMentions)(path);}
      catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')failed(path,error);return;}
      const tokens=found?known(found):[];
      entry=tokens.length?{p:shown,t:tokens}:0;
      index.entries[key]=entry;
    }
    next[key]=entry;
    if(entry)cite(entry.t,entry.p);
  };
  const known=(tokens:Iterable<string>)=>[...tokens].filter(sha12=>commit().has(sha12)).sort();
  const walk=(dir:string)=>{
    let names:string[];
    try{names=readdirSync(dir);}
    catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return;failed(dir,error);return;}
    for(const name of names.sort()){
      if(stopped)return;
      if(options.expired()){stopped=true;return;}
      const path=join(dir,name),shown=relative(options.cache,path);
      // A folder's or link's name is read each walk; only files are indexed.
      cite(sha12Mentions(name),shown);
      let info:BigIntStats;
      try{info=lstatSync(path,{bigint:true});}
      catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')failed(path,error);continue;}
      if(info.isDirectory()){walk(path);continue;}
      if(info.isSymbolicLink()){
        try{cite(sha12Mentions(readlinkSync(path)),shown);}
        catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')failed(path,error);}
        continue;
      }
      if(info.isFile())visit(path,shown,info);
    }
  };
  const summaries=()=>{
    for(const root of RUN_ROOTS){
      let runs:string[];
      try{runs=readdirSync(join(options.cache,root));}
      catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')failed(join(options.cache,root),error);continue;}
      for(const run of runs.sort()){
        if(stopped)return;
        if(options.expired()){stopped=true;return;}
        // `latest` links to a run that is read by its own name.
        const path=join(options.cache,root,run,'summary.json');
        let info:BigIntStats;
        try{info=lstatSync(path,{bigint:true});}
        catch(error){if(!['ENOENT','ENOTDIR'].includes((error as NodeJS.ErrnoException).code??''))failed(path,error);continue;}
        if(!lstatSync(dirname(path)).isDirectory()||!info.isFile())continue;
        visit(path,relative(options.cache,path),info);
      }
    }
  };
  for(const root of openScratchFolders(options.cache,open)){
    if(stopped)break;
    walk(root);
  }
  if(!stopped)summaries();
  const complete=!stopped&&!unreadable;
  // A walk that reached its end saw every file it could: what it did not see
  // is gone or unreadable, and is read again when it is back. One its
  // deadline cut keeps what it has not reached yet, and what it read.
  durableRecord(file,{version:PIN_INDEX_VERSION,entries:stopped?index.entries:next},{compact:true});
  if(!complete)return {complete:false,why:[rebuilt,unreadable?`unreadable: ${unreadable}${others?` and ${others} more`:''}`:undefined,stopped?'its deadline came first; it goes on next pass':undefined].filter(Boolean).join('; ')};
  return {complete:true,cited};
}

// ---------------------------------------------------------------------------
// Live observations: Git, the run folders and the scratch index.
// ---------------------------------------------------------------------------
function liveGit(repo:string){
  return (args:string[],maxBuffer=1<<28)=>{
    const result=spawnSync('git',gitArguments(args),{cwd:repo,encoding:'utf8',maxBuffer});
    if(!result.error&&args[0]==='grep'&&result.status===1&&!result.stderr?.trim())return '';
    if(result.error||result.status!==0)throw Error(`git ${args[0]}: ${(result.error?.message??result.stderr?.trim())||'exit '+result.status}`);
    return result.stdout;
  };
}

/** A PCRE alternation of sha12s, each not preceded by a hex digit (git grep -P). */
const pattern=(sha12s:ReadonlySet<string>)=>`(?<![0-9a-fA-F])(?:${[...sha12s].sort().join('|')})`;

/** `git grep -o -P` over `rev`: each sha12 to the first path naming it. */
function grepRevision(git:ReturnType<typeof liveGit>,rev:string,sha12s:ReadonlySet<string>,paths:readonly string[],where:(path:string)=>string):Map<string,string>{
  const cited=new Map<string,string>();
  if(!sha12s.size)return cited;
  const output=git(['grep','--no-color','--no-textconv','-I','-i','-n','-o','-z','-P',pattern(sha12s),rev,'--',...(paths.length?paths.map(path=>':(literal)'+path):[':/'])],1<<30);
  for(const row of output.split('\n')){
    if(!row)continue;
    const [name,line,match]=row.split('\0');
    if(!name?.startsWith(rev+':')||line===undefined||match===undefined)throw Error('git grep printed '+JSON.stringify(row.slice(0,200)));
    const sha12=match.toLowerCase();
    if(!cited.has(sha12))cited.set(sha12,where(name.slice(rev.length+1)));
  }
  return cited;
}

/** The sha12s of every commit in the object store, reachable or not, and of the pins there. */
function storeCommits(git:ReturnType<typeof liveGit>,pins:string):Set<string>{
  const commits=new Set<string>();
  for(const line of git(['cat-file','--batch-all-objects','--batch-check=%(objecttype) %(objectname)'],1<<30).split('\n'))
    if(line.startsWith('commit '))commits.add(line.slice(7,19));
  for(const name of readdirSync(pins)){const key=/^[0-9a-f]{12}/.exec(name);if(key)commits.add(key[0]);}
  return commits;
}

/**
 * Which of these folders the machine uses, by the reclaimer's own rules
 * (run-retention.ts's assertUnusedFolder): a live process holding one as its
 * working directory, executable or an open file, read once for all of them;
 * a unit whose directories or commands name one, asked of the whole group and
 * narrowed by halves only where it finds a use; and a mount inside one.
 */
export function liveUses(paths:readonly string[],mountUse:(path:string)=>string|undefined=hostMountUse):Map<string,string>{
  const uses=new Map<string,string>();
  if(!paths.length)return uses;
  const reading=observeTreeProcesses(paths);
  if(reading.unreadable.length)throw new TreeOwnershipUnavailable(reading.unreadable);
  for(const user of reading.users){
    const root=paths.find(path=>user.path===path||user.path.startsWith(path+'/'));
    if(root&&!uses.has(root))uses.set(root,`process ${user.pid} owns ${user.link} in ${user.path}`);
  }
  const units=(group:readonly string[]):void=>{
    if(!group.length)return;
    try{assertNoUnitUsers(group);return;}
    catch(error){
      if(group.length===1){uses.set(group[0]!,message(error));return;}
      const half=group.length>>1;units(group.slice(0,half));units(group.slice(half));
    }
  };
  units(paths.filter(path=>!uses.has(path)));
  for(const path of paths){
    const why=uses.has(path)?undefined:mountUse(path);
    if(why)uses.set(path,why);
  }
  return uses;
}

/** A mount at or inside the folder, or one the host cannot prove absent (assertUnusedFolder's rule). */
function hostMountUse(path:string):string|undefined{
  const disk=hostObservations().disk(path);
  return !disk.mountIdentity||disk.mount===path||disk.mountIdentity.descendants.length?'unproved mount boundary':undefined;
}

/** The index pass's own bound within the count: its first read spreads over passes. */
export const INDEX_DEADLINE_MS=120_000;

export function liveAgentPins(repo:string,cache:string,readHeld:()=>readonly string[],clock:()=>number=hostObservations().now):AgentPinObservations{
  const git=liveGit(repo);
  const mains=new Map<string,Map<string,string>>();
  return {
    main:sha12s=>{
      const reader=acceptedRevision(repo);
      if('error' in reader)throw Error('accepted main unreadable ('+reader.error+')');
      const key=reader.revision+' '+[...sha12s].sort().join(',');
      let cited=mains.get(key);
      if(!cited){cited=grepRevision(git,reader.revision,sha12s,[],path=>`cited on main by ${path}`);mains.set(key,cited);}
      return cited;
    },
    branches:(numbers,sha12s)=>{
      const open=new Set(numbers),cited=new Map<string,string>();
      const main=git(['rev-parse','--verify','refs/heads/main^{commit}']).trim();
      for(const ref of git(['for-each-ref','--format=%(refname:short)%00%(objectname)','refs/heads/']).split('\n').filter(Boolean).sort()){
        const [branch,head]=ref.split('\0') as [string,string];
        const issue=issueOfBranch(branch);
        if(issue===null||!open.has(issue))continue;
        for(const sha of git(['rev-list',`${main}..${head}`]).split('\n').filter(Boolean)){
          const sha12=sha.slice(0,12);
          if(sha12s.has(sha12)&&!cited.has(sha12))cited.set(sha12,`a commit of branch ${branch} of open issue #${issue}`);
        }
        const base=git(['merge-base',main,head]).trim();
        const changed=git(['diff','--name-only','-z','--no-renames','--diff-filter=d',base,head]).split('\0').filter(Boolean);
        for(let at=0;at<changed.length;at+=500)
          for(const [sha12,why] of grepRevision(git,head,sha12s,changed.slice(at,at+500),path=>`cited by branch ${branch} of open issue #${issue} in ${path}`))
            if(!cited.has(sha12))cited.set(sha12,why);
      }
      return cited;
    },
    files:open=>{
      const deadline=clock()+INDEX_DEADLINE_MS;
      return citationIndexPass(open,{cache,commits:()=>storeCommits(git,join(cache,'nts-pins')),expired:()=>clock()>deadline});
    },
    refs:()=>{
      const sha=(rev:string)=>{
        const result=spawnSync('git',gitArguments(['rev-parse','--verify','--quiet',`${rev}^{commit}`]),{cwd:repo,encoding:'utf8'});
        if(result.error||result.status!==0&&result.status!==1)throw Error(`git rev-parse ${rev}: ${(result.error?.message??result.stderr?.trim())||'exit '+result.status}`);
        return result.status===0?result.stdout.trim():null;
      };
      return {main:sha('refs/heads/main'),verified:sha('refs/heads/verified'),held:readHeld()};
    },
    uses:liveUses,
    assertUnused:assertUnusedFolder,
  };
}
