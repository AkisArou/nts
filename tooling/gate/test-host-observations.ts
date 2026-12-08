// Single constructor for complete fixture observations; it never samples the host.
import {existsSync,mkdirSync,readFileSync,renameSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {HOST_OBSERVATIONS,HOST_OBSERVATION_ENVIRONMENT,type HostObservationFixture} from './host-observations.ts';

/** A cgroup's memory events with nothing reached and nothing killed. */
const QUIET_EVENTS={'memory.events':'low 0\nhigh 0\nmax 0\noom 0\noom_kill 0\noom_group_kill 0\n','memory.events.local':'low 0\nhigh 0\nmax 0\noom 0\noom_kill 0\noom_group_kill 0\n'};

export type OwnMemory = Record<(typeof HOST_OBSERVATION_ENVIRONMENT)[number],string>;

/**
 * A memory reading, an empty machine line and an empty history under `dir`: by
 * default an ample machine, 61 GiB, all of it available, that pages nothing.
 * Called again, it changes the reading at once, as a reader polling it sees
 * it: whole, never half written.
 */
export function ownMemory(dir: string, { availableKiB = 64_000_000, totalKiB = Math.max(availableKiB, 64_000_000), disk, allocated, resident, clock, cpu, selfCpu, scopePeak, pressure, loopDelay, wallClock, processUsers, unitUsers, protection, landingChargeBytes, memberScopes }:
  {availableKiB?:number;totalKiB?:number;disk?:HostObservationFixture['disk'];allocated?:HostObservationFixture['allocated'];resident?:HostObservationFixture['resident'];clock?:HostObservationFixture['clock'];cpu?:HostObservationFixture['cpu'];selfCpu?:HostObservationFixture['selfCpu'];scopePeak?:HostObservationFixture['scopePeak'];pressure?:HostObservationFixture['pressure']|{kind:'live'};loopDelay?:HostObservationFixture['loopDelay'];wallClock?:HostObservationFixture['wallClock'];processUsers?:HostObservationFixture['processUsers'];unitUsers?:HostObservationFixture['unitUsers'];protection?:HostObservationFixture['protection'];landingChargeBytes?:HostObservationFixture['landingChargeBytes'];memberScopes?:string[]} = {}): OwnMemory {
  mkdirSync(dir, { recursive: true });
  const meminfo = join(dir, "meminfo"), vmstat = join(dir, "vmstat");
  writeFileSync(`${meminfo}.next`, `MemTotal:       ${totalKiB} kB\nMemFree:        ${availableKiB} kB\nMemAvailable:   ${availableKiB} kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n`);
  renameSync(`${meminfo}.next`, meminfo);
  writeFileSync(`${vmstat}.next`, "pswpin 0\npswpout 0\n");
  renameSync(`${vmstat}.next`, vmstat);
  const capability=join(dir,'host-observations.json');
  mkdirSync(join(dir,'members','scopes'),{recursive:true});
  const previous:HostObservationFixture|undefined=existsSync(capability)?JSON.parse(readFileSync(capability,'utf8')):undefined;
  const processes:HostObservationFixture['processUsers']=processUsers??previous?.processUsers??{kind:'proc',root:join(dir,'proc')};
  if(!processUsers&&!previous?.processUsers)mkdirSync(join(dir,'proc'),{recursive:true});
  const observations:HostObservationFixture={version:1,memory:{file:meminfo},paging:{file:vmstat},
    memberDeclarations:{directory:join(dir,'members'),scopeReceipts:memberScopes??previous?.memberDeclarations?.scopeReceipts??[]},
    disk:disk??previous?.disk??{freeBytes:2**40,freeInodes:2**30},
    allocated:allocated??previous?.allocated??{kind:'fixed',defaultBytes:0},
    // Every cgroup's charge, and memory events with nothing killed.
    resident:resident??previous?.resident??{kind:'fixed',defaultBytes:0,defaultFiles:QUIET_EVENTS},
    cpu:cpu??previous?.cpu??{kind:'fixed',default:{usageUsec:0,userUsec:0,systemUsec:0}},
    selfCpu:selfCpu??previous?.selfCpu??{kind:'fixed',value:{userUsec:0,systemUsec:0}},
    scopePeak:scopePeak??previous?.scopePeak??{kind:'fixed',bytes:0,resettable:true},
    // Live pressure is the fixture's own cgroups'; the machine's stays owned.
    pressure:pressure?.kind==='live'?{machine:emptyPressure('machine'),...pressure}:pressure??previous?.pressure??{kind:'fixed',ownGroup:'/fixture-runner',machine:emptyPressure('machine'),default:emptyPressure('cgroup')},
    loopDelay:loopDelay??previous?.loopDelay??{kind:'fixed',value:{count:0,maxMs:null,p99Ms:null}},
    wallClock:wallClock??previous?.wallClock??{kind:'fixed',now:0},
    processUsers:processes,
    unitUsers:unitUsers??previous?.unitUsers??{kind:'fixed',units:[]},
    protection:protection??previous?.protection??{default:0},
    landingChargeBytes:landingChargeBytes===undefined?previous?.landingChargeBytes??null:landingChargeBytes,
    width:previous?.width??{logical:32,available:30},load:previous?.load??[0,0,0],clock:clock??previous?.clock??{kind:'live'}};
  writeFileSync(capability+'.next',JSON.stringify(observations)+'\n');renameSync(capability+'.next',capability);
  const capacity=join(dir,'disk-capacity.json');
  if(!existsSync(capacity))writeFileSync(capacity,JSON.stringify({version:1,pool:null})+'\n');
  return { [HOST_OBSERVATIONS]:capability, NTS_MEMINFO: meminfo, NTS_VMSTAT: vmstat, NTS_MEMORY_LEDGER: join(dir, "line"), NTS_GATE_COSTS_DIR: join(dir, "costs"),NTS_DISK_CAPACITY:capacity };
}

function emptyPressure(identity:string):import('./host-pressure.ts').PressureReading{
  const resource=()=>({some:{avg10:0,totalUsec:0},full:{avg10:0,totalUsec:0}});
  return {identity,resources:{cpu:resource(),memory:resource(),io:resource()}};
}

