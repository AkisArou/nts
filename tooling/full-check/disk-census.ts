import {lstatSync,readFileSync,readdirSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname,isAbsolute,join,relative,resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {DiskCapacity,describeDiskWait,type DiskFilesystem,type TemporaryDiskWait} from '../gate/disk-capacity.ts';
import {durableRecord} from '../gate/durable-record.ts';
import {diskDevice,type DiskSpace,type HostObservations} from '../gate/host-observations.ts';
import { admitJob } from '../gate/job-admission.ts';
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
 * paths on one device together, because the budget needs their joint size. */
function measureHolders(paths:Iterable<string>,filesystems:readonly DiskFilesystem[],disk:(path:string)=>DiskSpace,
  allocated:(path:string)=>number,hasTime:()=>boolean,now:()=>Date,notes:Set<string>,previous?:Inventory,
  issueCache?:string):Inventory{
  const rows=new Map(filesystems.map(({device,mount})=>[device,{device,mount,holders:[] as Holder[],complete:true}]));
  const lastByDevice=new Map(filesystems.map(({device,mount})=>[device,new Map(previous?.filesystems
    .find(row=>row.device===device&&row.mount===mount)?.holders.map(row=>[row.path,row]))]));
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
  if(!inventory(record)||record.issueScratch!==undefined&&!inventory(record.issueScratch))throw invalid();
  return record;
}

type WaitCensus={at:string;complete:boolean;holders:{path:string;size:Measurement;state:Holder['state']}[]};
export type ReportedDiskWait=TemporaryDiskWait&{census?:WaitCensus};

/** Snapshot only the published holder measurements for this device. Bind
 * mounts can have different names for that device. */
export function observedDiskWait(wait:TemporaryDiskWait,census:DiskCensus|null):ReportedDiskWait{
  const filesystem=census?.filesystems.find(row=>row.device===wait.device);
  if(!census||!filesystem)return wait;
  const holders=filesystem.holders.flatMap(({path,size,state})=>size?[{path,size,state}]:[])
    .sort((a,b)=>b.size.bytes-a.size.bytes||a.path.localeCompare(b.path)).slice(0,5);
  return {...wait,census:{at:census.at,complete:filesystem.complete,holders}};
}

export function describeFullCheckDiskWait(wait:ReportedDiskWait):string{
  const filesystem=`filesystem ${wait.mount??'unknown (historical)'}, device ${wait.device??'unknown (historical)'}`;
  const census=wait.census;
  const holders=census?.holders.map(({path,size,state})=>
    `${path} ${(size.bytes/2**30).toFixed(1)} GiB (as of ${size.at}${state==='measured'?'':`, ${state}`})`).join(', ');
  const report=holders?`largest measured holders ${holders}`:census?.complete?'no declared holders in the census':'largest holders unmeasured';
  const coverage=census?census.complete?'':` (census incomplete at ${census.at})`:' (no census for this device)';
  return `${describeDiskWait(wait)}; ${filesystem}; since ${wait.since}; ${report}${coverage}`;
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

async function main(file:string):Promise<void>{
  const capacity=new DiskCapacity({pool:null});
  const deadline=capacity.host.now()+WALK_BUDGET_MS;
  const job=await admitJob({key:'disk-census',what:'daily disk census'},{report:console.log});
  try{
    const cache=join(homedir(),'.cache'),repo=process.cwd();
    const paths=[sharedCheckout(repo),...readdirSync(cache).filter(ntsCacheName).map(name=>join(cache,name))];
    assertWritableState(file,VERSION);
    let previous:DiskCensus|null=null;
    try{previous=readDiskCensus(file);}
    catch(error){console.log(`disk census previous record unavailable: ${message(error)}`);}
    const record=measureDiskCensus(paths,capacity.filesystems(),capacity.host,{deadline,previous,
      issueScratch:{cache,paths:issueScratchPaths(cache,paths)}});
    assertWritableState(file,VERSION);
    durableRecord(file,record);
    console.log(`disk census ${record.at}: ${record.filesystems.length} filesystem(s), ${record.notes.length} observation note(s)`);
    for(const note of record.notes)console.log(note);
  }finally{job.release();await job.closed;}
}

async function cli():Promise<void>{
  const [file,...extra]=process.argv.slice(2);
  if(extra.length||file&&!isAbsolute(file))throw Error('usage: disk-census.ts [absolute-output-file]');
  await main(file??layout().diskCensus);
}

if(process.argv[1]&&pathToFileURL(resolve(process.argv[1])).href===import.meta.url){
  void cli().catch(error=>{console.error(`disk census: ${message(error)}`);process.exitCode=1;});
}
