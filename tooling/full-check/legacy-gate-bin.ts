// The legacy gate-pin root, ~/.cache/nts-gate/bin: the compiler copies
// run.mjs made before #907 moved them to the leased bin-v2 root
// (tooling/gate/binary-pins.ts). docs/workflow.md, The machine ("Gate
// binaries stay while their runs hold them") and its Decisions: the hourly
// sweep removes these folders once two facts hold, each read again just
// before every removal:
//
//   1. verified's ancestry contains the commit that moved run.mjs to bin-v2,
//      so the full check's own gates no longer write the old root;
//   2. no pre-#907 gate is alive: no live node process runs a
//      tooling/gate/run.mjs whose code is older than the move (by its
//      executable, command line and working directory), and no process has
//      its working directory, executable or an open file under the root
//      (landing/tree-users.ts, the owner rule reclamation uses).
//
// Anything unread or unproven keeps every folder and is named. bin-v2 is
// never a candidate: only real folders at exactly <root>/<64 hex> are.
import {spawnSync} from 'node:child_process';
import {lstatSync,readdirSync,realpathSync} from 'node:fs';
import {basename,dirname,isAbsolute,join,resolve,sep} from 'node:path';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {describeUsers,observeExecutables,observeTreeProcesses} from '../landing/tree-users.ts';
import {commandCpuFrequency} from '../gate/active-process.ts';

/** The commit after which run.mjs writes bin-v2 and never the legacy root. */
export const LEGACY_PIN_MOVE='9eac32c47a58e107ca1153dae445ecbe41c727cb';
const RUNNER=join('tooling','gate','run.mjs');
/** A run.mjs changed within this long before its process's computed start
 * counts as changed after it. The computed start is never later than the
 * true one (boot time is whole seconds and the birth whole clock ticks, both
 * rounded down), so a change within the start's own second or tick already
 * counts as after it; the margin absorbs a small wall-clock step since. */
const LOADED_MARGIN_MS=1000;

/** A fact the sweep needs, as observed now: what was seen, or why it does not hold. */
export type Fact={holds:true;observed:string}|{holds:false;why:string};
/** Both facts as thunks: the count reads them, and the sweep reads them again per folder. */
export type LegacyGateFacts={verified:()=>Fact;gone:()=>Fact};
export type LegacyRemoval={path:string;why:string;recheck:()=>string};

export type GitRead=(cwd:string,args:readonly string[])=>{status:number|null;stdout:string;error:string};
const liveGit:GitRead=(cwd,args)=>{
  const r=spawnSync('git',gitArguments(args),{cwd,encoding:'utf8',maxBuffer:1<<20});
  return {status:r.error?null:r.status,stdout:r.stdout??'',error:(r.error?.message??r.stderr?.trim())||`exit ${r.status}`};
};
const short=(sha:string)=>sha.slice(0,12);

/** Fact 1: verified contains the move, read in `repo`. */
export function verifiedFact(repo:string,{move=LEGACY_PIN_MOVE,git=liveGit}:{move?:string;git?:GitRead}={}):Fact{
  const sha=git(repo,['rev-parse','--verify','--quiet','verified^{commit}']);
  if(sha.status!==0)return {holds:false,why:'no verified commit to read'};
  const verified=sha.stdout.trim(),ancestry=git(repo,['merge-base','--is-ancestor',move,verified]);
  if(ancestry.status===0)return {holds:true,observed:`verified ${short(verified)} contains #907's move ${short(move)}`};
  if(ancestry.status===1)return {holds:false,why:`verified ${short(verified)} predates #907's move ${short(move)}`};
  return {holds:false,why:`verified's ancestry unread: ${ancestry.error}`};
}

export type RunnerOptions={
  /** A fixture's explicitly owned processes; every process in `proc` otherwise. */
  pids?:readonly number[];
  proc?:string;
  /** The process that asks, never a runner of its own. */
  self?:number;
  /** The kernel's boot time in wall-clock milliseconds; observed when absent. */
  bootWallMs?:number;
  ticksPerSecond?:number;
  move?:string;
  git?:GitRead;
  /** The run.mjs versions main's history proves on either side of the move (runnerHistory). */
  history?:RunnerHistory;
};
/** Every run.mjs blob main held after the move and every one from before it, or why they are unread. */
export type RunnerHistory={after:ReadonlySet<string>;before:ReadonlySet<string>}|{error:string};
/** The run.mjs versions on either side of `move` in `repo`'s `ref`: a version
 * from after it that no earlier commit held writes bin-v2 alone. */
