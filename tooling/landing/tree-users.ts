// One read-only process observation owner for pool reset and disk reclamation.
// A complete supplied proc tree replaces live sampling in decision controls.
import {readdirSync,readFileSync,readlinkSync,realpathSync,lstatSync,statSync} from 'node:fs';
import {basename,join,relative,resolve,sep} from 'node:path';
import {cgroupOwnershipIdentity} from '../gate/host-observations.ts';
import {HostObservationError} from '../gate/host-observation-error.ts';
import {processEntryGone,readProcessStats} from '../differential/process-stat/main.ts';
import {parseRunOwner} from '../gate/scopes/run-owner.ts';
import {RANK_SLICE,RANK_SLICES} from '../gate/ranks.ts';
import type {TreePin} from './tree-pin.ts';

export type TreeUser={pid:number;command:string;where:string};
type ObservedUser=TreeUser&{link:string;path:string};
export type TreeProcessOptions={proc?:string;self?:number;ownPin?:TreePin;/** A fixture's explicitly owned kernel processes. */pids?:readonly number[];/** Registered pool trees, supplied by their Git owner. */runTrees?:readonly string[];/** Private cgroup filesystem with a supplied proc tree. */cgroups?:string; files?:TreeProcessFiles};
/** Only the lifetime owner of an authenticated private run temporary may opt in. */
export type TreeProcessScope='private-run-temporary';
type ProcessProvenance={pid:number;birth:string;command:string;group:string};
export type TreeProcessObservation={users:ObservedUser[];ignored:ProcessProvenance[];unreadable:Error[];foreignRank?: (ProcessProvenance&{denied:string[]})[]};
const PROC='/proc';
/** Node may omit the path when a read fails after open. The proc reader knows it. */
function procRead<T>(path:string,read:(path:string)=>T):T{
  try{return read(path);}catch(error){
    const failure=error as NodeJS.ErrnoException;
    if(error instanceof Error&&typeof failure.syscall==='string'&&typeof failure.code==='string'&&failure.path===undefined)
      failure.path=path;
    throw error;
  }
}
export type TreeProcessFiles = {
  uid():number|undefined; self():number;
  text(path:string):string; entries(path:string):string[]; link(path:string):string; physical(path:string):string;
  stat(path:string):{uid:number;isFile():boolean;isSymbolicLink():boolean};
  cgroupStat(path:string):{device:string;inode:string};
  liveCgroupIdentity:typeof cgroupOwnershipIdentity;
};
const liveTreeProcessFiles:TreeProcessFiles={
  uid:()=>process.getuid?.(),self:()=>process.pid,text:path=>readFileSync(path,'utf8'),entries:readdirSync,
  link:readlinkSync,physical:realpathSync,stat:lstatSync,
  cgroupStat:path=>{const info=statSync(path,{bigint:true});return {device:String(info.dev),inode:String(info.ino)};},
  liveCgroupIdentity:group=>cgroupOwnershipIdentity(group),
};
const procText=(path:string,files=liveTreeProcessFiles)=>procRead(path,files.text);
const procStat=(pid:number,proc:string,files:TreeProcessFiles)=>procText(join(proc,String(pid),'stat'),files);
const missing=(error:unknown)=>(error as NodeJS.ErrnoException).code==='ENOENT';
const errorText=(error:unknown)=>error instanceof Error?error.message:String(error);
const under=(root:string,path:string)=>path===root||path.startsWith(root+sep);
/** Read-only provenance; no signalling or membership authority. */
export function processCgroup(pid:number,proc=PROC,files=liveTreeProcessFiles):string{return procText(join(proc,String(pid),'cgroup'),files);}

/** A missing process observation protects the tree, but is retryable by the pool. */
export class TreeOwnershipUnavailable extends AggregateError {
  constructor(errors:readonly Error[]){super(errors,'tree ownership keeps root: '+errors.map(error=>error.message).join('; '));}
}
/** Observed process, cgroup or gate-receipt state that cannot certify an owner:
 * protects the tree and is retryable, unlike a defect or a caller's mistake. */
export class OwnershipObservationFailure extends Error { override name='OwnershipObservationFailure'; }
/**
 * Whether `error` is a failed observation of a process or its cgroup, which
 * protects the tree and may succeed later. A system-call failure counts only
 * when its path is inside the observed proc or cgroup filesystem; any other
 * error -- a defect, a caller's missing capability, an unreadable pool or Git
 * path -- is a hard error.
 */
