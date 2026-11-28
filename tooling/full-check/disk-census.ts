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

type Holder={path:string;bytes:number};
type Holders={device:string;mount:string;holders:Holder[];complete?:boolean};
export type DiskCensus={version:1;at:string;filesystems:Holders[];notes:string[]};
type DiskObservations=Pick<HostObservations,'disk'|'censusAllocatedBytes'|'now'>;
const VERSION=1;
const TOP_HOLDERS=5;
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

/** The once-a-day measurement. A failed share is omitted and its cause
 * recorded. Other holders and devices still get their measured sizes. */
export function measureDiskCensus(paths:Iterable<string>,filesystems:readonly DiskFilesystem[],host:DiskObservations,
  {now=()=>new Date(),deadline=host.now()+WALK_BUDGET_MS}:{now?:()=>Date;deadline?:number}={}):DiskCensus{
  const notes=new Set<string>();
  const disk=memo(path=>host.disk(path));
  const allocated=memo(path=>{
    const remaining=Math.floor(deadline-host.now());
    if(remaining<=0)throw Error('disk census walk budget exhausted');
    return host.censusAllocatedBytes(path,remaining);
  });
  const rows=new Map(filesystems.map(({device,mount})=>[device,{device,mount,holders:[] as Holder[],complete:true}]));
  for(const path of outermost(paths)){
    let roots:Map<string,string[]>;
    try{
      if(!lstatSync(path).isDirectory())continue;
      roots=walkRoots(path,disk);
    }catch(error){
      if(!missing(error)){
        notes.add(`disk holder ${path} unmeasured: ${message(error)}`);
        for(const row of rows.values())row.complete=false;
      }
      continue;
    }
    for(const [device,starts] of roots){
      const row=rows.get(device);
      if(!row)continue;
      let bytes=0, complete=true;
      for(const start of starts){
        try{bytes+=allocated(start);}
        catch(error){complete=false;notes.add(`disk holder ${start} unmeasured: ${message(error)}`);}
      }
      if(complete)row.holders.push({path,bytes});
      else row.complete=false;
    }
  }
  for(const row of rows.values()){
    row.holders.sort((a,b)=>b.bytes-a.bytes||a.path.localeCompare(b.path));
    row.holders.splice(TOP_HOLDERS);
  }
  return {version:VERSION,at:now().toISOString(),filesystems:[...rows.values()],notes:[...notes]};
}

export function readDiskCensus(file:string):DiskCensus|null{
  let text:string;
  try{text=readFileSync(file,'utf8');}catch(error){if(missing(error))return null;throw error;}
  const record=JSON.parse(text) as DiskCensus;
  assertStateVersion(record,VERSION,file);
  if(record?.version!==VERSION||typeof record.at!=='string'||!Number.isFinite(Date.parse(record.at))||
     !Array.isArray(record.notes)||record.notes.some(note=>typeof note!=='string')||!Array.isArray(record.filesystems)||
     record.filesystems.some(row=>!row||typeof row.device!=='string'||typeof row.mount!=='string'||!isAbsolute(row.mount)||
       row.complete!==undefined&&typeof row.complete!=='boolean'||
       !Array.isArray(row.holders)||row.holders.length>TOP_HOLDERS||row.holders.some(holder=>!holder||typeof holder.path!=='string'||
         !isAbsolute(holder.path)||!Number.isSafeInteger(holder.bytes)||holder.bytes<0)))throw Error(`invalid disk census: ${file}`);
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
    const record=measureDiskCensus(paths,capacity.filesystems(),capacity.host,{deadline});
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
