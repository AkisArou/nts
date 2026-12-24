import {lstatSync,readFileSync,readdirSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname,isAbsolute,join,relative,resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {DiskCapacity,RECLAIM_AGAIN_MS,describeDiskWait,type DiskFilesystem,type TemporaryDiskWait} from '../gate/disk-capacity.ts';
import {describeReclamation} from '../gate/disk-reclamation.ts';
import {durableRecord} from '../gate/durable-record.ts';
import {diskDevice,type DiskSpace,type HostObservations} from '../gate/host-observations.ts';
import {assertStateVersion,assertWritableState} from '../gate/state-version.ts';
import {sharedCheckout} from '../landing/git.ts';
import {layout} from './layout.ts';
import {issueScratchNumber} from './keep.ts';

type Measurement={bytes:number;at:string};
type Holder={path:string;size:Measurement|null;state:'measured'|'incomplete'|'deferred'};
type Holders={device:string;mount:string;holders:Holder[];complete:boolean};
type Inventory={filesystems:Holders[];pending:string[]};
type Walk={path:string;device:string;starts:string[]|null};
type WalkGroup={issue:number|null;walks:Walk[]};
export type DiskCensus={version:2;at:string;notes:string[];issueScratch?:Inventory}&Inventory;
type PreviousCensus={version:1;at:string;filesystems:{device:string;mount:string;holders:{path:string;bytes:number}[];complete?:boolean}[];notes:string[]};
type DiskObservations=Pick<HostObservations,'disk'|'censusAllocatedBytes'|'now'>;
const VERSION=2;
const WALK_BUDGET_MS=25*60_000;
/** A census older than this has missed at least one daily run: its readers
 * name it stale, with its age. */
export const STALE_CENSUS_MS=26*3_600_000;
const ISSUE_WALK_BUDGET_MS=5*60_000;
const missing=(error:unknown)=>(error as NodeJS.ErrnoException).code==='ENOENT';
const message=(error:unknown)=>error instanceof Error?error.message:String(error);

/** Memoize a single census's observations, including faults, so overlapping
 * holders reuse the exact mount-boundary measurements. */
function memo<T>(read:(path:string)=>T):(path:string)=>T{
  const values=new Map<string,{value:T}|{error:unknown}>();
  return path=>{
    let result=values.get(path);
    if(!result){
      try{result={value:read(path)};}catch(error){result={error};}
      values.set(path,result);
    }
    if('error' in result)throw result.error;
    return result.value;
  };
}

/** `du -x` accounts for the starting device until a foreign mount. A later
 * mount can re-enter that same device behind the boundary and needs its own
 * walk. Compare each mount to its immediate parent to find these starts. */
function walkRoots(path:string,disk:(path:string)=>DiskSpace):Map<string,string[]>{
  const initial=disk(path), roots=new Map([[diskDevice(initial),[path]]]);
  for(const mount of initial.mountIdentity?.descendants??[]){
    const device=diskDevice(disk(mount));
    if(device===diskDevice(disk(dirname(mount))))continue;
    const starts=roots.get(device);
    if(starts)starts.push(mount);
    else roots.set(device,[mount]);
  }
  return roots;
}

function outermost(paths:Iterable<string>):string[]{
  const distinct=new Set(paths);
  return [...distinct].filter(path=>{
    let parent=path;
    while(dirname(parent)!==parent){
      parent=dirname(parent);
      if(distinct.has(parent))return false;
    }
    return true;
  });
}

/** The outer census rotates holders. The scratch pass rotates an issue's
 * paths on one device together, because the budget needs their joint size.
 * A row is the filesystem of one DISK_FLOORS anchor (its `mount`): the
 * device (st_dev) is this boot's observation, so earlier measurements carry
 * over by anchor alone. */
function measureHolders(paths:Iterable<string>,filesystems:readonly DiskFilesystem[],disk:(path:string)=>DiskSpace,
  allocated:(path:string)=>number,hasTime:()=>boolean,now:()=>Date,notes:Set<string>,previous?:Inventory,
  issueCache?:string):Inventory{
  const rows=new Map(filesystems.map(({device,mount})=>[device,{device,mount,holders:[] as Holder[],complete:true}]));
  const lastByDevice=new Map(filesystems.map(({device,mount})=>[device,new Map(previous?.filesystems
    .find(row=>row.mount===mount)?.holders.map(row=>[row.path,row]))]));
  const last=new Map<string,number>();
  for(const holders of lastByDevice.values())for(const {path,size} of holders.values())if(size)last.set(path,Date.parse(size.at));
  const carried=new Map(previous?.pending.map((path,index)=>[path,index])),pending=new Set<string>();
  const record=(device:string,path:string,state:Holder['state'],size?:Measurement)=>{
    const row=rows.get(device)!;
    row.holders.push({path,state,size:size??lastByDevice.get(device)?.get(path)?.size??null});
    if(state!=='measured')row.complete=false;
  };
  const groups=new Map<string,WalkGroup>();
  const add=(issue:number|null,walk:Walk)=>{
    const key=issue===null?walk.path:`${walk.device}\0${issue}`;
    const group=groups.get(key)??{issue,walks:[]};
    group.walks.push(walk);
    groups.set(key,group);
  };
  for(const path of outermost(paths).sort((a,b)=>a.localeCompare(b))){
    const issue=issueCache===undefined?null:issueScratchNumber(relative(issueCache,path));
    if(issueCache!==undefined&&issue===null)continue;
    try{
      if(!lstatSync(path).isDirectory())continue;
      for(const [device,starts] of walkRoots(path,disk)){
        if(rows.has(device))add(issue,{path,device,starts});
      }
    }catch(error){
      if(!missing(error)){
        notes.add(`disk holder ${path} unmeasured: ${message(error)}`);
        for(const row of rows.values()){
          row.complete=false;
          if(issue!==null)add(issue,{path,device:row.device,starts:null});
          else if(lastByDevice.get(row.device)?.has(path))record(row.device,path,'incomplete');
        }
      }
    }
  }
  const ordered=[...groups].map(([key,{issue,walks}])=>{
    const deferred=walks.map(({path,device})=>issue===null
      ? carried.has(path)?0:Infinity
      : lastByDevice.get(device)?.get(path)?.state==='deferred'?carried.get(path)??Infinity:Infinity);
    const sizes=walks.map(({path,device})=>{
      if(issue===null)return last.get(path)??-Infinity;
      const size=lastByDevice.get(device)?.get(path)?.size;
      return size?Date.parse(size.at):-Infinity;
    });
    return {key,issue,walks,carried:Math.min(...deferred),last:Math.min(...sizes)};
  }).sort((a,b)=>a.carried-b.carried||a.last-b.last||(a.issue??0)-(b.issue??0)||a.key.localeCompare(b.key));
  const defer=(walks:readonly Walk[])=>{
    for(const {path,device} of walks){
      pending.add(path);
      record(device,path,'deferred');
    }
  };
  let first=true;
  for(const {issue,walks} of ordered){
    if(walks.some(walk=>walk.starts===null)){
      for(const {device,path} of walks)record(device,path,'incomplete');
      continue;
    }
    if(!hasTime()){
      defer(walks);
      continue;
    }
    let complete=true;
    const sizes:number[]=[];
    for(const {starts} of walks){
      if(issue!==null&&!hasTime()){complete=false;break;}
      let bytes=0;
      for(const start of starts!){
        try{bytes+=allocated(start);}
        catch(error){complete=false;notes.add(`disk holder ${start} unmeasured: ${message(error)}`);}
      }
      sizes.push(bytes);
    }
    if(issue!==null&&!complete&&!hasTime()&&!first){
      // Give a group cut short by an earlier group the first turn it missed.
      // A group that already took the first turn yields to the deferred work.
      defer(walks);
    }else{
      const at=now().toISOString();
      for(const [index,{device,path}] of walks.entries())record(device,path,complete?'measured':'incomplete',complete?{bytes:sizes[index]!,at}:undefined);
    }
    first=false;
  }
  if(pending.size)notes.add(`disk census deferred ${pending.size} holder(s) to the next run when its walk budget ended`);
  for(const row of rows.values()){
    row.holders.sort((a,b)=>(b.size?.bytes??-1)-(a.size?.bytes??-1)||a.path.localeCompare(b.path));
  }
  return {filesystems:[...rows.values()],pending:[...pending]};
}

export function measureDiskCensus(paths:Iterable<string>,filesystems:readonly DiskFilesystem[],host:DiskObservations,
  {now=()=>new Date(),deadline=host.now()+WALK_BUDGET_MS,previous,issueScratch}:{
    now?:()=>Date;deadline?:number;previous?:DiskCensus|null;issueScratch?:{cache:string;paths:readonly string[]}
  }={}):DiskCensus{
  const notes=new Set<string>(),disk=memo(path=>host.disk(path));
  const collect=(roots:Iterable<string>,devices:readonly DiskFilesystem[],until:number,prior?:Inventory,issueCache?:string)=>{
    const allocated=memo(path=>{
      const remaining=Math.floor(until-host.now());
      if(remaining<=0)throw Error('disk census walk budget exhausted');
      return host.censusAllocatedBytes(path,remaining);
    });
    return measureHolders(roots,devices,disk,allocated,()=>Math.floor(until-host.now())>0,now,notes,prior,issueCache);
  };
  const issueBudget=issueScratch?Math.min(ISSUE_WALK_BUDGET_MS,Math.max(0,deadline-host.now())/5):0;
  const inventory=collect(paths,filesystems,deadline-issueBudget,previous??undefined);
  let scratch:Inventory|undefined;
  if(issueScratch){
    const fullCheck=layout(issueScratch.cache),devices=new Set<string>();
    for(const path of [fullCheck.tree,fullCheck.target]){
      try{devices.add(diskDevice(disk(path)));}
      catch(error){notes.add(`issue scratch budget device for ${path} unmeasured: ${message(error)}`);}
    }
    scratch=collect(issueScratch.paths,filesystems.filter(row=>devices.has(row.device)),deadline,previous?.issueScratch,issueScratch.cache);
  }
  return {version:VERSION,at:now().toISOString(),...inventory,notes:[...notes],...(scratch&&{issueScratch:scratch})};
}

export function readDiskCensus(file:string):DiskCensus|null{
  let text:string;
  try{text=readFileSync(file,'utf8');}catch(error){if(missing(error))return null;throw error;}
  const record=JSON.parse(text) as DiskCensus|PreviousCensus;
  assertStateVersion(record,VERSION,file);
  const date=(value:unknown)=>typeof value==='string'&&Number.isFinite(Date.parse(value));
  const bytes=(value:unknown)=>typeof value==='number'&&Number.isSafeInteger(value)&&value>=0;
  const path=(value:unknown)=>typeof value==='string'&&isAbsolute(value);
  const invalid=()=>Error(`invalid disk census: ${file}`);
  if((record?.version!==VERSION&&record?.version!==1)||!date(record.at)||
     !Array.isArray(record.notes)||record.notes.some(note=>typeof note!=='string')||!Array.isArray(record.filesystems)||
     record.filesystems.some(row=>!row||typeof row.device!=='string'||!path(row.mount)||!Array.isArray(row.holders)))throw invalid();
  if(record.version===1){
    if(record.filesystems.some(row=>row.holders.some(holder=>!holder||!path(holder.path)||!bytes(holder.bytes))))throw invalid();
    return {...record,version:VERSION,pending:[],filesystems:record.filesystems.map(row=>({...row,complete:row.complete===true&&row.holders.length<5,
      holders:row.holders.map(holder=>({path:holder.path,state:'measured',size:{bytes:holder.bytes,at:record.at}}))}))};
  }
  const inventory=(value:Inventory)=>value&&Array.isArray(value.pending)&&value.pending.every(path)&&Array.isArray(value.filesystems)&&
    value.filesystems.every(row=>row&&typeof row.device==='string'&&path(row.mount)&&typeof row.complete==='boolean'&&Array.isArray(row.holders)&&
      row.holders.every(holder=>holder&&path(holder.path)&&['measured','incomplete','deferred'].includes(holder.state)&&
        (holder.size===null?holder.state!=='measured':holder.size&&bytes(holder.size.bytes)&&date(holder.size.at))));
  const distinct=(value:Inventory)=>new Set(value.filesystems.map(row=>row.mount)).size===value.filesystems.length;
  if(!inventory(record)||record.issueScratch!==undefined&&!inventory(record.issueScratch))throw invalid();
  // One row per anchor: two rows naming one filesystem would merge or shadow each other.
  if(!distinct(record)||record.issueScratch!==undefined&&!distinct(record.issueScratch))throw invalid();
  return record;
}

/** A census's age in words: hours and minutes under a day, else days and hours. */
export function censusAge(ms:number):string{
  const minutes=Math.max(0,Math.floor(ms/60_000));
  return minutes<1440?`${Math.floor(minutes/60)}h ${minutes%60}m`:`${Math.floor(minutes/1440)}d ${Math.floor(minutes/60)%24}h`;
}

/** A measurement's version-1 disk receipt, which supervisors of other
 * revisions write and read across a handoff: the census row of the wait's
 * filesystem, its largest holders, with the census's date. Present only when
 * the census has that row. Its shape never changes; additions go beside it. */
type WaitCensus={at:string;complete:boolean;holders:{path:string;size:Measurement;state:Holder['state']}[]};
/** Added beside it: the census the wait was observed against, whatever rows
 * it has, and its age then. An older writer records none; its age is then
 * the census's age when the wait began. */
type WaitCensusSeen={at:string;ageMs?:number};
/** What the supervisor's own reclamation on the wait's filesystem did. */
export type WaitReclamation={at:string;removed:{root:string;kind:string;allocatedBytes:number}[];kept:{root:string;reason:string}[]};
/** `census` is version 1's row evidence; `censusSeen` is set whenever a
 * census exists. A wait whose filesystem names no declared anchor says why
 * in `unplaced`. Every field after `census` is optional and additive. */
export type ReportedDiskWait=TemporaryDiskWait&{census?:WaitCensus;censusSeen?:WaitCensusSeen;unplaced?:string;reclamation?:WaitReclamation;
  /** Set when its supervisor was named no reclaim capability: nothing reclaims while it waits. */
  unreclaimed?:'no reclaim capability'};

/** The full check's reclamation while its candidate waits for disk: main's
 * code reclaims the approved kinds on the wait's filesystem through
 * `capacity` (the machine's pool), on that filesystem's first wait and at
 * most every RECLAIM_AGAIN_MS after, as a waiting admission does. Held trees
 * and current build output stay by reclamation's own guards. */
export function waitReclaimer(capacity:()=>DiskCapacity,clock:Pick<HostObservations,'now'|'wallNow'>,log:(line:string)=>void){
  const reclaimedAt=new Map<string,number>();
  return (wait:TemporaryDiskWait,filesystem:string):WaitReclamation|undefined=>{
    const last=reclaimedAt.get(filesystem);
    if(last!==undefined&&clock.now()-last<RECLAIM_AGAIN_MS)return undefined;
    reclaimedAt.set(filesystem,clock.now());
    try{
      const report=capacity().reclaim(wait.path);
      if(!report)return undefined;
      log(`full check disk reclamation on ${filesystem} for ${wait.what}:${describeReclamation(report)||' nothing to reclaim'}`);
      return {at:new Date(clock.wallNow()).toISOString(),
        removed:report.removed.map(({root,kind,allocatedBytes})=>({root,kind,allocatedBytes})),
        kept:report.kept.map(({root,reason})=>({root,reason}))};
    }catch(error){
      log(`full check disk reclamation on ${filesystem} for ${wait.what} failed: ${message(error)}`);
      return undefined;
    }
  };
}

/** The filesystem a wait waits on, by its DISK_FLOORS anchor: the one its
 * writer recorded, else this boot's mapping of its device. A device no
 * declared floor maps is named, never placed on '/'. */
export function waitAnchor(wait:TemporaryDiskWait,anchorOf:(device:string)=>string|undefined):{anchor:string}|{unplaced:string}{
  if(wait.anchor)return {anchor:wait.anchor};
  if(wait.device===undefined)return {unplaced:'its writer recorded no device (historical)'};
  const anchor=anchorOf(wait.device);
  return anchor?{anchor}:{unplaced:`device ${wait.device} maps to no declared disk floor (DISK_FLOORS)`};
}

/** Snapshot only the published holder measurements for the wait's filesystem,
 * matched by anchor: a reboot can renumber a device, and bind mounts give one
 * device several names. */
export function observedDiskWait(wait:TemporaryDiskWait,census:DiskCensus|null,
  {anchorOf=()=>undefined,now}:{anchorOf?:(device:string)=>string|undefined;now?:number}={}):ReportedDiskWait{
  const placed=waitAnchor(wait,anchorOf);
  const seen=census?{censusSeen:{at:census.at,...(now!==undefined&&{ageMs:Math.max(0,now-Date.parse(census.at))})}}:{};
  if('unplaced' in placed)return {...wait,...seen,unplaced:placed.unplaced};
  const filesystem=census?.filesystems.find(row=>row.mount===placed.anchor);
  if(!census||!filesystem)return {...wait,...seen};
  const holders=filesystem.holders.flatMap(({path,size,state})=>size?[{path,size,state}]:[])
    .sort((a,b)=>b.size.bytes-a.size.bytes||a.path.localeCompare(b.path)).slice(0,5);
  return {...wait,...seen,census:{at:census.at,complete:filesystem.complete,holders}};
}

const gibText=(bytes:number)=>(bytes/2**30).toFixed(1)+' GiB';

export function describeFullCheckDiskWait(wait:ReportedDiskWait):string{
  const filesystem=`filesystem ${wait.mount??'unknown (historical)'}, device ${wait.device??'unknown (historical)'}`;
  const row=wait.census;
  const holders=row?.holders.map(({path,size,state})=>
    `${path} ${gibText(size.bytes)} (as of ${size.at}${state==='measured'?'':`, ${state}`})`).join(', ');
  const report=holders?`largest measured holders ${holders}`:row?.complete?'no declared holders in the census':'largest holders unmeasured';
  // The census's date, age and stale marker accompany every wait it saw, with or without a row for it.
  // An older writer's receipt has only its row: the census's age is then its age when the wait began.
  const seen=wait.censusSeen??(row&&{at:row.at});
  const began=seen&&Date.parse(wait.since)-Date.parse(seen.at);
  const ageMs=seen?.ageMs??(began!==undefined&&Number.isFinite(began)?Math.max(0,began):undefined);
  const dated=seen&&`as of ${seen.at}${ageMs===undefined?'':`, ${censusAge(ageMs)} old${ageMs>STALE_CENSUS_MS?', stale':''}`}`;
  const coverage=wait.unplaced?` (${wait.unplaced}${dated?`; census ${dated}`:''})`
    : !dated?' (no census)'
    : row?`${row.complete?'':' (census incomplete)'} (census ${dated})`
    : ` (filesystem absent from the census ${dated})`;
  const reclaimed=wait.reclamation;
  const reclamation=reclaimed?`; reclaimed ${gibText(reclaimed.removed.reduce((sum,row)=>sum+row.allocatedBytes,0))} in ${reclaimed.removed.length} removal(s) at ${reclaimed.at}`
    +`${reclaimed.kept.length?`, kept ${reclaimed.kept.length}: ${reclaimed.kept.slice(0,3).map(row=>`${row.root} (${row.reason})`).join(', ')}${reclaimed.kept.length>3?', ...':''}`:''}`
    : wait.unreclaimed?`; ${wait.unreclaimed}`:'';
  return `${describeDiskWait(wait)}; ${filesystem}; since ${wait.since}; ${report}${coverage}${reclamation}`;
}

export const ntsCacheName=(name:string)=>/^nts(?:[-_.]|$)/.test(name);

function issueScratchPaths(cache:string,roots:readonly string[]):string[]{
  const parent=join(cache,'nts-scratch');
  let children:string[]=[];
  try{
    if(lstatSync(parent).isDirectory())children=readdirSync(parent).map(name=>join(parent,name));
  }
  catch(error){if(!missing(error))throw error;}
  return [...roots,...children].filter(path=>issueScratchNumber(relative(cache,path))!==null);
}

/** The daily census runs outside the machine's memory line, as the hourly
 * survey does: a bounded `du` walk (its unit caps its memory and run time,
 * unit.ts) must not starve behind the work whose disk it reports. Its walk
 * budget starts when the walk does. */
async function main(file:string):Promise<void>{
  const capacity=new DiskCapacity({pool:null});
  const cache=join(homedir(),'.cache'),repo=process.cwd();
  const paths=[sharedCheckout(repo),...readdirSync(cache).filter(ntsCacheName).map(name=>join(cache,name))];
  assertWritableState(file,VERSION);
  let previous:DiskCensus|null=null;
  try{previous=readDiskCensus(file);}
  catch(error){console.log(`disk census previous record unavailable: ${message(error)}`);}
  const record=measureDiskCensus(paths,capacity.filesystems(),capacity.host,{previous,
    issueScratch:{cache,paths:issueScratchPaths(cache,paths)}});
  assertWritableState(file,VERSION);
  durableRecord(file,record);
  console.log(`disk census ${record.at}: ${record.filesystems.length} filesystem(s), ${record.notes.length} observation note(s)`);
  for(const note of record.notes)console.log(note);
}

async function cli():Promise<void>{
  const [file,...extra]=process.argv.slice(2);
  if(extra.length||file&&!isAbsolute(file))throw Error('usage: disk-census.ts [absolute-output-file]');
  await main(file??layout().diskCensus);
}

if(process.argv[1]&&pathToFileURL(resolve(process.argv[1])).href===import.meta.url){
  void cli().catch(error=>{console.error(`disk census: ${message(error)}`);process.exitCode=1;});
}
