// Disk admission is free space, measured by statfs on the filesystem a job
// writes, against that filesystem's floor. Nothing is promised, claimed or
// forecast: a job is admitted while free is at or above the floor (one row per
// filesystem, disk-floors.ts). Below it, reclamation runs toward the
// filesystem's high watermark, and the job waits, re-reading statfs, until free
// is back above the floor; it reclaims again at most every RECLAIM_AGAIN_MS. A write that still
// meets a full disk fails with ENOSPC, and its owner retries it as
// infrastructure (`diskFull`), never as a verdict. A waiting owner inside a
// started job pauses that job's memory forecast while it waits, and resumes it
// through the machine's line once the disk admits (live-admission.ts's
// `diskPauseHook`); it then reads the disk again.
import {existsSync,mkdirSync,readFileSync} from 'node:fs';
import {randomUUID} from 'node:crypto';
import {homedir} from 'node:os';
import {dirname,isAbsolute,join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {setTimeout as pause} from 'node:timers/promises';
import {type Git} from '../landing/git.ts';
import {TreeOwned,processCgroup} from '../landing/tree-users.ts';
import {processIdentity,LockWaitError} from '../landing/lock.ts';
import {TreePin} from '../landing/tree-pin.ts';
import {GateResource} from './gate-resource.ts';
import {DiskTransactions,DiskState,DiskIntentBusy,overlaps,type DiskIntent,type DiskTransaction} from './disk-transaction.ts';
import {FIXTURE_ENVIRONMENT} from './cache-capabilities.ts';
import {diskDevice,hostObservations,type DiskSpace,type HostObservations} from './host-observations.ts';
import {assertStateVersion,assertWritableState} from './state-version.ts';
import {durableRecord} from './durable-record.ts';
import {describeReclamation,diskTrash,poolReclaimTargets,reclaimDisk,observedReclaimOwnership,type ReclaimOptions,type ReclaimReport,type ReclaimTarget,type ReclaimOwnership,type TrashEntry} from './disk-reclamation.ts';
import {declaredTargets,readKeep} from '../full-check/keep.ts';
import {DISK_FLOORS,diskFloor,type DiskFloor} from './disk-floors.ts';
import {diskPauseHook} from './live-admission.ts';
import {poolAt,treeName,POOL_HOME,type PoolFolders} from './pool-folders.ts';

export const DISK_CAPACITY='NTS_DISK_CAPACITY';
const GiB=2**30;

export {DISK_FLOORS,diskFloor,type DiskFloor} from './disk-floors.ts';

/** One statfs reading of the filesystem holding `path`, against its floor.
 * `mount` is the mount actually used; `anchor` is the floor row's stable
 * mount (DISK_FLOORS), which names the filesystem across boots. */
export type DiskReading=DiskFilesystem&{path:string;admitted:boolean;anchor:string};
export type DiskFilesystem=DiskFloor&{device:string;freeBytes:number};

/** A request that waits for disk: its owner by birth identity and cgroup,
 * what it is, since when, and the reading it last saw. A record whose owner
 * is gone has expired. Admission reserves no bytes, so the version-1
 * `holders` field stays empty. Older owners omitted the mount and device,
 * and the floor's anchor; the device (st_dev) holds only within one boot. */
export type TemporaryDiskWait={id:string;pid:number;identity:string;cgroup:string;path:string;bytes:number;what:string;since:string;
  freeBytes:number;floorBytes:number;holders:never[];mount?:string;device?:string;anchor?:string};
type DiskWaitReading=Pick<TemporaryDiskWait,'freeBytes'|'floorBytes'|'mount'|'device'|'anchor'>;
type TemporaryDiskWaits={version:1;waits:TemporaryDiskWait[]};
/** The live record of one waiting request; `end` removes it, once. */
export type DiskWaitRecord={readonly id:string;update(reading:DiskReading):void;end():void};
/** An admitted temporary: its owner and request. It holds no bytes. */
export type TemporaryDiskLease=Readonly<{id:string;pid:number;identity:string;path:string;bytes:number}>&{release():void};
export type PoolCapacitySource=PoolFolders&{git:Git};
export type DiskUpkeep=Pick<ReclaimReport,'removed'|'kept'>;
type DiskMaintenance=NonNullable<ReclaimOptions['maintenance']>;
type ProtectedDiskRoot={root:string;target:string};
/** A paced reading (DiskCapacity.paced), and the reclamation it ran, if any. */
export type PacedDisk={read():{reading:DiskReading;reclamation:ReclaimReport|null}};
/** How a waiting admission reports and paces itself, and whether it reclaims
 * while it waits (it does, unless its owner says `reclaims: false`). */
export type DiskWaitOptions={report?:(line:string)=>void;everyMs?:number;signal?:AbortSignal;reclaims?:boolean};

const gib=(bytes:number)=>(bytes/GiB).toFixed(1)+' GiB';
/** A waiting request in words. */
export function describeDiskWait(wait:Pick<TemporaryDiskWait,'what'|'freeBytes'|'floorBytes'>):string{
  return `${wait.what} waits for disk: ${gib(wait.freeBytes)} free, below the ${gib(wait.floorBytes)} floor`;
}

/** ENOSPC's one classifier, beside the instrument it publishes. */
export {diskFull,DiskFullError} from '../differential/command-entry/instrument.ts';

function poolSource(env:NodeJS.ProcessEnv):PoolCapacitySource|null {
  const packet=env[DISK_CAPACITY];
  if(packet!==undefined){
    const row=JSON.parse(readFileSync(packet,'utf8')) as {version:number;pool: {dir:string;root:string}|null};
    assertStateVersion(row,1,packet);
    if(row.version!==1||!('pool' in row))throw Error('invalid disk capacity capability: '+packet);
    return row.pool===null?null:{...poolAt(row.pool.dir),git:{root:row.pool.root,env}};
  }
  if(env[FIXTURE_ENVIRONMENT]!==undefined)throw Error('fixture has no '+DISK_CAPACITY+' capability');
  return {...poolAt(POOL_HOME),git:{root:fileURLToPath(new URL('../..',import.meta.url)),env}};
}

/** How often a waiting admission reclaims again: what reclamation may take
 * changes only as trees are given back or go idle. */
export const RECLAIM_AGAIN_MS=300_000;
const sleep=(ms:number)=>Atomics.wait(new Int32Array(new SharedArrayBuffer(4)),0,0,ms);

export class DiskCapacity {
  readonly host:HostObservations;readonly env:NodeJS.ProcessEnv;readonly pool:PoolCapacitySource|null;readonly waitStateFile:string;readonly floors:readonly DiskFloor[];
  private readonly reclamation:{services:readonly ReclaimTarget[];ownership:ReclaimOwnership};
  private readonly lockWaitMs:number;
  readonly transactions:DiskTransactions;
  readonly state:DiskState;
  private poolOperationActive=false;
  private readonly poolIntents=new Map<string,DiskIntent>();
  constructor(options:{env?:NodeJS.ProcessEnv;host?:HostObservations;pool?:PoolCapacitySource|null;floors?:readonly DiskFloor[];
    reclamation?:{services:readonly ReclaimTarget[];ownership:ReclaimOwnership};lockWaitMs?:number;observeTransaction?:(row:DiskTransaction)=>void;transactionOwner?:ConstructorParameters<typeof DiskTransactions>[3]}={}){
    const env=options.env??process.env;
    this.lockWaitMs=options.lockWaitMs??30_000;this.floors=options.floors??DISK_FLOORS;
    if(env[FIXTURE_ENVIRONMENT]!==undefined&&env[DISK_CAPACITY]===undefined)throw Error('fixture has no '+DISK_CAPACITY+' capability');
    this.host=options.host??hostObservations(env);this.env=env;
    this.pool=options.pool===undefined?poolSource(env):options.pool;
    const home=this.pool?this.pool.dir:env[DISK_CAPACITY]?dirname(env[DISK_CAPACITY]):POOL_HOME;
    this.waitStateFile=this.pool?join(this.pool.dir,'.disk-waits.json'):env[DISK_CAPACITY]?env[DISK_CAPACITY]+'.waits.json':join(home,'.disk-waits.json');
    // A private/fixture pool cannot discover the account's service trees.
    const services=this.pool?.dir===POOL_HOME&&env[FIXTURE_ENVIRONMENT]===undefined
      ? declaredTargets(join(homedir(),'.cache'),Object.fromEntries(Object.entries(readKeep()).filter(([,rule])=>rule.kind!=='pool')))
        .map(row=>({...row,service:true})):[];
    // Ownership is read from this capacity's host: a supplied host's unit view
    // and processes, never the account's manager behind a fixture's back.
    this.reclamation=options.reclamation??{services,ownership:observedReclaimOwnership(this.host)};
    this.transactions=new DiskTransactions(join(this.pool?.dir??home,this.pool?'.lock':'.disk-lock'),this.host,options.observeTransaction,options.transactionOwner);
    this.state=new DiskState(this.transactions);
  }
  /** One statfs reading of the filesystem that holds `path`. */
  reading(path:string):DiskReading{
    path=resolve(path);
    const disk=this.observeDisk(path);
    const floor=diskFloor(disk,this.floors);
    return {...floor,path,anchor:floor.mount,mount:disk.mount,device:diskDevice(disk),freeBytes:disk.freeBytes,admitted:disk.freeBytes>=floor.floorBytes};
  }
  private observeDisk(path:string):DiskSpace{
    const disk=this.host.disk(resolve(path));
    if(!Number.isSafeInteger(disk.freeBytes)||disk.freeBytes<0)throw Error('disk free bytes were not measured: '+path);
    return disk;
  }
  trash():TrashEntry[]{
    return this.pool?diskTrash(this.pool,this.host.wallNow(),[...poolReclaimTargets(this.pool),...this.reclamation.services]):[];
  }
  /** One owner's paced readings of the filesystem holding `path`: each read
   * is statfs alone, except that a reading below the floor reclaims (then
   * reads again) on its first refusal and at most every RECLAIM_AGAIN_MS
   * after. Reclamation measures candidates (`du`) and takes the pool lock, so
   * a waiter that re-reads often must never reclaim on every reading. Without
   * `reclaims`, it only reads. */
  paced(path:string,reclaims=true):PacedDisk{
    let reclaimedAt:number|undefined;
    return {read:()=>{
      const reading=this.reading(path);
      if(reading.admitted||!reclaims||reclaimedAt!==undefined&&this.host.now()-reclaimedAt<RECLAIM_AGAIN_MS)return {reading,reclamation:null};
      reclaimedAt=this.host.now();
      const reclamation=this.reclaim(path);
      return {reading:this.reading(path),reclamation};
    }};
  }
  /** One wait's record over `disk`'s readings: an owner that waits again keeps its paced reader, and so its reclamation's pace. */
  private waiting(path:string,what:string,report:(line:string)=>void,disk:PacedDisk=this.paced(path)){
    let wait:DiskWaitRecord|undefined;const began=this.host.now(),since=new Date(this.host.wallNow()).toISOString();
    return {since,
      next:():boolean=>{
        const {reading,reclamation}=disk.read();
        if(reading.admitted){if(wait)report(`disk: ${what} admitted after ${Math.round((this.host.now()-began)/1000)} s`);return true;}
        // The first refusal names what reclamation could not take, and why.
        if(!wait){wait=this.beginWait(what,path,0,reading,since);report('disk: '+describeDiskWait({what,...reading})+describeReclamation(reclamation));}
        else wait.update(reading);
        return false;
      },
      end:()=>wait?.end(),
    };
  }
  /** The waiting admission for an owner that cannot yield (a build command):
   * blocks this process between readings, with its wait recorded. It pauses
   * no job: it could not resume one through the line. */
  admitSync(path:string,what:string,{report=line=>process.stderr.write(line+'\n'),everyMs=5000}:Omit<DiskWaitOptions,'signal'|'reclaims'>={}):void{
    const wait=this.waiting(path,what,report);
    try{while(!wait.next())sleep(everyMs);}finally{wait.end();}
  }
  /** The waiting admission for an asynchronous owner. While it waits, the
   * started job it runs in holds back its growth (`diskPauseHook`); once the
   * disk admits, that job resumes through its line, and the disk is read
   * again, since nothing held it while the job waited for memory. */
  async admit(path:string,what:string,{report=line=>process.stderr.write(line+'\n'),everyMs=5000,signal,reclaims=true}:DiskWaitOptions={}):Promise<void>{
    signal?.throwIfAborted();
    const held=diskPauseHook(this.env,this.host,report,{everyMs}),disk=this.paced(path,reclaims);
    try{
      for(;;){
        const wait=this.waiting(path,what,report,disk);
        try{while(!wait.next()){await held?.refused({what,since:wait.since},signal);await pause(everyMs,undefined,{signal});}}finally{wait.end();}
        if(!await held?.admitted(signal))return;
      }
    }finally{await held?.end();}
  }
  /** The waiting admission for a job that writes several folders: one wait for
   * each filesystem they are on, in the folders' order. A filesystem with no
   * floor of its own (/tmp) is not waited for. */
  async admitFolders(paths:readonly string[],what:string,options:DiskWaitOptions={}):Promise<void>{
    const waited=new Set<string>(),floored=new Set(this.filesystems().map(row=>row.device));
    for(const path of paths){
      const device=diskDevice(this.observeDisk(path));
      if(waited.has(device)||!floored.has(device))continue;
      waited.add(device);
      await this.admit(path,what,options);
    }
  }
  private fence(root:string):DiskIntent|undefined{return this.state.liveIntents().find(intent=>![...this.poolIntents.values()].some(own=>own.id===intent.id)&&overlaps(intent.root,root));}
  /** Pool work has a nonwaiting owner; only a selected tree gets an intent. A
   * caller that can wait says so in `again`: asked while another operation has
   * the pool, true tries once more. */
  poolOperation<T>(body:()=>T,busy:()=>never,again:()=>boolean=()=>false):T{
    if(!this.pool)throw Error('pool operation has no pool');
    mkdirSync(this.pool.dir,{recursive:true});
    const lock=join(this.pool.dir,'.operations.lock');let owner=GateResource.tryAcquire(lock);
    while(!owner&&again())owner=GateResource.tryAcquire(lock);
    if(!owner)return busy();
    try{
      this.poolOperationActive=true;
      try{return body();}
      catch(error){if(error instanceof DiskIntentBusy)return busy();throw error;}
      finally{this.poolOperationActive=false;}
    }finally{owner.close();}
  }
  /** Fence one selected pool tree against reclamation for the body's length. */
  poolTarget<T>(tree:string,body:()=>T):T{
    if(!this.poolOperationActive)throw Error('pool target has no operation owner');
    tree=resolve(tree);
    if(!this.pool||treeName(this.pool,tree)===null)throw Error('pool operation target is not a selected slot: '+tree);
    if(this.poolIntents.has(tree))return body();
    const intent=this.state.begin(tree,'pool-operation',this.lockWaitMs);
    this.poolIntents.set(tree,intent);
    try{return body();}
    finally{try{this.state.end(intent,this.lockWaitMs);}finally{this.poolIntents.delete(tree);}}
  }
  /** Whether another owner's intent fences `path` now (a reclamation removing it). */
  fencedBy(path:string):DiskIntent|undefined{return this.fence(resolve(path));}
  /** Caller holds a pool-operation intent. No live pin, unit or process
   * (ledger owners and waiters included) may use a tree reclaimed or reset. */
  assertWorkerAbsent(tree:string,ownPin?:TreePin):void{
    const pins=TreePin.users(tree,ownPin);if(pins.length)throw new TreeOwned('live tree pin '+pins[0]!.where+' owns '+tree);
    this.reclamation.ownership(tree,join(tree,'target'),ownPin);
  }
  /** The live waiting requests. The file is published whole, so a reader
   * needs no lock; a record whose owner is proven gone has expired, and an
   * owner that cannot be observed is a host fault (processIdentity). */
  diskWaits():TemporaryDiskWait[]{
    if(!existsSync(this.waitStateFile))return [];
    const row=JSON.parse(readFileSync(this.waitStateFile,'utf8')) as TemporaryDiskWaits;
    assertStateVersion(row,1,this.waitStateFile);
    if(row.version!==1||!Array.isArray(row.waits))throw Error('invalid temporary disk waits: '+this.waitStateFile);
    const bytes=(value:unknown)=>Number.isSafeInteger(value)&&(value as number)>=0;
    for(const wait of row.waits){
      if(!wait||typeof wait.id!=='string'||!wait.id||!Number.isSafeInteger(wait.pid)||wait.pid<=0||typeof wait.identity!=='string'||!wait.identity
        ||typeof wait.cgroup!=='string'||!wait.cgroup.startsWith('/')||typeof wait.path!=='string'||resolve(wait.path)!==wait.path||!bytes(wait.bytes)
        ||typeof wait.what!=='string'||!wait.what||!Number.isFinite(Date.parse(wait.since))||!bytes(wait.freeBytes)||!bytes(wait.floorBytes)||!Array.isArray(wait.holders)
        ||wait.mount!==undefined&&(typeof wait.mount!=='string'||!isAbsolute(wait.mount))
        ||wait.device!==undefined&&(typeof wait.device!=='string'||!wait.device)
        ||wait.anchor!==undefined&&(typeof wait.anchor!=='string'||!isAbsolute(wait.anchor)))
        throw Error('invalid temporary disk wait: '+this.waitStateFile);
    }
    return row.waits.filter(wait=>wait.identity===processIdentity(wait.pid));
  }
  /** Records that this process's request at `path` waits, as `reading` saw
   * it. Writes share the capacity lock, so concurrent waiters never lose each
   * other's records. */
  beginWait(what:string,path:string,bytes:number,reading:DiskWaitReading,since:string):DiskWaitRecord{
    const pid=process.pid,identity=processIdentity(pid),id=randomUUID();
    if(!identity)throw Error('disk waiter has no process birth identity');
    const cgroup=processCgroup(pid).split('\n').find(line=>line.startsWith('0::'))?.slice(3);
    if(!cgroup)throw Error('disk waiter has no unified cgroup');
    const of=({freeBytes,floorBytes,mount,device,anchor}:DiskWaitReading):TemporaryDiskWait=>({id,pid,identity,cgroup,path:resolve(path),bytes,what,since,freeBytes,floorBytes,mount,device,anchor,holders:[]});
    // Expired records are dropped with every write.
    const store=(next:TemporaryDiskWait|null)=>{
      const waits=this.diskWaits().filter(wait=>wait.id!==id);
      mkdirSync(dirname(this.waitStateFile),{recursive:true});
      assertWritableState(this.waitStateFile,1);durableRecord(this.waitStateFile,{version:1,waits:next?[...waits,next]:waits});
    };
    this.transactions.run('disk-wait-publish',path,()=>store(of(reading)),this.lockWaitMs);
    let ended=false;
    return {id,
      update:seen=>{if(!ended)this.transactions.run('disk-wait-publish',path,()=>store(of(seen)),this.lockWaitMs);},
      end:()=>{if(ended)return;ended=true;
        // A finished wait must not fail its owner because cleanup met a busy
        // lock: the record expires with its owner's birth.
        try{this.transactions.run('disk-wait-end',path,()=>store(null),this.lockWaitMs,{completeOnClockFailure:true});}catch(error){
          if(!(error instanceof LockWaitError))throw error;
          console.error('disk wait record removal deferred until owner exit: '+error.message);
        }}};
  }
  /** Reclaim toward the high watermark of the filesystem holding `path`. */
  reclaim(path:string,protect:readonly ProtectedDiskRoot[]=[]):ReclaimReport|null {
    return this.pool?this.reclaimOn(this.pool,path,this.observeDisk(path),protect):null;
  }
  private configuredDisks():{path:string;disk:DiskSpace;floor:DiskFloor}[]{
    const devices=new Set<string>();
    const volumes:{path:string;disk:DiskSpace;floor:DiskFloor}[]=[];
    for(const {mount:path} of this.floors){
      const disk=this.observeDisk(path),device=diskDevice(disk);
      // A configured mount may be absent before cutover. Its ancestor's
      // statfs belongs to that ancestor, even if the directory exists.
      if(devices.has(device)||!(disk.mountIdentity?.aliases??[disk.mount]).includes(path))continue;
      devices.add(device);
      volumes.push({path,disk,floor:diskFloor(disk,this.floors)});
    }
    return volumes;
  }
  /** One reading per configured, mounted filesystem. Bind aliases share a row. */
  filesystems():DiskFilesystem[]{
    return this.configuredDisks().map(({disk,floor})=>({...floor,device:diskDevice(disk),freeBytes:disk.freeBytes}));
  }
  /** Age-based upkeep and pressure reclamation each use the device's own readings. */
  upkeep(maintenance:DiskMaintenance):DiskUpkeep {
    const result:DiskUpkeep={removed:[],kept:[]};
    if(!this.pool)return result;
    for(const {path,disk} of this.configuredDisks()){
      const report=this.reclaimOn(this.pool,path,disk,[],maintenance);
      result.removed.push(...report.removed);
      result.kept.push(...report.kept);
    }
    return result;
  }
  private reclaimOn(pool:PoolCapacitySource,path:string,disk:DiskSpace,protect:readonly ProtectedDiskRoot[],maintenance?:DiskMaintenance):ReclaimReport {
    const floor=diskFloor(disk,this.floors);
    return reclaimDisk({pool,host:this.host,disk,watermarks:floor,...this.reclamation,maintenance,
      // Trash discovery/finalization observes or retires owner metadata. It
      // must not invalidate a preparation merely by inspecting that owner's
      // trash; reclamation advances the generation at its actual detach.
      locked:(body,operation='reclaim-metadata',root=pool.dir)=>this.transactions.run(operation,root,body,this.lockWaitMs),state:this.state,
      freeBytes:()=>{
        const current=this.observeDisk(path);
        if(diskDevice(current)!==diskDevice(disk))throw Error('disk reclamation device changed for '+path);
        return current.freeBytes;
      },protectedRoots:()=>protect});
  }
}

/** A temporary's admission as a lease: its owner and request, holding nothing. */
export function temporaryLease(path:string,bytes:number):TemporaryDiskLease{
  const pid=process.pid,identity=processIdentity(pid);
  if(!identity)throw Error('temporary disk owner has no process birth identity');
  return Object.freeze({id:randomUUID(),pid,identity,path:resolve(path),bytes,release(){}});
}