export function observedFailure(error:unknown,{proc=PROC,cgroups}:Pick<TreeProcessOptions,'proc'|'cgroups'>={}):boolean{
  if(error instanceof OwnershipObservationFailure||error instanceof HostObservationError)return true;
  const failure=error as NodeJS.ErrnoException;
  if(!(error instanceof Error)||typeof failure.syscall!=='string'||typeof failure.path!=='string')return false;
  const path=resolve(failure.path);
  return under(resolve(proc),path)||under(resolve(cgroups??'/sys/fs/cgroup'),path);
}
const observation=(error:unknown,options:Pick<TreeProcessOptions,'proc'|'cgroups'>):unknown=>{if(!observedFailure(error,options))throw error;return error;};
/** readProcessStats reports only a failed read or a stat still malformed
 * after its recheck: an observation, unless the read failed outside proc. */
const statObservation=(error:Error,proc:string):OwnershipObservationFailure=>{
  if(error.cause!==undefined)observation(error.cause,{proc});
  return new OwnershipObservationFailure(error.message,{cause:error});
};
const statAt=(pid:number,proc:string,files:TreeProcessFiles)=>readProcessStats([pid],id=>procStat(id,proc,files),(_pid,error)=>{throw statObservation(error,proc);}).get(pid);
/** With no prior birth, any live process at the PID leaves the read unproven. */
function processStillLive(pid:number,proc:string,files:TreeProcessFiles,birth?:string):boolean{
  const stat=statAt(pid,proc,files);
  return stat?.live===true&&(birth===undefined||String(stat.started)===birth);
}

/** Attribution is a read-only use of the run owner's receipt, never a drain grant.
 * A supplied proc filesystem must supply its cgroups too; neither reads the host. */
function ownedRun(group:string,{proc=PROC,runTrees=[],cgroups,files=liveTreeProcessFiles}:TreeProcessOptions):string|undefined{
  if(!runTrees.length)return;
  if(!cgroups&&proc!==PROC)throw Error('missing cgroup filesystem observation');
  const boot=()=>procText(join(proc,'sys/kernel/random/boot_id'),files).trim();
  const live=(pid:number,start:string)=>{
    let status:string;
    try{status=procText(join(proc,String(pid),'status'),files);}
    catch(error){if(processEntryGone(error))return false;throw error;}
    const uid=/^Uid:\s+(\d+)\s+\d+\s+\d+\s+\d+$/m.exec(status)?.[1];
    return Number(uid)===files.uid()&&processStillLive(pid,proc,files,start);
  };
  // The receipt is the run owner's observed state: absent is undefined, and
  // any other failed read refuses attribution as an observation.
  const receipt=(file:string):string|undefined=>{
    try{
      const info=files.stat(file);
      if(!info.isFile()||info.isSymbolicLink()||info.uid!==files.uid())throw new OwnershipObservationFailure('unowned gate receipt '+file);
      return files.text(file);
    }catch(error){
      if(missing(error))return;if(error instanceof OwnershipObservationFailure)throw error;
      throw new OwnershipObservationFailure('unreadable gate receipt '+file+': '+errorText(error),{cause:error});
    }
  };
  const owners=new Map<string,()=>void>();
  for(const tree of new Set(runTrees)){
    const file=join(tree,'target/gate-scope-owner.json'),bytes=receipt(file);
    if(bytes===undefined)continue;
    let owner:ReturnType<typeof parseRunOwner>;
    try{owner=parseRunOwner(bytes,file);}catch(error){throw new OwnershipObservationFailure('invalid gate receipt '+file+': '+errorText(error),{cause:error});}
    const scope=owner.scope;
    if(!scope||!under(scope.group,group))continue;
    const identity=()=>{
      const current=cgroups?files.cgroupStat(join(cgroups,scope.group)):files.liveCgroupIdentity(scope.group);
      return current.device===scope.device&&current.inode===scope.inode;
    };
    if(owner.boot!==boot()||!live(owner.pid,owner.start)||!identity())throw new OwnershipObservationFailure('unavailable gate owner identity '+file);
    let root:string;
    try{root=files.physical(tree);}catch(error){throw new OwnershipObservationFailure('gate run tree changed during attribution '+tree+': '+errorText(error),{cause:error});}
    owners.set(root,()=>{
      // A run that drains removes its receipt: a receipt gone, unreadable or
      // replaced since its first read is a changed owner, never a defect.
      let again:string|undefined;
      try{again=receipt(file);}catch(error){throw new OwnershipObservationFailure('gate owner changed during attribution '+file+': '+errorText(error),{cause:error});}
      if(again!==bytes||owner.boot!==boot()||!live(owner.pid,owner.start)||!identity())throw new OwnershipObservationFailure('gate owner changed during attribution '+file);
    });
  }
  if(owners.size>1)throw new OwnershipObservationFailure('conflicting gate tree owners for '+group);
  for(const verify of owners.values())verify();
  return [...owners.keys()][0];
}