export function runnerHistory(repo:string,{move=LEGACY_PIN_MOVE,ref='main',git=liveGit}:{move?:string;ref?:string;git?:GitRead}={}):RunnerHistory{
  const blobs=(range:string)=>{
    const r=git(repo,['log','--no-renames','--format=','--raw','--abbrev=40',range,'--',RUNNER]);
    if(r.status!==0)throw Error(`run.mjs history ${range}: ${r.error}`);
    return new Set(r.stdout.split('\n').flatMap(line=>/^:\d+ \d+ [0-9a-f]{40} ([0-9a-f]{40}) [AMT]\t/.exec(line)?.[1]??[]));
  };
  try{return {after:blobs(`${move}^..${ref}`),before:blobs(`${move}^`)};}
  catch(error){return {error:(error as Error).message};}
}
/** One live run.mjs and why its loaded code may write the legacy root, or null when its tree proves it does not. */
/** `tree` is null when the path the process was started by names no file for certain; `cwd` is its working directory as read. */
export type Runner={pid:number;script:string|null;tree:string|null;cwd:string;old:string|null};

/** Why the run.mjs a process started at `startedWallMs` loaded may write the
 * legacy root, or null when main's history or its tree proves it does not. */
function oldRunner(script:string,startedWallMs:number,move:string,git:GitRead,history:RunnerHistory):string|null{
  let info;
  try{info=lstatSync(script);}catch(error){return `its ${script} is unreadable: ${(error as Error).message}`;}
  if(!info.isFile())return `its ${script} is not a file`;
  // The file is what the process loaded only if nothing changed it since.
  if(!(info.ctimeMs<startedWallMs-LOADED_MARGIN_MS))return `its ${script} changed after it started`;
  // A copy of a version main held after the move (a fixture's, pinned.sh's) is proved by its bytes.
  if(!('error' in history)){
    const blob=git(dirname(script),['hash-object','--no-filters','--',script]);
    if(blob.status!==0)return `its ${script} is unreadable by git: ${blob.error}`;
    const id=blob.stdout.trim();
    if(history.before.has(id))return `its run.mjs is a version from before #907's move`;
    if(history.after.has(id))return null;
  }
  const tree=dirname(dirname(dirname(script)));
  const top=git(tree,['rev-parse','--show-toplevel']);
  if(top.status!==0)return `its tree ${tree} is unreadable by git: ${top.error}`;
  let physical:string;
  try{physical=realpathSync(top.stdout.trim());}catch(error){return `its tree ${tree} is unreadable: ${(error as Error).message}`;}
  if(physical!==tree)return `its run.mjs is not at the top of a git tree (${physical})`;
  const ancestry=git(tree,['merge-base','--is-ancestor',move,'HEAD']);
  if(ancestry.status===1)return `its tree's HEAD predates #907's move ${short(move)}`;
  if(ancestry.status!==0)return `its tree's ancestry is unread: ${ancestry.error}`;
  const clean=git(tree,['diff','--quiet','HEAD','--',RUNNER]);
  if(clean.status===1)return `its run.mjs differs from its tree's HEAD`;
  if(clean.status!==0)return `its run.mjs's state is unread: ${clean.error}`;
  return null;
}

/**
 * Every live gate runner of this user: a node process whose command line runs
 * a tooling/gate/run.mjs, resolved against its working directory, with why
 * its code may be from before the move. `unknown` names each process
 * landing/tree-users.ts could not read: it may be one.
 */
export function observeRunners({pids,proc,self=process.pid,bootWallMs,ticksPerSecond,move=LEGACY_PIN_MOVE,git=liveGit,history={error:'not read'}}:RunnerOptions={}):{runners:Runner[];unknown:string[]}{
  const reading=observeExecutables('node',{self,...(proc?{proc}:{}),...(pids?{pids}:{})});
  const frequency=ticksPerSecond??commandCpuFrequency(),boot=bootWallMs??reading.bootWallMs,runners:Runner[]=[];
  for(const user of reading.users){
    const startedWallMs=boot+Math.floor(user.started*1000/frequency);
    for(const arg of user.argv.slice(1)){
      if(basename(arg)!=='run.mjs')continue;
      // A runner whose start names no file for certain is unproved, whatever its name says.
      const unproved=(why:string)=>runners.push({pid:user.pid,script:null,tree:null,cwd:user.cwd,old:why});
      // run.mjs changes its working directory to its tree as it starts, so
      // the cwd read now is not the one a relative path was started from.
      if(!isAbsolute(arg)){unproved(`it was started by the relative path ${arg}, from an unknown directory`);continue;}
      // The kernel follows a link before a `..`; resolve() drops the `..` as
      // text, so a path not in normal form may name another file than its
      // normal form does.
      if(resolve(arg)!==arg){unproved(`it was started by the path ${arg}, which is not in normal form`);continue;}
      const named=arg;
      // Gone or reached through a link, the path may have named an old
      // gate's file when the process started: both come before any name test.
      let script:string;
      try{script=realpathSync(named);}
      catch(error){unproved(`its ${named} is gone: ${(error as Error).message}`);continue;}
      if(script!==named){unproved(`its ${named} is reached through a link (now ${script})`);continue;}
      // Only a path that is exactly what it names, and names no gate runner, is skipped.
      if(!script.endsWith(sep+RUNNER))continue;
      runners.push({pid:user.pid,script,tree:dirname(dirname(dirname(script))),cwd:user.cwd,old:oldRunner(script,startedWallMs,move,git,history)});
    }
  }
  return {runners,unknown:reading.unreadable.map(error=>error.message)};
}

