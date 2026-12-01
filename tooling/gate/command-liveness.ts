// A liveness verdict depends only on this command's supplied observations.
// Process ownership, pipes and publishing belong to active-process.ts.
export const COMMAND_IDLE_GUARD_MS=5*60_000;
export const COMMAND_CPU_BUDGET_SECONDS=30*60;
// Outside a gate step this guards a wedged launcher. Inside a step it is the
// threshold for a startup diagnostic. The step owns the stop.
export const COMMAND_STARTUP_BOUND_MS=60_000;
export type CommandPolicy={idleMs?:number;cpuBudgetSeconds?:number;ownCpuSeconds?:number;eachProcessCpuSeconds?:number;startupMs?:number;startupOwner?:'enclosing-step';budgetOwner?:'enclosing-step'|'none'};
export type CommandSample={now:number;cpu:number;own:number;busy:boolean;processOwn:{pid:number;cpu:number};entered?:boolean};
export type CommandDecision={kind:'hung'|'runaway'|'timeout'|'startup'|'startup-delay';reason:string};
const positive=(value:number,name:string)=>{if(!Number.isFinite(value)||value<=0)throw Error(name+' must be positive');return value;};
const observation=(value:number,name:string)=>{if(!Number.isFinite(value)||value<0)throw Error('command observation '+name+' is missing or invalid');return value;};

/** A step-owned launch reports its delay once while the worker is still entering. */
export function stepStartupDelay(began:number,startupMs:number):(now:number)=>string|undefined{
  let reported=false;
  return now=>{
    if(reported||now-began<startupMs)return;
    reported=true;
    return `bounded worker startup delayed by at least ${startupMs} ms`;
  };
}

export function validateCommandPolicy(policy:CommandPolicy):void{
  if(policy.budgetOwner!==undefined&&((policy.budgetOwner!=='enclosing-step'&&policy.budgetOwner!=='none')||
      policy.cpuBudgetSeconds!==undefined||policy.ownCpuSeconds!==undefined||policy.eachProcessCpuSeconds!==undefined))
    throw Error('command CPU bounds require a command-owned budget');
  positive(policy.idleMs??COMMAND_IDLE_GUARD_MS,'command idle guard');
  positive(policy.cpuBudgetSeconds??COMMAND_CPU_BUDGET_SECONDS,'command CPU budget');
  if(policy.ownCpuSeconds!==undefined)positive(policy.ownCpuSeconds,'command own CPU bound');
  if(policy.eachProcessCpuSeconds!==undefined)positive(policy.eachProcessCpuSeconds,'build process CPU bound');
  if(policy.startupMs!==undefined)positive(policy.startupMs,'bounded-entry startup bound');
  if(policy.startupOwner!==undefined&&(policy.startupOwner!=='enclosing-step'||policy.startupMs===undefined))
    throw Error('delegated startup needs a bounded entry');
}

export class CommandLiveness {
  readonly began:number;
  readonly idle:number;
  readonly budget:number|undefined;
  readonly frequency:number;
  readonly ownBound:number|undefined;
  readonly processBound:number|undefined;
  private readonly command:string;
  private last:number;
  private clock:number;
  private used=0;
  private entered:boolean;
  private readonly startup:number|undefined;
  private readonly startupDelay:ReturnType<typeof stepStartupDelay>|undefined;
  get cpu():number{return this.used;}
  constructor(command:string,policy:CommandPolicy,began:number,frequency:number){
    validateCommandPolicy(policy);
    this.startup=policy.startupMs;this.entered=this.startup===undefined;
    if(policy.startupOwner==='enclosing-step'&&this.startup!==undefined)this.startupDelay=stepStartupDelay(began,this.startup);
    this.command=command;this.began=observation(began,'clock');this.last=began;this.clock=began;
    this.frequency=positive(frequency,'command observation CPU clock frequency');
    this.idle=policy.idleMs??COMMAND_IDLE_GUARD_MS;
    // Tooling files delegate their CPU budget to a step. Selector endpoints
    // run before any step and have only an inactivity guard.
    this.budget=policy.budgetOwner===undefined?(policy.cpuBudgetSeconds??COMMAND_CPU_BUDGET_SECONDS):undefined;
    this.ownBound=policy.ownCpuSeconds;this.processBound=policy.eachProcessCpuSeconds;
  }
  elapsed(now:number):number{
    observation(now,'clock');if(now<this.clock)throw Error('command observation clock moved backwards');
    this.clock=now;return now-this.began;
  }
  baseline(cpu:number):void{this.used=observation(cpu,'initial CPU');}
  output(now:number):void{this.elapsed(now);this.last=now;}
  sample(reading:CommandSample):CommandDecision|undefined{
    const {now,cpu:measured,own,busy,processOwn}=reading;
    this.elapsed(now);observation(measured,'CPU');observation(own,'own CPU');observation(processOwn?.cpu,'process CPU');
    if(!Number.isSafeInteger(processOwn.pid)||processOwn.pid<1)throw Error('command observation process identity is missing or invalid');
    if(typeof busy!=='boolean')throw Error('command observation busy state is missing or invalid');
    if(!this.entered){
      if(typeof reading.entered!=='boolean')throw Error('command observation bounded entry is missing or invalid');
      if(!reading.entered){
        this.used=measured;
        if(this.startupDelay){
          const reason=this.startupDelay(now);
          return reason===undefined?undefined:{kind:'startup-delay',reason};
        }
        if(now-this.began<this.startup!)return;
        return {kind:'startup',reason:`${this.command}: bounded worker did not enter within its ${this.startup} ms startup bound`};
      }
      this.entered=true;this.last=now;this.used=measured;
    }
    const command=this.command,frequency=this.frequency;
    if(this.ownBound!==undefined&&own/frequency>=this.ownBound)return {kind:'timeout',reason:`${command} used its ${this.ownBound} s CPU bound: its own CPU reached ${(own/frequency).toFixed(3)} s`};
    if(this.processBound!==undefined&&processOwn.cpu/frequency>=this.processBound)return {kind:'timeout',reason:`${command} used its ${this.processBound} s CPU bound: process ${processOwn.pid} own CPU reached ${(processOwn.cpu/frequency).toFixed(3)} s`};
    if(this.budget!==undefined&&measured/frequency>=this.budget)return {kind:'runaway',reason:`command NOT RUN (runaway): ${command}; process-group user+sys CPU ${(measured/frequency).toFixed(3)} s reached its ${this.budget} s budget`};
    // Reaping may lower the total; that still establishes a new baseline.
    if(measured!==this.used){this.used=measured;this.last=now;}
    else if(busy)this.last=now;
    if(now-this.last<this.idle)return;
    return {kind:'hung',reason:`command NOT RUN (hung): ${command}; no output, process-group CPU activity or busy thread for ${this.idle} ms`};
  }
}