/** A process's one unified cgroup path; anything else is an observation failure. */
function unifiedGroup(pid:number,proc:string,files:TreeProcessFiles):string{
  const lines=processCgroup(pid,proc,files).trim().split('\n'),group=lines.length===1&&/^0::(\/.*)$/.exec(lines[0]!)?.[1];
  if(!group||group.split('/').some(part=>part==='.'||part==='..'))throw new OwnershipObservationFailure('invalid unified cgroup identity');
  return group;
}
const deniedRead=(error:unknown)=>['EACCES','EPERM'].includes((error as NodeJS.ErrnoException).code??'');
/** Process scans treat denied observations in nts cgroups as unknown. */
const ntsGroup=(group:string)=>group.split('/').some(part=>/^nts(?:[.-]|$)/.test(part));
/** An app scope can carry a terminal session, with any working directory. */
function terminalScope(group:string):boolean{
  const parts=group.split('/'),app=parts.indexOf('app.slice');
  return parts.some((part,index)=>part.endsWith('.scope')&&(part.startsWith('tmux-spawn-')||app>=0&&index>app));
}
/** Use the exact rank slice under the common nts parent. Its descendants
 * inherit the rank, regardless of their transient unit names. */
function rankedGroup(group:string){
  const parts=group.split('/'),parent=parts.indexOf(RANK_SLICE),slice=parts[parent+1];
  if(parent<0||!Object.values(RANK_SLICES).some(known=>known===slice))return;
  return {parent:parts.slice(0,parent+1).join('/'),slice};
}
/** This user's processes and their stat records, by the rule every observer
 * here shares; each process that could not be read is named in `unreadable`. */
function ownProcessStats({proc=PROC,self,pids,cgroups,files=liveTreeProcessFiles}:TreeProcessOptions,unreadable:Error[]){
  const uid=files.uid();
  const names=pids===undefined?files.entries(proc).filter(name=>/^[1-9][0-9]*$/.test(name)):pids.map(String);
  const candidates:number[]=[];
  for(const pid of names){
    if(Number(pid)===self)continue;
    const dir=join(proc,pid);
    try{
      // Non-dumpable processes may have root-owned proc inodes. status owns UID.
      const status=procText(join(dir,'status'),files),owner=/^Uid:\s+(\d+)\s+\d+\s+\d+\s+\d+$/m.exec(status);
      if(!owner)throw new OwnershipObservationFailure('process has no UID observation');
      if(Number(owner[1])===uid)candidates.push(Number(pid));
    }catch(error){
      observation(error,{proc,cgroups});
      if(processEntryGone(error)){
        try{if(!processStillLive(Number(pid),proc,files))continue;}
        catch(again){observation(again,{proc,cgroups});}
      }
      unreadable.push(Error('unreadable process ownership '+dir,{cause:error}));
    }
  }
  // Retry malformed stats only after every same-uid candidate was observed.
  // Filtering UID first keeps unrelated users outside this ownership scan.
  return readProcessStats(candidates,pid=>procStat(pid,proc,files),(pid,error)=>{
    unreadable.push(Error('unreadable process ownership '+join(proc,String(pid)),{cause:statObservation(error,proc)}));
  });
}

