import {lstatSync,readFileSync,readdirSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname,isAbsolute,join,resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {DiskCapacity,type DiskFilesystem} from '../gate/disk-capacity.ts';
import {durableRecord} from '../gate/durable-record.ts';
import {diskDevice,type DiskSpace,type HostObservations} from '../gate/host-observations.ts';
import {reserveJob} from '../gate/memory-ledger.ts';
import {assertStateVersion,assertWritableState} from '../gate/state-version.ts';
import {sharedCheckout} from '../landing/git.ts';
import {layout} from './layout.ts';

type Measurement={bytes:number;at:string};
type Holder={path:string;size:Measurement|null;state:'measured'|'incomplete'|'deferred'};
type Holders={device:string;mount:string;holders:Holder[];complete:boolean};
export type DiskCensus={version:2;at:string;filesystems:Holders[];notes:string[];pending:string[]};
type PreviousCensus={version:1;at:string;filesystems:{device:string;mount:string;holders:{path:string;bytes:number}[];complete?:boolean}[];notes:string[]};
type DiskObservations=Pick<HostObservations,'disk'|'censusAllocatedBytes'|'now'>;
const VERSION=2;
const WALK_BUDGET_MS=25*60_000;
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

/** Take today's turn in the rotation. A holder gets a new dated size only
 * when every share completes. Unreached holders get their turn before a
 * failed or expensive earlier holder can take the next day's whole budget. */
export function measureDiskCensus(paths:Iterable<string>,filesystems:readonly DiskFilesystem[],host:DiskObservations,
  {now=()=>new Date(),deadline=host.now()+WALK_BUDGET_MS,previous}:{now?:()=>Date;deadline?:number;previous?:DiskCensus|null}={}):DiskCensus{
  const notes=new Set<string>();
  const disk=memo(path=>host.disk(path));
  const allocated=memo(path=>{
    const remaining=Math.floor(deadline-host.now());
    if(remaining<=0)throw Error('disk census walk budget exhausted');
    return host.censusAllocatedBytes(path,remaining);
  });
  const rows=new Map(filesystems.map(({device,mount})=>[device,{device,mount,holders:[] as Holder[],complete:true}]));
  const lastByDevice=new Map(filesystems.map(({device,mount})=>[device,new Map(previous?.filesystems
    .find(row=>row.device===device&&row.mount===mount)?.holders.map(row=>[row.path,row.size]))]));
  const last=new Map<string,number>();
  for(const sizes of lastByDevice.values())for(const [path,size] of sizes)if(size)last.set(path,Date.parse(size.at));
  const carried=new Set(previous?.pending),pending:string[]=[];
  const ordered=outermost(paths).sort((a,b)=>Number(carried.has(b))-Number(carried.has(a))||
    (last.get(a)??-Infinity)-(last.get(b)??-Infinity)||a.localeCompare(b));
  const record=(device:string,path:string,state:Holder['state'],size?:Measurement)=>{
    const row=rows.get(device)!;
    row.holders.push({path,state,size:size??lastByDevice.get(device)?.get(path)??null});
    if(state!=='measured')row.complete=false;
  };
  for(const path of ordered){
    let roots:Map<string,string[]>;
    try{
      if(!lstatSync(path).isDirectory())continue;
      roots=walkRoots(path,disk);
    }catch(error){
      if(!missing(error)){
        notes.add(`disk holder ${path} unmeasured: ${message(error)}`);
        for(const row of rows.values()){
          row.complete=false;
          if(lastByDevice.get(row.device)?.has(path))record(row.device,path,'incomplete');
        }
      }
      continue;
    }
    const shares=[...roots].filter(([device])=>rows.has(device));
    if(!shares.length)continue;
    if(host.now()>=deadline){
      pending.push(path);
      for(const [device] of shares)record(device,path,'deferred');
      continue;
    }
    let complete=true;
    const sizes=new Map<string,number>();
    for(const [device,starts] of shares){
      let bytes=0;
      for(const start of starts){
        try{bytes+=allocated(start);}
        catch(error){complete=false;notes.add(`disk holder ${start} unmeasured: ${message(error)}`);}
      }
      sizes.set(device,bytes);
    }
    const at=now().toISOString();
    for(const [device] of shares)record(device,path,complete?'measured':'incomplete',complete?{bytes:sizes.get(device)!,at}:undefined);
  }
  if(pending.length)notes.add(`disk census deferred ${pending.length} holder(s) to the next run when its walk budget ended`);
  for(const row of rows.values()){
    row.holders.sort((a,b)=>(b.size?.bytes??-1)-(a.size?.bytes??-1)||a.path.localeCompare(b.path));
  }
  return {version:VERSION,at:now().toISOString(),filesystems:[...rows.values()],notes:[...notes],pending};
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
  if(!Array.isArray(record.pending)||record.pending.some(value=>!path(value))||record.filesystems.some(row=>typeof row.complete!=='boolean'||
    row.holders.some(holder=>!holder||!path(holder.path)||!['measured','incomplete','deferred'].includes(holder.state)||
      (holder.size===null?holder.state==='measured':!holder.size||!bytes(holder.size.bytes)||!date(holder.size.at)))))throw invalid();
  return record;
}

export const ntsCacheName=(name:string)=>/^nts(?:[-_.]|$)/.test(name);

async function main(file:string):Promise<void>{
  const capacity=new DiskCapacity({pool:null});
  const deadline=capacity.host.now()+WALK_BUDGET_MS;
  const job=await reserveJob({key:'disk-census',what:'daily disk census'},{report:console.log});
  try{
    const cache=join(homedir(),'.cache'),repo=process.cwd();
    const paths=[sharedCheckout(repo),...readdirSync(cache).filter(ntsCacheName).map(name=>join(cache,name))];
    assertWritableState(file,VERSION);
    let previous:DiskCensus|null=null;
    try{previous=readDiskCensus(file);}
    catch(error){console.log(`disk census previous record unavailable: ${message(error)}`);}
    const record=measureDiskCensus(paths,capacity.filesystems(),capacity.host,{deadline,previous});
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
