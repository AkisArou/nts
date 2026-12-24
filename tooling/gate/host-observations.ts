// Resource observations are a capability of a run. Tests provide a complete
// owned view, including observations made by dependencies and child processes.
import {closeSync,existsSync,openSync,readFileSync,readSync,readdirSync,realpathSync,statSync,statfsSync,writeSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {durableRecord} from './durable-record.ts';
import {monitorEventLoopDelay} from 'node:perf_hooks';
import {HostObservationError} from './host-observation-error.ts';
export {HostObservationError} from './host-observation-error.ts';
import {PRESSURE_RESOURCES,loopDelay,parsePressure,pressureReading,type PressureReading,type LoopDelay,type LoopDelayMeter} from './host-pressure.ts';
export type {PressureReading,LoopDelay,LoopDelayMeter} from './host-pressure.ts';
import {availableParallelism,cpus,loadavg} from 'node:os';
import {FIXTURE_ENVIRONMENT} from './cache-capabilities.ts';
import {infrastructureProbe,type InfrastructureProbe} from './infrastructure-probe.ts';
import {dirname,isAbsolute,join,resolve} from 'node:path';
import {observeTreeProcesses,type TreeProcessObservation,type TreeProcessOptions,type TreeProcessScope} from '../landing/tree-users.ts';
import {parseRunOwner,type RunOwner} from './scopes/run-owner.ts';

export const HOST_OBSERVATIONS = 'NTS_HOST_OBSERVATIONS';
export const HOST_OBSERVATION_ENVIRONMENT = [HOST_OBSERVATIONS,'NTS_MEMINFO','NTS_VMSTAT','NTS_MEMORY_LEDGER','NTS_GATE_COSTS_DIR','NTS_DISK_CAPACITY'] as const;
/** A cgroup counter's object has ended. Only an owner which already opened
 * that exact group may interpret this as retirement rather than failure. */
export class CgroupDeparted extends HostObservationError {
  readonly group:string;
  constructor(group:string,cause:unknown){super(`host observation cgroup has departed: ${group}`,{cause});this.group=group;}
}
/** A read can lose an acquired kernel object after its file was opened. */
export function isCgroupDeparture(error:unknown,group:string):boolean{
  if(error instanceof CgroupDeparted)return error.group===group;
  return ['ENOENT','ENODEV','ESRCH'].includes((error as NodeJS.ErrnoException)?.code??'');
}
/** Scope lifetime is a kernel fact. An unreadable scope may still hold work. */
export function scopeMayHold(group:string):boolean{
  try{return new CgroupObservations().populated(group);}
  catch(error){
    return !isCgroupDeparture(error,group)&&
      !(error instanceof HostObservationError&&isCgroupDeparture(error.cause,group));
  }
}
/** All live cgroup operations share this provenance and errno boundary.
 * A successful stat, a parent's listing, or a retained inode proves existence.
 * Merely asking for a path does not. */
export type CgroupFiles={inode(group:string):string;text(group:string,file:string):string;children(group:string):string[]};
/** A zero in cgroup.procs is a member without an available PID identity.
 * Keep its population without inventing a process to inspect or signal. */
export type CgroupPopulation={pids:number[];unnamed:number};
function namedMembers(group:string,population:CgroupPopulation):number[]{
  if(population.unnamed)throw new HostObservationError(`host observation cgroup ${group} complete PIDs unavailable: ${population.unnamed} unnamed member(s)`);
  return population.pids;
}
const liveCgroupFiles:CgroupFiles={
  inode:group=>String(statSync(`/sys/fs/cgroup${group}`,{bigint:true}).ino),
  text:(group,file)=>readFileSync(`/sys/fs/cgroup${group}/${file}`,'utf8'),
  children:group=>readdirSync(`/sys/fs/cgroup${group}`,{withFileTypes:true}).filter(entry=>entry.isDirectory()).map(entry=>entry.name).sort(),
};
export class CgroupObservations {
  #seen=new Set<string>();
  #files:CgroupFiles;
  constructor(files:CgroupFiles=liveCgroupFiles){this.#files=files;}
  observe<T>(group:string,operation:string,read:()=>T):T{
    checkedGroup(group);
    try{return read();}catch(error){
      if(error instanceof HostObservationError)throw error;
      if(this.#seen.has(group)&&isCgroupDeparture(error,group))throw new CgroupDeparted(group,error);
      throw new HostObservationError(`host observation cgroup ${group} ${operation} failed: ${String(error)}`,{cause:error});
    }
  }
  inode(group:string,retained?:string):string{
    if(retained!==undefined)this.#seen.add(group);
    const inode=this.observe(group,'stat',()=>this.#files.inode(group));
    this.#seen.add(group);
    if(retained!==undefined&&inode!==retained)throw new CgroupDeparted(group,Error('retained cgroup identity was replaced'));
    return inode;
  }
  text(group:string,file:string):string{return this.observe(group,file,()=>this.#files.text(group,file));}
  /** Physical directory or unit listings establish existence before a read. */
  listed(groups:readonly string[]):void{for(const group of groups)this.#seen.add(checkedGroup(group));}
  populated(group:string):boolean{
    this.inode(group);
    const value=/^populated ([01])$/m.exec(this.text(group,'cgroup.events'))?.[1];
    if(value===undefined)throw new HostObservationError(`host observation cgroup ${group} cgroup.events has no populated answer`);
    return value==='1';
  }
  children(group:string):string[]{
    this.inode(group);
    const children=this.observe(group,'children',()=>this.#files.children(group).map(name=>`${group==='/'?'':group}/${name}`));
    this.listed(children);
    return children;
  }
  charge(group:string,retained?:string):number{
    this.inode(group,retained);
    return this.observe(group,'resident charge',()=>parseCgroupCharge(this.text(group,'memory.current'),this.text(group,'memory.stat')));
  }
  peak(group:string,retained?:string):number{
    this.inode(group,retained);const text=this.text(group,'memory.peak').trim();
    if(!/^\d+$/.test(text))throw new HostObservationError(`host observation cgroup ${group} memory.peak is invalid`);
    return number(Number(text),'scopePeak.bytes');
  }
  population(group:string,retained?:string):CgroupPopulation{
    this.inode(group,retained);
    const pids=new Set<number>();let unnamed=0;
    for(const token of this.text(group,'cgroup.procs').trim().split(/\s+/).filter(Boolean)){
      const pid=Number(token);
      if(!/^\d+$/.test(token)||!Number.isSafeInteger(pid))throw new HostObservationError(`host observation cgroup ${group} cgroup.procs is invalid: ${JSON.stringify(token)}`);
      if(pid===0)unnamed++;else pids.add(pid);
    }
    for(const child of this.children(group)){
      try{const next=this.population(child);for(const pid of next.pids)pids.add(pid);unnamed+=next.unnamed;}
      catch(error){if(!(error instanceof CgroupDeparted)||error.group!==child)throw error;}
    }
    return {pids:[...pids],unnamed};
  }
  /** A PID-dependent operation requires a complete, named membership. */
  members(group:string,retained?:string):number[]{
    const inode=retained??this.inode(group);
    let population=this.population(group,inode);
    // The kernel can print 0 when a task loses its PID between selection and
    // formatting. Two fresh reads give that transient row a chance to clear
    // even if the first recheck races another exit. Keep the sample bounded
    // and fail by name if all three listings still contain an unnamed member.
    for(let recheck=0;population.unnamed&&recheck<2;recheck++){
      population=this.population(group,inode);
      this.inode(group,inode);
    }
    return namedMembers(group,population);
  }
}
/** Physical run-root identity for read-only tree attribution, never resource policy. */
export const cgroupOwnershipIdentity=(group:string):{device:string;inode:string}=>new CgroupObservations().observe(group,'ownership identity',()=>{
  const value=statSync(`/sys/fs/cgroup${group}`,{bigint:true});return {device:String(value.dev),inode:String(value.ino)};
});
/** Where the caller's systemd user manager lives: the `init.scope` of the
 * `user@<uid>.service` its own cgroup is under, or, for a caller outside one
 * (a system unit, a login session scope), that uid's canonical manager unit. */
export function userManagerScope(ownCgroup:string,uid:number):string{
  const under=/^(.*\/user@\d+\.service)(?:\/|$)/.exec(checkedGroup(ownCgroup))?.[1];
  return (under??`/user.slice/user-${uid}.slice/user@${uid}.service`)+'/init.scope';
}
/** The signal owner's safety observation: the user manager's PIDs, live even
 * in a resource fixture. A missing manager scope is an error, never "none". */
export const userManagerPids=():{scope:string;pids:number[]}=>{
  const scope=userManagerScope(liveOwnCgroup(),process.getuid!());
  return {scope,pids:new CgroupObservations().members(scope)};
};
/** The count supplies a ControlGroup from a physical systemd unit listing.
 * This is safety observation, like acquisition, even in a resource fixture. */
export function listedCgroupPopulated(group:string,observations=new CgroupObservations()):boolean{
  observations.listed([group]);
  return sampleCgroup(group,()=>observations.populated(group),false);
}
export type RetainedCgroup={path:string;inode:string};
export type MemberDeclaration={version:1;group:string;members:number[]};
/** Immutable fixture actor records have one writer/reader schema. */
export function parseMemberDeclaration(value:unknown,name='resident.members declaration'):MemberDeclaration{
  const row=value as MemberDeclaration;
  if(!row||typeof row!=='object'||row.version!==1||Object.keys(row).sort().join(',')!=='group,members,version'
    ||typeof row.group!=='string'||!Array.isArray(row.members)||row.members.some(pid=>!Number.isSafeInteger(pid)||pid<=0))throw new HostObservationError(`host observation ${name} is invalid`);
  checkedGroup(row.group);return row;
}
export function sampleCgroup<T>(group:string,read:()=>T,departed:T):T{
  try{return read();}catch(error){if(error instanceof CgroupDeparted&&error.group===group)return departed;throw error;}
}
export type MachineMemory = {availableBytes:number;totalBytes:number};
/** A statfs reading on a mount. The mount ID distinguishes bind aliases of
 * the same device, which share free space but cannot be joined by rename. */
export type DiskMount = {id:string;device:string;aliases:readonly string[];descendants:readonly string[]};
export type DiskSpace = {freeBytes:number;freeInodes:number;mount:string;mountIdentity?:DiskMount};
/** A fixed single-disk fixture identifies its device by its declared mount. */
export const diskDevice=(disk:DiskSpace):string=>disk.mountIdentity?.device??disk.mount;
type FixtureDiskSpace = Omit<DiskSpace,'mount'>&{mount?:string};
export type CgroupCpu = {usageUsec:number;userUsec:number;systemUsec:number};
export type OwnCpu = {userUsec:number;systemUsec:number};
/** One sample of a cgroup's CPU: its cpu.stat and cpu.pressure, and the
 * moment (`now`'s clock) they describe. A rate over two samples needs the
 * counters and the moment of each from one observation: live, the clock is
 * read just after both counters; a fixture gives all three from one read of
 * its file, so a fixture that moves its clock and counters together is never
 * seen half moved. */
export type CgroupCpuSample = {atMs:number;cpu:CgroupCpu;pressure:PressureReading};
export type ScopeMemoryPeak = {readonly resettable:boolean;reset():void;read():number;close():void};
/** `controlGroup` is the unit's cgroup as the user manager reports it; a
 * fixed unit without one has no cgroup, as an inactive unit has none live. */
export type UnitOwnershipReading={unit:string;workingDirectory:string;rootDirectory:string;controlGroup?:string;
  commands:{property:'ExecStartPre'|'ExecStart'|'ExecStartPost';path:string;args:string[]}[]};
export type ProcessUsersOptions={ownPin?:TreeProcessOptions['ownPin'];includeSelf?:boolean};
const observer=(options:ProcessUsersOptions={}):TreeProcessOptions=>({...(options.includeSelf?{}:{self:process.pid}),...(options.ownPin?{ownPin:options.ownPin}:{})});
export type UnitOwnershipObservation={kind:'fixed';units:UnitOwnershipReading[]}|{kind:'live'};

export type HostObservationFixture = {
  version:1;
  memberDeclarations?:{directory:string;scopeReceipts:string[]};
  memory:{file:string};
  paging:{file:string};
  disk:FixtureDiskSpace;
  allocated:{kind:'fixed';defaultBytes:number;paths?:Record<string,number>}|{kind:'live'};
  cpu:{kind:'fixed';default:CgroupCpu;cgroups?:Record<string,CgroupCpu>}|{kind:'live'};
  selfCpu:{kind:'fixed';value:OwnCpu}|{kind:'live'};
  resident:{kind:'fixed';defaultBytes:number;processes?:Record<string,number>;cgroups?:Record<string,number>;members?:Record<string,number[]|CgroupPopulation>;files?:Record<string,Record<string,string>>;
    /** A cgroup file's text for every cgroup `files` does not name: a fixture whose cgroups are made at run time (admit.ts's job slice). */
    defaultFiles?:Record<string,string>}|{kind:'live'};
  scopePeak:{kind:'fixed';bytes:number;resettable:boolean}|{kind:'live'};
  width:{logical:number;available:number};
  load:[number,number,number];
  clock:{kind:'live'}|{kind:'fixed';now:number}|{kind:'file';file:string};
  wallClock:{kind:'live'}|{kind:'fixed';now:number};
  /** `live`: the own cgroup and each cgroup's pressure are read from the kernel,
   * while the machine's pressure is always the fixture's own reading: no
   * fixture's decision reads the host's PSI (#1144). */
  pressure:{kind:'live';machine:PressureReading}|{kind:'fixed';ownGroup:string;machine:PressureReading;default:PressureReading;cgroups?:Record<string,PressureReading>};
  loopDelay:{kind:'live'}|{kind:'fixed';value:LoopDelay};
  processUsers:{kind:'proc';root:string}|{kind:'live';pids:number[]};
  unitUsers:UnitOwnershipObservation;
  /** Each cgroup's memory.low, a machine fact the landing service writes on
   * the rank slices: always the fixture's own, whatever its resident kind, so
   * no fixture's line keeps the host's landing protection (#1357). Absent, the
   * observation fails by name. */
  protection?:{default:number;cgroups?:Record<string,number>};
  landingChargeBytes?:number|null;
  /** The host CPU's model name. Absent, the observation fails by name. */
  cpuModel?:string;
};

export interface HostObservations {
  memory():MachineMemory;
  swap():{totalBytes:number;freeBytes:number};
  load():[number,number,number];
  paging():{inputPages:number;outputPages:number};
  disk(path:string):DiskSpace;
  allocatedBytes(path:string):number;
  /** Device-local daily sizing with the census's remaining budget. */
  censusAllocatedBytes(path:string,budgetMs:number):number;
  processCharge(pid:number):number;
  /** Physical acquisition is a safety observation, also in a fixed fixture.
   * Its capability records that exact scope for subsequent samplers. */
  acquireCgroup(path:string):RetainedCgroup;
  cgroupCharge(path:string,inode?:string):number;
  cgroupPopulation(path:string,inode?:string):CgroupPopulation;
  /** Complete PID projection; an unnamed member makes this unavailable. */
  cgroupMembers(path:string,inode?:string):number[];
  cgroupText(path:string,file:string):string;
  cgroupMemoryPeak(path:string,inode?:string):number;
  /** A cgroup's memory.low, in bytes (`max` as the largest safe integer). */
  cgroupMemoryLow(path:string):number;
  /** The landing slice's unreclaimed bytes, or null without a populated slice. */
  landingCharge(path:string):number|null;
  /** The child cgroups directly beneath `path`, as absolute cgroup paths.
   * A fixture's cgroups are the keys of its fixed `resident.cgroups`. */
  cgroupChildren(path:string):string[];
  cgroupCpu(path:string):CgroupCpu;
  ownCpu():OwnCpu;
  ownScopeMemoryPeak():ScopeMemoryPeak;
  scopeMemoryPeak(group:string):ScopeMemoryPeak;
  machineWidth():number;
  /** The host CPU's model name, which decides the code a JIT generates. */
  cpuModel():string;
  availableWidth():number;
  now():number;
  wallNow():number;
  ownCgroup():string;
  machinePressure():PressureReading;
  cgroupPressure(group:string):PressureReading;
  cgroupCpuSample(group:string,inode?:string):CgroupCpuSample;
  loopDelay():LoopDelayMeter;
  /** Same-UID processes holding `roots`. The observing process is left out
   * unless `includeSelf`; `ownPin`'s own pin process holds nothing. */
  processUsers(roots:readonly string[],scope?:TreeProcessScope,options?:ProcessUsersOptions):TreeProcessObservation;
  /** The consumer applies its ownership guard to this explicit unit view. */
  unitUsers():UnitOwnershipObservation;
}

function checkedGroup(group:string):string{
  if(typeof group!=='string'||!group.startsWith('/')||group.split('/').includes('..')||group.includes('\n')||group.includes('\0'))throw new HostObservationError('host observation pressure cgroup path is invalid');
  return group;
}
function liveOwnCgroup():string{
  const match=/^0::(\/.*)$/m.exec(textFile('/proc/self/cgroup','pressure.ownCgroup'));
  if(!match)throw new HostObservationError('host observation pressure.ownCgroup is missing');
  return checkedGroup(match[1]!);
}
function livePressure(cgroups:CgroupObservations,group?:string,inode?:string):PressureReading{
  const root=group===undefined?'/proc/pressure':`/sys/fs/cgroup${checkedGroup(group)}`;
  const read=()=>{
    if(group!==undefined)cgroups.inode(group,inode);
    const identity=statSync(root,{bigint:true}),resources={} as PressureReading['resources'];
    for(const resource of PRESSURE_RESOURCES)resources[resource]=parsePressure(readFileSync(`${root}/${resource}${group===undefined?'':'.pressure'}`,'utf8'),`pressure.${root}.${resource}`);
    const after=statSync(root,{bigint:true});
    if(identity.dev!==after.dev||identity.ino!==after.ino)throw Error('scope identity changed during sampling');
    return {identity:`${root}:${identity.dev}:${identity.ino}`,resources};
  };
  if(group!==undefined)return cgroups.observe(group,'pressure',read);
  try{return read();}catch(error){throw new HostObservationError(`host observation pressure ${root} failed: ${String(error)}`,{cause:error});}
}
function liveLoopDelay():LoopDelayMeter{
  const histogram=monitorEventLoopDelay({resolution:20});histogram.enable();let closed=false;
  const opened=()=>{if(closed)throw new HostObservationError('host observation loopDelay meter is closed');};
  return {
    read:()=>{opened();return loopDelay({count:histogram.count,maxMs:histogram.count?histogram.max/1e6:null,p99Ms:histogram.count?histogram.percentile(99)/1e6:null});},
    reset:()=>{opened();histogram.reset();},
    close:()=>{if(!closed){closed=true;histogram.disable();}},
  };
}

function number(value:unknown,name:string):number {
  if(typeof value!=='number'||!Number.isFinite(value)||value<0)throw new HostObservationError(`host observation ${name} is missing or invalid`);
  return value;
}

function ownCpu(value:unknown):OwnCpu{
  if(typeof value!=='object'||value===null)throw new HostObservationError('host observation selfCpu.value is missing or invalid');
  const row=value as Record<string,unknown>;
  return {userUsec:number(row.userUsec,'selfCpu.value.userUsec'),systemUsec:number(row.systemUsec,'selfCpu.value.systemUsec')};
}
function liveOwnCpu():OwnCpu{const value=process.cpuUsage();return {userUsec:value.user,systemUsec:value.system};}
function textFile(value:unknown,name:string):string {
  if(typeof value!=='string'||!value)throw new HostObservationError(`host observation ${name} is missing or invalid`);
  try{return readFileSync(value,'utf8');}catch(error){throw new HostObservationError(`cannot read host observation ${name}: ${String(error)}`);}
}

function parseMemory(text:string):MachineMemory|null {
  const read=(name:string)=>new RegExp(`^${name}:\\s+(\\d+) kB$`,'m').exec(text)?.[1];
  const available=read('MemAvailable'),total=read('MemTotal');
  return available===undefined||total===undefined?null:{availableBytes:Number(available)*1024,totalBytes:Number(total)*1024};
}
function parseProcessCharge(text:string):number {
  const read=(name:string)=>Number(new RegExp(`^${name}:\\s+(\\d+) kB$`,'m').exec(text)?.[1]??0)*1024;
  return read('RssAnon')+read('RssShmem');
}
/** What memory.stat says a cgroup holds that reclaim cannot simply drop:
 * anonymous memory, kernel memory and shared memory (#1144's landing p90
 * basis, RUN_PEAK_BASIS in live-admission.ts). Page cache is left out. */
export function parseUnreclaimed(stat:string):number {
  const read=(name:string)=>{
    const value=new RegExp(`^${name} (\\d+)$`,'m').exec(stat)?.[1];
    if(value===undefined)throw new HostObservationError(`memory.stat has no ${name}`);
    return Number(value);
  };
  return read('anon')+read('kernel')+read('shmem');
}
/** A cgroup's memory.low or memory.min as the kernel writes it: bytes, or `max`. */
export function parseMemoryProtection(text:string):number {
  const value=text.trim();
  if(value==='max')return Number.MAX_SAFE_INTEGER;
  if(!/^\d+$/.test(value)||!Number.isSafeInteger(Number(value)))throw new HostObservationError(`memory protection is not a size: ${JSON.stringify(value)}`);
  return Number(value);
}
export function parseCgroupCharge(current:string,stat:string):number {
  const read=(name:string)=>{
    const value=new RegExp(`^${name} (\\d+)$`,'m').exec(stat)?.[1];
    if(value===undefined)throw new Error(`memory.stat has no ${name}`);
    return Number(value);
  };
  return Math.max(0,Number(current.trim())-read('active_file')-read('inactive_file')-read('slab_reclaimable'));
}
function cpuCounters(value:unknown,name:string):CgroupCpu {
  if(typeof value!=='object'||value===null)throw new HostObservationError(`host observation ${name} is missing or invalid`);
  const row=value as Record<string,unknown>;
  const counter=(key:string):number=>{const n=number(row[key],`${name}.${key}`);if(!Number.isSafeInteger(n))throw new HostObservationError(`host observation ${name}.${key} is not a whole microsecond counter`);return n;};
  return {usageUsec:counter('usageUsec'),userUsec:counter('userUsec'),systemUsec:counter('systemUsec')};
}
export function parseCgroupCpu(text:string):CgroupCpu {
  const counter=(name:string):number=>{
    const values=[...text.matchAll(new RegExp(`^${name} (\\d+)$`,'gm'))];
    if(values.length!==1)throw new HostObservationError(`host observation cpu.stat ${name} is missing or duplicated`);
    const value=Number(values[0]![1]);if(!Number.isSafeInteger(value))throw new HostObservationError(`host observation cpu.stat ${name} is invalid`);return value;
  };
  return {usageUsec:counter('usage_usec'),userUsec:counter('user_usec'),systemUsec:counter('system_usec')};
}
function liveCgroupCpu(path:string,cgroups:CgroupObservations,inode?:string):CgroupCpu { cgroups.inode(path,inode);return parseCgroupCpu(cgroups.text(path,'cpu.stat')); }

type MountEntry={id:string;device:string;path:string};
const atOrBelow=(path:string,base:string)=>path===base||path.startsWith(base==='/'?'/':base+'/');
function mountEntries(mountinfo:string):MountEntry[]{
  const entries:MountEntry[]=[];
  for(const line of mountinfo.split('\n')){
    const [id,,device,,field]=line.split(' ');if(!id||!device||!field)continue;
    const path=field.replace(/\\([0-7]{3})/g,(_,octal:string)=>String.fromCharCode(parseInt(octal,8)));
    entries.push({id,device,path});
  }
  return entries;
}
function containingMount(path:string,entries:readonly MountEntry[]):MountEntry|undefined{
  let best:MountEntry|undefined;
  for(const entry of entries)if(atOrBelow(path,entry.path)&&(!best||entry.path.length>=best.path.length))best=entry;
  return best;
}
/** Linux mountinfo reports the major and minor components of st_dev. */
function linuxDevice(dev:bigint):string{
  const major=((dev>>8n)&0xfffn)|((dev>>32n)&0xfffff000n);
  const minor=(dev&0xffn)|((dev>>12n)&0xffffff00n);
  return major+':'+minor;
}
export function diskMount(path:string,device:string,mountinfo:string):Pick<DiskSpace,'mount'|'mountIdentity'>{
  const entries=mountEntries(mountinfo),mount=containingMount(path,entries);
  if(!mount||mount.device!==device)throw new HostObservationError('host observation disk mount does not match st_dev for '+path);
  const visible=[...new Map(entries.map(entry=>[entry.path,entry])).values()];
  return {mount:mount.path,mountIdentity:{id:mount.id,device,
    aliases:visible.filter(entry=>entry.device===device).map(entry=>entry.path),
    descendants:visible.filter(entry=>entry.path!==path&&atOrBelow(entry.path,path)).map(entry=>entry.path)}};
}
function liveDisk(path:string):DiskSpace{
  let existing=resolve(path);
  for(;;){
    try{
      const physical=realpathSync(existing),device=linuxDevice(statSync(physical,{bigint:true}).dev);
      const value=statfsSync(physical);
      return {freeBytes:value.bavail*value.bsize,freeInodes:value.ffree,...diskMount(physical,device,readFileSync('/proc/self/mountinfo','utf8'))};
    }catch(error){
      if((error as NodeJS.ErrnoException).code!=='ENOENT'||existing==='/')throw error;
      existing=dirname(existing);
    }
  }
}

function liveAllocatedBytes(path:string,env:NodeJS.ProcessEnv):number {
  if(!existsSync(path))return 0;
  const result=infrastructureProbe({purpose:'measure allocated disk bytes for '+path,command:'du',args:['-sx','-B1','--',path],env});
  const value=/^(\d+)\s/.exec(result.stdout)?.[1];
  if(value===undefined)throw new HostObservationError('host observation allocatedBytes has no byte count: '+path);
  return number(Number(value),'allocatedBytes.'+path);
}

/** GNU du can finish a total after a listed child has gone. The census may
 * use that total. The C locale fixes the diagnostic and shell escaping keeps
 * path bytes from introducing diagnostic lines. */
export function observeCensusAllocatedBytes(path:string,budgetMs:number,env:NodeJS.ProcessEnv,probe:InfrastructureProbe=infrastructureProbe):number{
  const result=probe({purpose:'measure census allocated disk bytes for '+path,command:'du',args:['-sx','-B1','--null','--',path],
    env:{...env,LC_ALL:'C',QUOTING_STYLE:'shell-escape-always'},exits:'classify',bound:{milliseconds:budgetMs,label:'disk census allocation'}});
  const diagnostics=result.stderr.trimEnd();
  const gone=/^du: (?:cannot access|cannot read directory) .+: No such file or directory$/;
  if(!(result.status===0&&!diagnostics)&&!(result.status===1&&diagnostics&&diagnostics.split('\n').every(line=>gone.test(line))))
    throw new HostObservationError(`disk census du exited ${result.status} for ${path}${diagnostics?': '+diagnostics:''}`);
  const total=/^(\d+)\t/.exec(result.stdout);
  if(!total||result.stdout.slice(total[0].length)!==path+'\0')throw new HostObservationError('disk census du has no complete total for '+path);
  return number(Number(total[1]),'censusAllocatedBytes.'+path);
}

/** memory.peak resets belong to an open descriptor, not to a cgroup path.
 * Retain the descriptor for the whole case stream and discover reset support
 * before a caller can mistake a whole-scope peak for a per-case measurement. */
function liveScopeMemoryPeak(cgroups:CgroupObservations,requestedGroup?:string):ScopeMemoryPeak {
  let fd:number,group:string;
  try {
    const current=requestedGroup===undefined?readFileSync('/proc/self/cgroup','utf8').trim():'';
    group=requestedGroup??(current.startsWith('0::/')?current.slice(3):'');
    if(!group||group==='/'||group.split('/').includes('..')||group.includes('\n'))throw Error('own scope identity is invalid');
    cgroups.inode(group);
    fd=cgroups.observe(group,'scopePeak open',()=>openSync(`/sys/fs/cgroup${group}/memory.peak`,'r+'));
  } catch(error) {if(error instanceof CgroupDeparted)throw error;throw new HostObservationError(`host observation scopePeak cannot open own memory.peak: ${String(error)}`,{cause:error});}
  let resettable=false,closed=false;
  try{cgroups.observe(group,'scopePeak reset support',()=>writeSync(fd,'reset\n'));resettable=true;}catch(error){
    if(!(error instanceof HostObservationError)||!['EINVAL','EOPNOTSUPP'].includes((error.cause as NodeJS.ErrnoException|undefined)?.code??'')){closeSync(fd);throw error;}
  }
  const opened=()=>{if(closed)throw new HostObservationError('host observation scopePeak meter is closed');};
  return {resettable,
    reset:()=>{opened();if(!resettable)throw new HostObservationError('host observation scopePeak meter cannot reset');cgroups.observe(group,'scopePeak reset',()=>writeSync(fd,'reset\n'));},
    read:()=>{opened();const buffer=Buffer.alloc(32);let size:number;size=cgroups.observe(group,'scopePeak read',()=>readSync(fd,buffer,0,buffer.length,0));const text=buffer.toString('utf8',0,size).trim();if(!/^\d+$/.test(text))throw new HostObservationError('host observation scopePeak counter is invalid');return number(Number(text),'scopePeak.bytes');},
    close:()=>{if(!closed){closed=true;closeSync(fd);}},
  };
}
function memory(file:string):MachineMemory {
  const result=parseMemory(readFileSync(file,'utf8'));
  if(result===null)throw new Error(`${file} names no MemAvailable and MemTotal`);
  return result;
}
function swap(file:string){
  const contents=textFile(file,'memory.file');
  const read=(name:string)=>{const value=new RegExp(`^${name}:\\s+(\\d+) kB$`,'m').exec(contents)?.[1];if(value===undefined)throw new HostObservationError(`host observation memory has no ${name}`);return Number(value)*1024;};
  return {totalBytes:read('SwapTotal'),freeBytes:read('SwapFree')};
}
function paging(file:string){
  const contents=textFile(file,'paging.file');
  const read=(name:string)=>{
    const value=new RegExp(`^${name} (\\d+)$`,'m').exec(contents)?.[1];
    if(value===undefined)throw new HostObservationError(`host observation paging has no ${name}`);
    return Number(value);
  };
  return {inputPages:read('pswpin'),outputPages:read('pswpout')};
}

/** No fixture method falls back to a live observation. Reloading its owned
 * file lets the fixture move one resource without replacing its capability. */
export function hostObservations(env:NodeJS.ProcessEnv=process.env,readPacket=(path:string)=>readFileSync(path,'utf8'),cgroups=new CgroupObservations()):HostObservations {
  const file=env[HOST_OBSERVATIONS];
  if(file!==undefined){
    if(!file)throw new HostObservationError('host observation capability path is missing or invalid');
    const read=():HostObservationFixture=>{
      let value:HostObservationFixture;
      try{value=JSON.parse(readPacket(file)) as HostObservationFixture;}catch(error){throw new HostObservationError(`cannot read host observation capability ${file}: ${String(error)}`);}
      if(value?.version!==1)throw new HostObservationError('host observation fixture has no supported version');
      for(const [name,path] of [['memory.file',value.memory?.file],['paging.file',value.paging?.file]]) {
        if(typeof path!=='string'||!path)throw new HostObservationError(`host observation ${name} is missing or invalid`);
      }
      number(value.disk?.freeBytes,'disk.freeBytes');number(value.disk?.freeInodes,'disk.freeInodes');
      if(!Array.isArray(value.load)||value.load.length!==3)throw new HostObservationError('host observation load is missing or invalid');
      value.load.forEach((part,index)=>number(part,`load.${index}`));
      number(value.width?.logical,'width.logical');number(value.width?.available,'width.available');
      if(value.cpu?.kind==='fixed')cpuCounters(value.cpu.default,'cpu.default');
      else if(value.cpu?.kind!=='live')throw new HostObservationError('host observation cpu is missing or invalid');
      if(value.selfCpu?.kind==='fixed')ownCpu(value.selfCpu.value);
      else if(value.selfCpu?.kind!=='live')throw new HostObservationError('host observation selfCpu is missing or invalid');
      if(value.allocated?.kind==='fixed')number(value.allocated.defaultBytes,'allocated.defaultBytes');
      else if(value.allocated?.kind!=='live')throw new HostObservationError('host observation allocated is missing or invalid');
      if(value.resident?.kind==='fixed')number(value.resident.defaultBytes,'resident.defaultBytes');
      else if(value.resident?.kind!=='live')throw new HostObservationError('host observation resident is missing or invalid');
      if(value.scopePeak?.kind==='fixed'){
        number(value.scopePeak.bytes,'scopePeak.bytes');
        if(typeof value.scopePeak.resettable!=='boolean')throw new HostObservationError('host observation scopePeak.resettable is missing or invalid');
      } else if(value.scopePeak?.kind!=='live')throw new HostObservationError('host observation scopePeak is missing or invalid');
      if(value.clock?.kind==='fixed')number(value.clock.now,'clock.now');
      else if(value.clock?.kind==='file'){if(!value.clock.file)throw new HostObservationError('host observation clock.file is missing or invalid');}
      else if(value.clock?.kind!=='live')throw new HostObservationError('host observation clock is missing or invalid');
      if(value.wallClock?.kind==='fixed')number(value.wallClock.now,'wallClock.now');
      else if(value.wallClock?.kind!=='live')throw new HostObservationError('host observation wallClock is missing or invalid');
      if(value.pressure?.kind==='fixed'){
        checkedGroup(value.pressure.ownGroup);pressureReading(value.pressure.machine,'pressure.machine');pressureReading(value.pressure.default,'pressure.default');
      }else if(value.pressure?.kind==='live')pressureReading(value.pressure.machine,'pressure.machine');
      else throw new HostObservationError('host observation pressure is missing or invalid');
      if(value.loopDelay?.kind==='fixed')loopDelay(value.loopDelay.value);
      else if(value.loopDelay?.kind!=='live')throw new HostObservationError('host observation loopDelay is missing or invalid');
      if(value.processUsers?.kind==='proc'){
        if(typeof value.processUsers.root!=='string'||!isAbsolute(value.processUsers.root))throw new HostObservationError('host observation processUsers.root is missing or invalid');
      }else if(value.processUsers?.kind==='live'){
        if(!Array.isArray(value.processUsers.pids)||value.processUsers.pids.some(pid=>!Number.isSafeInteger(pid)||pid<=0)||new Set(value.processUsers.pids).size!==value.processUsers.pids.length)throw new HostObservationError('host observation processUsers.pids is missing or invalid');
      }else throw new HostObservationError('host observation processUsers is missing or invalid');
      if(value.unitUsers?.kind==='fixed'){
        if(!Array.isArray(value.unitUsers.units)||value.unitUsers.units.some(unit=>
          !unit||typeof unit!=='object'||typeof unit.unit!=='string'||!unit.unit||typeof unit.workingDirectory!=='string'||typeof unit.rootDirectory!=='string'||
          unit.controlGroup!==undefined&&(typeof unit.controlGroup!=='string'||!unit.controlGroup.startsWith('/'))||
          !Array.isArray(unit.commands)||unit.commands.some(command=>!command||typeof command!=='object'||
            !['ExecStartPre','ExecStart','ExecStartPost'].includes(command.property)||typeof command.path!=='string'||!command.path.startsWith('/')||
            !Array.isArray(command.args)||command.args.some(argument=>typeof argument!=='string'))))
          throw new HostObservationError('host observation unitUsers is missing or invalid');
      }else if(value.unitUsers?.kind!=='live')throw new HostObservationError('host observation unitUsers is missing or invalid');
      return value;
    };
    read();
    const cpuOf=(value:HostObservationFixture,path:string,inode?:string):CgroupCpu=>{
      const cpu=value.cpu;if(cpu.kind==='live')return liveCgroupCpu(path,cgroups,inode);
      return cpuCounters(cpu.cgroups?.[path]??cpu.default,`cpu.cgroups.${path}`);
    };
    const pressureOf=(value:HostObservationFixture,group:string,inode?:string):PressureReading=>{
      checkedGroup(group);const pressure=value.pressure;if(pressure.kind==='live')return livePressure(cgroups,group,inode);
      return pressureReading(pressure.cgroups?.[group]??{...pressure.default,identity:group+':'+pressure.default.identity},'pressure.cgroups.'+group);
    };
    const nowOf=(value:HostObservationFixture):number=>{
      const clock=value.clock;
      if(clock?.kind==='live')return performance.now();
      if(clock?.kind==='fixed')return number(clock.now,'clock.now');
      if(clock?.kind==='file'){const text=textFile(clock.file,'clock.file').trim();if(!text)throw new HostObservationError('host observation clock.now is missing or invalid');return number(Number(text),'clock.now');}
      throw new HostObservationError('host observation clock is missing or invalid');
    };
    // Each acquired physical scope publishes its own immutable identity in
    // this fixture's capability. Separate records avoid cross-process lost
    // updates. Acquisition is provenance only: it declares no resource value.
    const acquisitionFile=(path:string)=>join(file+'.acquired',createHash('sha256').update(checkedGroup(path)).digest('hex')+'.json');
    const acquireCgroup=(path:string):RetainedCgroup=>{
      const ref={path,inode:cgroups.inode(path)};
      if(read().resident.kind==='fixed'){
        durableRecord(acquisitionFile(path),ref);
        fixtureScope(path,ref.inode);
      }
      return ref;
    };
    const fixtureJson=(path:string,name:string,optional=false):unknown=>{
      try{return JSON.parse(readFileSync(path,'utf8'));}
      catch(error){if(optional&&(error as NodeJS.ErrnoException).code==='ENOENT')return undefined;throw new HostObservationError(`host observation ${name} is unreadable: ${path}: ${String(error)}`,{cause:error});}
    };
    const fixtureRecords=(directory:string):string[]=>{
      try{return readdirSync(directory).filter(name=>name.endsWith('.json')).sort().map(name=>join(directory,name));}
      catch(error){throw new HostObservationError(`host observation resident.members declaration directory is unreadable: ${directory}`,{cause:error});}
    };
    const fixtureScope=(path:string,inode?:string,source=read().memberDeclarations):boolean=>{
      if(!source||read().resident.kind!=='fixed')return false;
      if(typeof source.directory!=='string'||!isAbsolute(source.directory)||!Array.isArray(source.scopeReceipts)||source.scopeReceipts.some(value=>typeof value!=='string'||!isAbsolute(value)))throw new HostObservationError('host observation resident.members declaration source is invalid');
      if(source.scopeReceipts.length===0)return false;
      const receipts=new Map<string,RunOwner|undefined>();
      for(const receipt of source.scopeReceipts){
        const value=fixtureJson(receipt,'resident.members creation receipt',true);
        try{receipts.set(receipt,value===undefined?undefined:parseRunOwner(JSON.stringify(value),receipt));}
        catch(error){throw new HostObservationError(`host observation resident.members creation receipt is invalid: ${receipt}: ${String(error)}`,{cause:error});}
      }
      // Bindings retain identity only, so a fresh sampler can recognize a
      // closed receipt. Membership always comes from explicit logical declarations.
      let mismatchedIdentity=false;
      for(const record of fixtureRecords(join(source.directory,'scopes'))){
        const binding=fixtureJson(record,'resident.members scope binding') as {version?:number;receipt?:string;owner?:RunOwner};
        if(!binding||binding.version!==1||typeof binding.receipt!=='string'||!receipts.has(binding.receipt)||Object.keys(binding).sort().join(',')!=='owner,receipt,version')throw new HostObservationError(`host observation resident.members scope binding is invalid: ${record}`);
        let prior:RunOwner;
        try{prior=parseRunOwner(JSON.stringify(binding.owner),record);}
        catch(error){throw new HostObservationError(`host observation resident.members scope binding is invalid: ${record}: ${String(error)}`,{cause:error});}
        if(!prior.scope)throw new HostObservationError(`host observation resident.members scope binding lacks identity: ${record}`);
        if(prior.scope.group!==path)continue;
        if(inode!==undefined&&inode!==prior.scope.inode){mismatchedIdentity=true;continue;}
        const current=receipts.get(binding.receipt);
        if(!current||current.nonce!==prior.nonce)throw new CgroupDeparted(path,Error('fixture creation receipt closed'));
        if(!current.scope||current.scope.group!==path||current.scope.device!==prior.scope.device||current.scope.inode!==prior.scope.inode)throw new HostObservationError(`host observation resident.members creation identity changed for ${path}`);
      }
      for(const [receipt,owner]of receipts){
        const scope=owner?.scope;if(!scope||scope.group!==path)continue;
        cgroups.listed([path]);
        const identity=cgroups.observe(path,'fixture creation identity',()=>{
          const value=statSync(`/sys/fs/cgroup${path}`,{bigint:true});return {device:String(value.dev),inode:String(value.ino)};
        });
        if(identity.device!==scope.device||identity.inode!==scope.inode||inode!==undefined&&inode!==scope.inode)throw new HostObservationError(`host observation resident.members creation identity does not match ${path}`);
        const key=createHash('sha256').update(JSON.stringify([receipt,owner!.nonce,scope])).digest('hex');
        const binding=join(source.directory,'scopes',key+'.json');
        if(!existsSync(binding))durableRecord(binding,{version:1,receipt,owner});
        return true;
      }
      if(mismatchedIdentity)throw new HostObservationError(`host observation resident.members creation identity does not match ${path}`);
      return false;
    };
    const fixturePopulation=(path:string,declared:Record<string,number[]|CgroupPopulation>|undefined,inode?:string):CgroupPopulation=>{
      checkedGroup(path);
      const rows=new Map<string,CgroupPopulation>();
      const add=(group:unknown,members:unknown)=>{
        const value=(Array.isArray(members)?{pids:members,unnamed:0}:members) as CgroupPopulation;
        if(typeof group!=='string'||!value||typeof value!=='object'||Object.keys(value).sort().join(',')!=='pids,unnamed'
          ||!Array.isArray(value.pids)||value.pids.some(pid=>!Number.isSafeInteger(pid)||pid<=0)||new Set(value.pids).size!==value.pids.length
          ||!Number.isSafeInteger(value.unnamed)||value.unnamed<0)throw new HostObservationError(`host observation resident.members declaration is invalid for ${path}`);
        checkedGroup(group);const prior=rows.get(group);
        rows.set(group,{pids:[...new Set([...(prior?.pids??[]),...value.pids])],unnamed:(prior?.unnamed??0)+value.unnamed});
      };
      for(const [group,members]of Object.entries(declared??{}))add(group,members);
      const source=read().memberDeclarations;
      if(source){
        if(typeof source.directory!=='string'||!isAbsolute(source.directory)||!Array.isArray(source.scopeReceipts)||source.scopeReceipts.some(value=>typeof value!=='string'||!isAbsolute(value)))throw new HostObservationError('host observation resident.members declaration source is invalid');
        for(const record of fixtureRecords(source.directory)){
          const row=parseMemberDeclaration(fixtureJson(record,'resident.members declaration'),'resident.members declaration '+record);
          add(row.group,row.members);
        }
        if(fixtureScope(path,inode,source)){
          const values=[...rows].filter(([group])=>group===path||group.startsWith(path+'/')).map(([,value])=>value);
          return {pids:[...new Set(values.flatMap(value=>value.pids))],unnamed:values.reduce((total,value)=>total+value.unnamed,0)};
        }
      }
      const value=rows.get(path);
      if(value===undefined)throw new HostObservationError(`host observation resident.members has no cgroup ${path}`);
      return value;
    };
    const charge=(kind:'processes'|'cgroups',key:string,inode?:string)=>{
      const resident=read().resident;
      if(resident?.kind==='live')return kind==='processes'?liveProcessCharge(Number(key)):cgroups.charge(key);
      if(resident?.kind!=='fixed')throw new HostObservationError('host observation resident is missing or invalid');
      if(kind==='cgroups')fixtureScope(key,inode);
      return number(resident[kind]?.[key]??resident.defaultBytes,`resident.${kind}.${key}`);
    };
    const scopePeak=(group?:string):ScopeMemoryPeak=>{
      const initial=read().scopePeak;
      if(initial.kind==='live')return liveScopeMemoryPeak(cgroups,group);
      let closed=false;
      const current=()=>{if(closed)throw new HostObservationError('host observation scopePeak meter is closed');const value=read().scopePeak;if(value.kind!=='fixed'||value.resettable!==initial.resettable)throw new HostObservationError('host observation scopePeak meter changed its kind or resettability');return value;};
      return {resettable:initial.resettable,reset:()=>{current();if(!initial.resettable)throw new HostObservationError('host observation scopePeak meter cannot reset');},read:()=>number(current().bytes,'scopePeak.bytes'),close:()=>{closed=true;}};
    };
    return {
      memory:()=>{const value=read();const contents=textFile(value.memory?.file,'memory.file');const parsed=parseMemory(contents);if(parsed===null)throw new HostObservationError('host observation memory has no MemAvailable and MemTotal');return parsed;},
      swap:()=>swap(read().memory.file),
      load:()=>read().load,
      paging:()=>paging(read().paging?.file??''),
      processUsers:(roots,scope,options)=>{
        const value=read().processUsers;
        try{return observeTreeProcesses(roots,{...observer(options),...(value.kind==='proc'?{proc:value.root}:{pids:value.pids})},scope);}
        catch(error){throw new HostObservationError('host observation processUsers failed: '+String(error));}
      },
      unitUsers:()=>read().unitUsers,
      disk:()=>{const value=read().disk;
        if(value?.mount!==undefined&&(typeof value.mount!=='string'||!value.mount.startsWith('/')))throw new HostObservationError('host observation disk.mount is invalid');
        const mount=value?.mount??'/',identity=value?.mountIdentity;
        if(identity!==undefined&&(!identity||typeof identity.id!=='string'||!identity.id||typeof identity.device!=='string'||!identity.device
          ||!Array.isArray(identity.aliases)||!identity.aliases.includes(mount)||!Array.isArray(identity.descendants)
          ||[...identity.aliases,...identity.descendants].some(path=>typeof path!=='string'||!path.startsWith('/'))))
          throw new HostObservationError('host observation disk.mountIdentity is invalid');
        return {freeBytes:number(value?.freeBytes,'disk.freeBytes'),freeInodes:number(value?.freeInodes,'disk.freeInodes'),mount,...(identity?{mountIdentity:identity}:{})};},
      allocatedBytes:path=>{const value=read().allocated;return value.kind==='live'?liveAllocatedBytes(path,env):number(value.paths?.[path]??value.defaultBytes,'allocated.paths.'+path);},
      censusAllocatedBytes:(path,budgetMs)=>{const value=read().allocated;return value.kind==='live'?observeCensusAllocatedBytes(path,budgetMs,env):number(value.paths?.[path]??value.defaultBytes,'allocated.paths.'+path);},
      processCharge:pid=>charge('processes',String(pid)),
      acquireCgroup,
      cgroupCharge:(path,inode)=>read().resident.kind==='live'?cgroups.charge(path,inode):charge('cgroups',path,inode),
      cgroupPopulation:(path,inode)=>{const resident=read().resident;return resident.kind==='live'?cgroups.population(path,inode):fixturePopulation(path,resident.members,inode);},
      cgroupMembers:(path,inode)=>{const resident=read().resident;return resident.kind==='live'?cgroups.members(path,inode):namedMembers(path,fixturePopulation(path,resident.members,inode));},
      cgroupText:(path,file)=>{const resident=read().resident;if(resident.kind==='live'){cgroups.inode(path);return cgroups.text(path,file);}const value=resident.files?.[path]?.[file]??resident.defaultFiles?.[file];if(value===undefined)throw new HostObservationError(`host observation cgroup ${path} ${file} is missing`);return value;},
      cgroupMemoryLow:path=>{
        checkedGroup(path);const value=read().protection;
        if(value===undefined)throw new HostObservationError('host observation protection is missing');
        return number(value.cgroups?.[path]??value.default,'protection.cgroups.'+path);
      },
      landingCharge:()=>{
        const value=read().landingChargeBytes;
        if(value===null)return null;
        if(typeof value==='number'&&Number.isSafeInteger(value)&&value>=0)return value;
        throw new HostObservationError('host observation landingChargeBytes is missing or invalid');
      },
      cgroupMemoryPeak:(path,inode)=>{const value=read().scopePeak;if(value.kind==='live')return cgroups.peak(path,inode);fixtureScope(path,inode);return number(value.bytes,'scopePeak.bytes');},
      cgroupChildren:path=>{
        checkedGroup(path);const resident=read().resident;
        if(resident.kind==='live')return cgroups.children(path);
        return fixtureCgroupChildren(Object.keys(resident.cgroups??{}),path);
      },
      cgroupCpu:path=>cpuOf(read(),path),
      ownCpu:()=>{const value=read().selfCpu;return value.kind==='live'?liveOwnCpu():ownCpu(value.value);},
      ownScopeMemoryPeak:()=>scopePeak(),
      scopeMemoryPeak:group=>scopePeak(group),
      machineWidth:()=>number(read().width?.logical,'width.logical'),
      cpuModel:()=>{const value=read().cpuModel;if(typeof value==='string'&&value.trim()!=='')return value;throw new HostObservationError('host observation cpuModel is missing or invalid');},
      availableWidth:()=>number(read().width?.available,'width.available'),
      now:()=>nowOf(read()),
      wallNow:()=>{const value=read().wallClock;return value.kind==='live'?Date.now():number(value.now,'wallClock.now');},
      ownCgroup:()=>{const value=read().pressure;return value.kind==='live'?liveOwnCgroup():checkedGroup(value.ownGroup);},
      machinePressure:()=>pressureReading(read().pressure.machine,'pressure.machine'),
      cgroupPressure:group=>pressureOf(read(),group),
      // One read: the counters and the clock of one version of the file.
      cgroupCpuSample:(group,inode)=>{const value=read(),cpu=cpuOf(value,group,inode),pressure=pressureOf(value,group,inode);return {cpu,pressure,atMs:nowOf(value)};},
      loopDelay:()=>{
        const initial=read().loopDelay;if(initial.kind==='live')return liveLoopDelay();let closed=false;
        const opened=()=>{if(closed)throw new HostObservationError('host observation loopDelay meter is closed');};
        return {read:()=>{opened();const value=read().loopDelay;if(value.kind!=='fixed')throw new HostObservationError('host observation loopDelay meter changed kind');return loopDelay(value.value);},reset:()=>{opened();},close:()=>{closed=true;}};
      },
    };
  }
  if(env[FIXTURE_ENVIRONMENT]!==undefined)throw new HostObservationError('fixture host observation capability missing: '+HOST_OBSERVATIONS);
  // A partial legacy test view must not quietly select the rest of the host.
  if(env.NTS_MEMINFO||env.NTS_VMSTAT)throw new HostObservationError('NTS_MEMINFO/NTS_VMSTAT require an owned HostObservations capability');
  return {
    memory:()=>memory('/proc/meminfo'),
    paging:()=>paging('/proc/vmstat'),
    processUsers:(roots,scope,options)=>observeTreeProcesses(roots,observer(options),scope),
    unitUsers:()=>({kind:'live'}),
    swap:()=>swap('/proc/meminfo'),
    load:()=>loadavg() as [number,number,number],
    disk:liveDisk,
    allocatedBytes:path=>liveAllocatedBytes(path,env),
    censusAllocatedBytes:(path,budgetMs)=>observeCensusAllocatedBytes(path,budgetMs,env),
    processCharge:liveProcessCharge,
    acquireCgroup:path=>({path,inode:cgroups.inode(path)}),
    cgroupCharge:(path,inode)=>cgroups.charge(path,inode),
    cgroupPopulation:(path,inode)=>cgroups.population(path,inode),
    cgroupMembers:(path,inode)=>cgroups.members(path,inode),
    cgroupText:(path,file)=>{cgroups.inode(path);return cgroups.text(path,file);},
    cgroupMemoryPeak:(path,inode)=>cgroups.peak(path,inode),
    cgroupMemoryLow:path=>{cgroups.inode(path);return parseMemoryProtection(cgroups.text(path,'memory.low'));},
    landingCharge:path=>{
      if(!cgroups.children(dirname(path)).includes(path))return null;
      const {pids,unnamed}=cgroups.population(path);
      if(pids.length+unnamed===0)return null;
      cgroups.inode(path);return parseUnreclaimed(cgroups.text(path,'memory.stat'));
    },
    cgroupChildren:path=>cgroups.children(path),
    cgroupCpu:path=>liveCgroupCpu(path,cgroups),
    ownCpu:liveOwnCpu,
    ownScopeMemoryPeak:()=>liveScopeMemoryPeak(cgroups),
    scopeMemoryPeak:group=>liveScopeMemoryPeak(cgroups,group),
    machineWidth:()=>cpus().length,
    cpuModel:()=>{const value=cpus()[0]?.model.trim();if(value)return value;throw new HostObservationError('host observation cpuModel: the host names no CPU model');},
    availableWidth:()=>availableParallelism(),
    now:()=>performance.now(),
    wallNow:()=>Date.now(),
    ownCgroup:liveOwnCgroup,
    machinePressure:()=>livePressure(cgroups),
    cgroupPressure:group=>livePressure(cgroups,group),
    cgroupCpuSample:(group,inode)=>{const cpu=liveCgroupCpu(group,cgroups,inode),pressure=livePressure(cgroups,group,inode);return {cpu,pressure,atMs:performance.now()};},
    loopDelay:liveLoopDelay,
  };
}

function liveProcessCharge(pid:number):number { return parseProcessCharge(readFileSync(`/proc/${pid}/status`,'utf8')); }
/** A fixture names every cgroup it has as a key; a parent exists through its
 * descendants' keys, and an unknown parent is a missing observation. */
export function fixtureCgroupChildren(keys:readonly string[],path:string):string[]{
  const prefix=path==='/'?'/':`${path}/`;let known=path==='/'||keys.includes(path);const children=new Set<string>();
  for(const key of keys){
    if(!key.startsWith(prefix))continue;
    known=true;
    const rest=key.slice(prefix.length);if(!rest)continue;
    children.add(prefix+rest.split('/')[0]);
  }
  if(!known)throw new HostObservationError(`host observation resident.cgroups has no cgroup ${path}`);
  return [...children].sort();
}
/** Only this owned grant crosses a sampler boundary; its data paths live in the grant. */
export function hostObservationEnvironment(env:NodeJS.ProcessEnv=process.env):NodeJS.ProcessEnv {
  hostObservations(env);
  return env[HOST_OBSERVATIONS]?{[HOST_OBSERVATIONS]:env[HOST_OBSERVATIONS]}:{};
}