export function observeTreeProcesses(roots:readonly string[],{proc=PROC,self,ownPin,pids,runTrees,cgroups,files=liveTreeProcessFiles}:TreeProcessOptions={},scope?:TreeProcessScope):TreeProcessObservation{
  const privateRunTemporary=scope==='private-run-temporary';
  const normalized=roots.map(root=>resolve(root));
  const reading:TreeProcessObservation={users:[],ignored:[],unreadable:[]};
  const records=ownProcessStats({proc,self,pids,cgroups,files},reading.unreadable);
  for(const [number,stat] of records){
    if(!stat.live)continue;
    const pid=String(number),dir=join(proc,pid),birth=String(stat.started);
    const denials:Error[]=[];
    // The rank can explain a missing link, but every readable link can
    // establish ownership, including one after the first denial.
    const inspectRead=<T,>(read:()=>T):T|undefined=>{
      try{return read();}catch(error){
        if(!privateRunTemporary||!deniedRead(error))throw error;
        denials.push(observation(error,{proc,cgroups}) as Error);
        return undefined;
      }
    };
    try{
      const inspect=(link:string):boolean=>{
        if(ownPin?.owns(Number(pid),link,birth))return false;
        let path:string;
        try{
          const target=inspectRead(()=>procRead(join(dir,link),files.link));
          if(target===undefined)return false;
          path=target.replace(/ \(deleted\)$/,'');
        }
        catch(error){if(missing(error))return false;throw error;}
        const root=normalized.find(root=>under(root,path));if(!root)return false;
        const command=procText(join(dir,'comm'),files).trim()||'?';
        const shown=relative(root,path)||'.';
        const where=link==='cwd'?'its working directory':link==='exe'?'its executable '+shown:'an open file '+shown;
        reading.users.push({pid:Number(pid),command,where,link,path});return true;
      };
      if(inspect('cwd')||inspect('exe'))continue;
      const descriptors=inspectRead(()=>procRead(join(dir,'fd'),files.entries))??[];
      if(descriptors.some(fd=>inspect('fd/'+fd)))continue;
      if(denials.length)throw denials[0];
    }catch(error){
      observation(error,{proc,cgroups});
      try{
        if(!processStillLive(number,proc,files,birth))continue;
        const group=unifiedGroup(number,proc,files);
        if(deniedRead(error)&&!(privateRunTemporary&&(group==='/'||terminalScope(group)))){
          if(!ntsGroup(group)){
            const command=procText(join(dir,'comm'),files).trim();
            if(!processStillLive(number,proc,files,birth))continue;
            reading.ignored.push({pid:Number(pid),birth,command,group});continue;
          }
          const tree=ownedRun(group,{proc,runTrees,cgroups,files});
          if(tree){
            // The process must still be the same actor in the same owned unit.
            const currentGroup=processCgroup(number,proc,files).trim();
            const root=normalized.find(root=>under(root,tree)||under(tree,root));
            const command=root?procText(join(dir,'comm'),files).trim()||'?':'';
            if(!processStillLive(number,proc,files,birth))continue;
            if(currentGroup!=='0::'+group)throw new OwnershipObservationFailure('process cgroup changed during attribution '+pid);
            if(root)reading.users.push({pid:number,command,where:'its owned gate run in '+tree+'; cgroup '+group,link:'cgroup',path:tree});
            continue;
          }
          if(error===denials[0]&&self!==undefined){
            const foreign=rankedGroup(group);
            const own=foreign&&rankedGroup(unifiedGroup(self,proc,files));
            if(foreign&&own&&foreign.parent===own.parent&&foreign.slice!==own.slice){
              const command=procText(join(dir,'comm'),files).trim()||'?';
              if(unifiedGroup(number,proc,files)!==group)throw new OwnershipObservationFailure('process cgroup changed during attribution '+pid);
              if(!processStillLive(number,proc,files,birth))continue;
              (reading.foreignRank??=[]).push({pid:number,birth,command,group,denied:denials.map(errorText)});
              continue;
            }
          }
        }
        throw new OwnershipObservationFailure('live unreadable tool process '+pid+'; cgroup '+group+': '+errorText(error));
      }catch(reason){
        observation(reason,{proc,cgroups});
        // Only a failed read of this candidate can prove its departure.
        const path=(reason as NodeJS.ErrnoException).path;
        if(processEntryGone(reason)&&path!==undefined&&under(resolve(dir),resolve(path))){
          try{if(!processStillLive(number,proc,files,birth))continue;}
          catch(again){observation(again,{proc,cgroups});}
        }
        reading.unreadable.push(Error('tree ownership keeps unreadable process '+pid+': '+errorText(reason),{cause:error}));
      }
    }
  }
  reading.users.sort((a,b)=>a.pid-b.pid);return reading;
}
/** A live process of this user running a named executable, for a guard that
 * judges what script it runs: its birth in clock ticks since boot, command
 * line and working directory. */