/** Fact 2: no pre-move runner is alive and no process uses `root`. */
export function goneFact(root:string,options:RunnerOptions={}):Fact{
  const {runners,unknown}=observeRunners(options);
  const reasons=runners.flatMap(runner=>!runner.old?[]:runner.tree===null?[`pid ${runner.pid} runs an unproved run.mjs (cwd ${runner.cwd}): ${runner.old}`]
    :[`pid ${runner.pid} runs a pre-#907 run.mjs in ${runner.tree}: ${runner.old}`]);
  reasons.push(...unknown);
  let physical:string|null;
  try{physical=realpathSync(root);}catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')throw error;physical=null;}
  if(physical!==null){
    const reading=observeTreeProcesses([physical],{self:options.self??process.pid,...(options.proc?{proc:options.proc}:{}),...(options.pids?{pids:options.pids}:{})});
    if(reading.users.length)reasons.push(`${describeUsers(reading.users)} uses the legacy root`);
    reasons.push(...reading.unreadable.map(error=>error.message));
  }
  if(reasons.length)return {holds:false,why:reasons.join('; ')};
  const live=runners.length;
  return {holds:true,observed:`no pre-#907 run.mjs alive (${live} post-#907 runner${live===1?'':'s'} checked) and no process uses the legacy root`};
}

/** Live facts for the hourly count, read in the full check's `repo`. Main's
 * run.mjs history is read once: main only gains versions, so a set read
 * earlier in the same sweep proves less, never more. */
export function liveLegacyGateFacts(repo:string,root:string):LegacyGateFacts{
  let history:RunnerHistory|undefined;
  return {verified:()=>verifiedFact(repo),gone:()=>goneFact(root,{history:history??=runnerHistory(repo)})};
}

/** Why `path` is not a legacy pin the sweep may remove, or null when it is one. */
export function legacyPinCandidate(path:string,root:string):string|null{
  if(dirname(path)!==root||!/^[0-9a-f]{64}$/.test(basename(path)))return 'not a content folder of the legacy root';
  let info;
  try{info=lstatSync(path);}catch(error){return (error as Error).message;}
  if(info.isSymbolicLink()||!info.isDirectory())return 'not a real folder';
  if(info.uid!==process.getuid?.())return 'owned by another user';
  let physical:string;
  try{physical=realpathSync(path);}catch(error){return (error as Error).message;}
  if(physical!==path)return `reached through a link (it is ${physical})`;
  return null;
}

/** The legacy root's content folders: removals when both facts hold, notices always. */
export function judgeLegacyPins(root:string,facts:LegacyGateFacts|undefined,shown:(path:string)=>string):{notices:string[];removable:LegacyRemoval[]}{
  let names:string[];
  try{names=readdirSync(root);}catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return {notices:[],removable:[]};throw error;}
  const pins=names.filter(name=>/^[0-9a-f]{64}$/.test(name)).sort().map(name=>join(root,name));
  if(!pins.length)return {notices:[],removable:[]};
  const notices:string[]=[],removable:LegacyRemoval[]=[];
  const kept=(why:string)=>{
    notices.push(`${shown(root)}: ${pins.length} legacy gate pin(s) kept: ${why}`);
    for(const pin of pins)notices.push(`${shown(pin)}: legacy gate pin from before #907; kept while a pre-#907 gate may use it`);
    return {notices,removable};
  };
  if(!facts)return kept('its owners were not observed');
  const verified=facts.verified();if(!verified.holds)return kept(verified.why);
  const gone=facts.gone();if(!gone.holds)return kept(gone.why);
  for(const pin of pins){
    const refused=legacyPinCandidate(pin,root);
    if(refused){notices.push(`${shown(pin)}: legacy gate pin kept: ${refused}`);continue;}
    notices.push(`${shown(pin)}: legacy gate pin from before #907; the sweep removes it (${verified.observed}; ${gone.observed})`);
    removable.push({path:pin,why:'legacy gate pin from before #907',recheck:()=>{
      const again=facts.verified();if(!again.holds)throw Error(again.why);
      const still=facts.gone();if(!still.holds)throw Error(still.why);
      const refusedNow=legacyPinCandidate(pin,root);if(refusedNow)throw Error(refusedNow);
      return `${again.observed}; ${still.observed}`;
    }});
  }
  return {notices,removable};
}

/** Allocated bytes under `path`, by lstat walk: what removing it frees. */
export function allocatedBytes(path:string):number{
  const info=lstatSync(path);let bytes=info.blocks*512;
  if(info.isDirectory()&&!info.isSymbolicLink())for(const name of readdirSync(path))bytes+=allocatedBytes(join(path,name));
  return bytes;
}