export type ExecutableUser={pid:number;started:number;exe:string;argv:string[];cwd:string};
/** `bootWallMs` is the kernel's boot time (/proc/stat btime) in wall-clock
 * milliseconds; it is whole seconds, rounded down, so a birth computed from
 * it is never later than the true one. */
export type ExecutableObservation={bootWallMs:number;users:ExecutableUser[];unreadable:Error[]};
/**
 * Every live process of this user whose executable's file name is `name`,
 * with the same reading rule as observeTreeProcesses: a process that left is
 * no user, one denied outside nts cgroups is ignored, and any other failed
 * read is named in `unreadable`, which a caller must treat as unknown.
 */
export function observeExecutables(name:string,{proc=PROC,self,pids,cgroups,files=liveTreeProcessFiles}:TreeProcessOptions={}):ExecutableObservation{
  const unreadable:Error[]=[],users:ExecutableUser[]=[];
  const btime=/^btime (\d+)$/m.exec(procText(join(proc,'stat'),files))?.[1];
  if(btime===undefined)throw new OwnershipObservationFailure('unreadable boot time');
  const bootWallMs=Number(btime)*1000;
  for(const [number,stat] of ownProcessStats({proc,self,pids,cgroups,files},unreadable)){
    if(!stat.live)continue;
    const dir=join(proc,String(number)),birth=String(stat.started);
    try{
      const exe=procRead(join(dir,'exe'),files.link).replace(/ \(deleted\)$/,'');
      if(basename(exe)!==name)continue;
      const argv=procText(join(dir,'cmdline'),files).split('\0');
      if(argv.at(-1)==='')argv.pop();
      const cwd=procRead(join(dir,'cwd'),files.link).replace(/ \(deleted\)$/,'');
      // A PID reused while it was read is another process: it is none of these.
      if(processStillLive(number,proc,files,birth))users.push({pid:number,started:stat.started,exe,argv,cwd});
    }catch(error){
      observation(error,{proc,cgroups});
      try{
        if(!processStillLive(number,proc,files,birth))continue;
        if(deniedRead(error)&&!ntsGroup(unifiedGroup(number,proc,files)))continue;
        unreadable.push(Error('unreadable process '+number+': '+errorText(error),{cause:error}));
      }catch(reason){
        observation(reason,{proc,cgroups});
        unreadable.push(Error('unreadable process '+number+': '+errorText(reason),{cause:reason}));
      }
    }
  }
  users.sort((a,b)=>a.pid-b.pid);
  return {bootWallMs,users,unreadable};
}
function complete(reading:TreeProcessObservation):void{
  if(reading.unreadable.length)throw new TreeOwnershipUnavailable(reading.unreadable);
}
/** Pool reset/release and reclamation consume this same observation and rule. */
export function treeUsers(tree:string,options:TreeProcessOptions={}):TreeUser[]{
  const files=options.files??liveTreeProcessFiles;
  let root:string;try{root=files.physical(tree);}catch(error){if(missing(error))return [];throw error;}
  const reading=observeTreeProcesses([root],{self:files.self(),...options});
  // A known owner already refuses reset; missing observations never certify idle.
  if(!reading.users.length)complete(reading);
  return reading.users.map(({pid,command,where})=>({pid,command,where}));
}
export function assertNoProcessUsers(roots:readonly string[],options:TreeProcessOptions={}):string[]{
  return assertNoObservedProcessUsers(observeTreeProcesses(roots,options));
}
/** The same guard consumes a run's supplied process observation. */
export function assertNoObservedProcessUsers(reading:TreeProcessObservation):string[]{
  const owner=reading.users[0];if(owner)throw Error('process '+owner.pid+' owns '+owner.link+' in '+owner.path);
  complete(reading);return reading.ignored.map(row=>'ignored non-dumpable outside nts: pid '+row.pid+' '+row.command+'; birth '+row.birth+'; cgroup '+row.group);
}
export function describeUsers(users:readonly TreeUser[],most=3):string{
  const named=users.slice(0,most).map(user=>`pid ${user.pid} ${user.command} (${user.where})`);
  return users.length>most?`${named.join(', ')} and ${users.length-most} more`:named.join(', ');
}
