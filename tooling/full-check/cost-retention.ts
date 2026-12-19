// Raw events are evidence until a completed green run has a cost summary,
// and for a fixed time after a run's end while a reason in RAW_COST_KEEP_DAYS
// holds them. This owner removes only costs/, under its own collector lock. It
// never discovers historical temporaries or changes a summary or a run log.
//
// A summary is decided once. Its decision facts and digest are kept in the
// root's ledger, keyed by the summary's full lstat identity, so a pass reads
// only summaries that are new or changed. The ledger only spares the reading
// of a summary whose run is kept: a removal reads its summary again and
// requires the same decision, and the final guard hashes it once more.
import {lstatSync,readFileSync,readdirSync,realpathSync,renameSync,rmSync,unlinkSync,type BigIntStats,type Stats} from 'node:fs';
import {dirname,join,resolve} from 'node:path';
import {randomUUID,createHash} from 'node:crypto';
import {durableRecord} from '../gate/durable-record.ts';
import {readSummaryFacts,summaryDigest} from './summary-facts.ts';
import {GateResource} from '../gate/gate-resource.ts';
import {liveReclaimOwnership,type ReclaimOwnership} from '../gate/disk-reclamation.ts';
import {hostObservations,type HostObservations} from '../gate/host-observations.ts';
import {MEASUREMENT_HOLD,MEASUREMENT_INTERRUPTION,MEASUREMENT_PROGRESS} from './measure-command.ts';
import {proofAttempts,proofGateDirectory,proofVerdictDirectory} from '../landing/worker-proof-archive.ts';

export const RAW_COST_COMPLETED_RUNS=3;
/** How long past a run's recorded end its raw costs are kept, by why (the
 * owner's decision on #1699). The owner's table classified each run by the
 * first of these reasons it has, so the first that applies sets the age. */
export const RAW_COST_KEEP_DAYS=[
  /** The run's own verdict is red. */
  {reason:'red',days:7},
  /** A hand-run or unknown environment: its summary never enters records. */
  {reason:'noncanonical',days:3},
  /** case_costs is missing or has reader errors. */
  {reason:'unmaterialized',days:14},
] as const;
export type RawCostKeep=(typeof RAW_COST_KEEP_DAYS)[number]['reason'];
/** Version 2 records each summary's facts; the policy above reads them. */
export const COST_LEDGER_VERSION=2;
/** Each root's ledger sits beside its collector lock and is written only under it. */
export const costLedger=(root:string)=>root+'.cost-retention-ledger.json';
/** What one root's pass read: summaries parsed now, decisions taken from the
 * ledger, summaries left unread at the deadline, removals the deadline put off,
 * and why an unusable ledger was rebuilt. */
export type CostInventory={root:string;parsed:number;ledgered:number;unread:number;deferredRemovals:number;rebuilt?:string};
/** A removal, or under inventoryOnly a run that would be removed: its bytes,
 * and the reasons whose ages released it (each summary's first reason). */
export type CostRelease={run:string;allocatedBytes:number;expired:RawCostKeep[]};
export type CostRetention={removed:CostRelease[];eligible:CostRelease[];kept:{run:string;reason:string;routine:boolean}[];inventory:CostInventory[]};
type Options={roots:readonly string[];onlyRun?:string;host?:HostObservations;ownership?:ReclaimOwnership;removePayload?:(path:string,remove:()=>void)=>void;inventoryOnly?:boolean;
  /** On the host's monotonic clock: past it no summary is read, and the pass ends with what it knows. */
  deadline?:number;
  /** The ledger's path for a root; costLedger unless a proof keeps a private one. */
  ledger?:(root:string)=>string;
  /** Observes each summary read in full, for tests. */
  onRead?:(file:string)=>void};
/** A summary's decision facts. `completed` is false for an interrupted or
 * cleanup-failed red, which never occupies the completed window; `finished` is
 * the run's recorded end (started + wall_s), the time its keeps age from. */
type Terminal={kind:'terminal';verdict:'green'|'red';completed:boolean;canonical:boolean;materialized:boolean;summaryDigest:string;finished:number};
type Decision=Terminal|{kind:'keep';routine:boolean;reason:string};
type Identity={dev:string;ino:string;uid:number;size:string;mtimeNs:string;ctimeNs:string};
type LedgerRow={identity:Identity;decision:Decision};
const same=(a:Stats,b:Stats)=>a.dev===b.dev&&a.ino===b.ino&&a.uid===b.uid;
function directory(path:string):Stats{
  const info=lstatSync(path);
  if(!info.isDirectory()||info.isSymbolicLink()||info.uid!==process.getuid?.()||realpathSync(path)!==resolve(path))
    throw Error('not an owned physical directory: '+path);
  return info;
}
function lstatExists(path:string):boolean{try{lstatSync(path);return true;}catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return false;throw error;}}
function regular(path:string):string{
  const info=lstatSync(path);
  if(!info.isFile()||info.isSymbolicLink()||info.uid!==process.getuid?.())throw Error('not an owned regular record: '+path);
  return readFileSync(path,'utf8');
}
function record(path:string):Record<string,unknown>{
  const value:unknown=JSON.parse(regular(path));
  if(!value||typeof value!=='object'||Array.isArray(value))throw Error('invalid record: '+path);
  return value as Record<string,unknown>;
}
/** Unknown, future, unreadable or missing terminal state grants no removal. */
function terminalState(run:string){
  const lifecycleText=regular(join(run,'run-lifecycle.json')),lifecycle=JSON.parse(lifecycleText) as Record<string,unknown>;
  if(lifecycle?.version!==1||!Number.isSafeInteger(lifecycle.events)||Number(lifecycle.events)<0||!Array.isArray(lifecycle.running)||lifecycle.running.length)
    throw Error('unknown or unfinished terminal lifecycle');
  let progressText:string|null=null;
  try{
    progressText=regular(join(run,MEASUREMENT_PROGRESS));
    const progress=JSON.parse(progressText) as Record<string,unknown>;
    if(progress?.version!==1||progress.live!==false)throw Error('unknown or live measurement terminal state');
  }catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')throw error;}
  if(lstatExists(join(run,MEASUREMENT_HOLD)))throw Error('held measurement');
  if(lstatExists(join(run,MEASUREMENT_INTERRUPTION)))throw Error('interrupted measurement');
  return {lifecycleDigest:createHash('sha256').update(lifecycleText).digest('hex'),
    progressDigest:progressText===null?null:createHash('sha256').update(progressText).digest('hex')};
}
/** The summary's own decision facts: a pure function of its bytes. */
function decide(file:string):Decision{
  const summary=readSummaryFacts(file);
  const scalar=(path:string)=>{const fact=summary.facts.get(path);return fact?.kind==='scalar'?fact.value:undefined;};
  if(scalar('schema')!==1)throw Error('unknown summary schema');
  const verdict=scalar('verdict');
  if(verdict!=='green'&&verdict!=='red')throw Error('unknown terminal verdict');
  // summarizeCosts sets partial for errors.length || missingChecks ||
  // checks.some(c => !c.complete). Coverage gaps and incomplete cases are
  // materialized too; reader failures alone require raw evidence. A summary
  // with no case_costs never materialized them; a version this reader does
  // not know grants no removal.
  const version=scalar('case_costs.version'),errors=summary.facts.get('case_costs.errors');
  if(version!==undefined&&version!==1)throw Error('unknown case_costs version');
  const materialized=version===1&&['complete','partial'].includes(String(scalar('case_costs.status')))&&
    scalar('case_costs.error_count')===0&&errors?.kind==='array'&&errors.empty&&summary.facts.get('case_costs.steps')?.kind==='object';
  const canonical=scalar('environment.canonical')===true;
  const keeps=runKeeps(verdict,{canonical,materialized});
  // A keep ages from the run's end: without one it cannot expire.
  const started=scalar('started'),wall=scalar('wall_s');
  const missing=started===undefined?'started is missing':typeof started!=='string'||!Number.isFinite(Date.parse(started))?'started is not a time':
    wall===undefined?'wall_s is missing':typeof wall!=='number'||!Number.isFinite(wall)?'wall_s is not a number':wall<0?'wall_s is negative':null;
  const finished=missing?NaN:Date.parse(started as string)+(wall as number)*1000;
  if(missing||!Number.isFinite(finished)){
    if(keeps.length)throw new RoutineKeep(`${described(keeps)} without a recorded end (${missing??'started + wall_s is not a time'})`);
    throw Error('missing or invalid terminal timestamp');
  }
  // Interrupted or cleanup-failed runs never occupy the completed window.
  // Red is a routine policy keep; invalid green completion remains a refusal.
  const completed=scalar('scope_cleanup.state')==='complete'&&scalar('interrupted')===null;
  if(!completed&&verdict==='green')throw Error('interrupted or incomplete green cleanup');
  return {kind:'terminal',verdict,completed,canonical,materialized,summaryDigest:summary.digest,finished};
}
/** The reasons one summary's facts hold, in RAW_COST_KEEP_DAYS's order. The
 * verdict counts for the run's own summary; a proof attempt's summary
 * contributes only its own facts. */
function runKeeps(verdict:'green'|'red'|null,facts:{canonical:boolean;materialized:boolean}):RawCostKeep[]{
  const holds:Record<RawCostKeep,boolean>={red:verdict==='red',noncanonical:!facts.canonical,unmaterialized:!facts.materialized};
  return RAW_COST_KEEP_DAYS.filter(keep=>holds[keep.reason]).map(keep=>keep.reason);
}
const DAY_MS=86_400_000;
const described=(keeps:readonly RawCostKeep[])=>keeps.map(keep=>keep==='red'?'non-green run':keep==='noncanonical'?'noncanonical or unknown environment':
  'case_costs not materialized without reader errors').join(', ');
/** Throws a routine keep until the first reason's age past the run's end has
 * passed on the wall clock, and returns that reason. An end later than the
 * clock never expires. */
function expire(keeps:readonly RawCostKeep[],finished:number,wallNow:()=>number,completed=true):RawCostKeep|null{
  const first=RAW_COST_KEEP_DAYS.find(keep=>keep.reason===keeps[0]);
  if(!first)return null;
  const now=wallNow();
  const days=first.days,what=described(keeps)+(completed?'':' without completion facts');
  if(!Number.isFinite(now))throw new RoutineKeep(`${what}: the wall clock is not a time`);
  if(finished>now)throw new RoutineKeep(`${what}: its recorded end ${new Date(finished).toISOString()} is after the wall clock`);
  const until=finished+days*DAY_MS;
  if(now<until)throw new RoutineKeep(`${what}: raw costs kept ${days} days (${first.reason}), until ${new Date(until).toISOString()}`);
  return first.reason;
}
class RoutineKeep extends Error{}
/** The pass's deadline left this summary unread; its run waits for the next pass. */
class Unread extends RoutineKeep{}

function summaryIdentity(file:string):Identity|null{
  let info:BigIntStats;
  try{info=lstatSync(file,{bigint:true});}catch{return null;}
  if(!info.isFile())return null;
  return {dev:String(info.dev),ino:String(info.ino),uid:Number(info.uid),size:String(info.size),mtimeNs:String(info.mtimeNs),ctimeNs:String(info.ctimeNs)};
}
const sameIdentity=(a:Identity,b:Identity)=>a.dev===b.dev&&a.ino===b.ino&&a.uid===b.uid&&a.size===b.size&&a.mtimeNs===b.mtimeNs&&a.ctimeNs===b.ctimeNs;
const sameDecision=(a:Decision,b:Decision)=>JSON.stringify(a)===JSON.stringify(b);
const text=(value:unknown)=>typeof value==='string';

function ledgerRow(value:unknown):LedgerRow|null{
  const row=value as {identity?:Record<string,unknown>;decision?:Record<string,unknown>}|null;
  const identity=row?.identity,decision=row?.decision;
  if(!identity||!decision||!['dev','ino','size','mtimeNs','ctimeNs'].every(key=>text(identity[key]))||!Number.isSafeInteger(identity.uid))return null;
  if(decision.kind==='keep'&&typeof decision.routine==='boolean'&&text(decision.reason))return row as LedgerRow;
  if(decision.kind==='terminal'&&(decision.verdict==='green'||decision.verdict==='red')&&
    ['completed','canonical','materialized'].every(key=>typeof decision[key]==='boolean')&&
    text(decision.summaryDigest)&&Number.isFinite(decision.finished))return row as LedgerRow;
  return null;
}

/** One root's ledger, read once and written after every summary it learns. */
class Ledger{
  readonly rows=new Map<string,LedgerRow>();
  readonly rebuilt:string|undefined;
  readonly path:string;
  constructor(path:string){
    this.path=path;
    let value:unknown;
    try{value=JSON.parse(readFileSync(path,'utf8'));}
    catch(error){
      if((error as NodeJS.ErrnoException).code==='ENOENT')return;
      this.rebuilt=String(error);return;
    }
    const ledger=value as {version?:unknown;rows?:unknown}|null;
    if(ledger?.version!==COST_LEDGER_VERSION||!ledger.rows||typeof ledger.rows!=='object'||Array.isArray(ledger.rows)){
      this.rebuilt='unknown ledger version or shape';return;
    }
    for(const [file,row] of Object.entries(ledger.rows)){const known=ledgerRow(row);if(known)this.rows.set(file,known);}
  }
  set(file:string,row:LedgerRow|null):void{
    if(row)this.rows.set(file,row);else if(!this.rows.delete(file))return;
    this.write();
  }
  /** Rows whose summaries are gone leave with them. */
  forgetMissing():void{
    let changed=false;
    for(const file of this.rows.keys())if(!summaryIdentity(file)){this.rows.delete(file);changed=true;}
    if(changed)this.write();
  }
  private write():void{durableRecord(this.path,{version:COST_LEDGER_VERSION,rows:Object.fromEntries(this.rows)},{compact:true});}
}

/** The decisions of one root's pass: from the ledger when the summary's
 * identity is unchanged, else read in full and recorded. */
class Decisions{
  parsed=0;ledgered=0;unread=0;deferredRemovals=0;
  private readonly fresh=new Set<string>();
  private readonly ledger:Ledger;private readonly options:Options;private readonly host:HostObservations;
  constructor(ledger:Ledger,options:Options,host:HostObservations){this.ledger=ledger;this.options=options;this.host=host;}
  private expired():boolean{return this.options.deadline!==undefined&&this.host.now()>=this.options.deadline;}
  private read(file:string):{decision:Decision;identity:Identity|null}{
    const before=summaryIdentity(file);
    this.options.onRead?.(file);this.parsed++;
    let decision:Decision;
    try{decision=decide(file);}
    catch(error){
      // An I/O refusal says nothing about the bytes; only a decision the
      // bytes made is recorded.
      if((error as NodeJS.ErrnoException).code!==undefined||!(error instanceof Error))throw error;
      decision={kind:'keep',routine:error instanceof RoutineKeep,reason:error.message};
    }
    const after=summaryIdentity(file),stable=before&&after&&sameIdentity(before,after)?after:null;
    this.fresh.add(file);
    this.ledger.set(file,stable&&{identity:stable,decision});
    return {decision,identity:stable};
  }
  /** The summary's decision; a refusal or routine keep is thrown as the reader threw it. */
  decision(file:string):Terminal{
    const identity=summaryIdentity(file),row=identity&&this.ledger.rows.get(file);
    let decision:Decision;
    if(row&&sameIdentity(row.identity,identity)){decision=row.decision;this.ledgered++;}
    else{
      if(this.expired()){this.unread++;throw new Unread('raw-cost inventory continues next pass');}
      decision=this.read(file).decision;
    }
    if(decision.kind==='keep')throw decision.routine?new RoutineKeep(decision.reason):Error(decision.reason);
    return decision;
  }
  /** Before a removal: the summary read in full this pass, with the decision the ledger gave. */
  confirm(file:string,expected:Decision):void{
    if(this.fresh.has(file))return;
    if(this.expired()){this.deferredRemovals++;throw new Unread('raw-cost removal deferred to the next pass');}
    const {decision}=this.read(file);
    if(!sameDecision(decision,expected))throw Error('terminal record changed: the ledger disagrees with the summary');
  }
}

function terminal(run:string,file:string,decisions:Decisions){
  const state=terminalState(run),decision=decisions.decision(file);
  return {...state,summaryDigest:decision.summaryDigest,finished:decision.finished,decision};
}

function checkTerminal(run:string,file:string,expected:ReturnType<typeof terminal>):void{
  const current=terminalState(run);
  if(summaryDigest(file)!==expected.summaryDigest||current.lifecycleDigest!==expected.lifecycleDigest||current.progressDigest!==expected.progressDigest)
    throw Error('terminal record changed');
}

function hasRawCosts(run:string):boolean{
  return lstatExists(join(run,'costs'))||lstatExists(join(run,'.cost-retention.json'));
}

export function pruneRawCosts(options:Options):CostRetention{
  const result:CostRetention={removed:[],eligible:[],kept:[],inventory:[]};
  const keep=(run:string,error:unknown,routine=error instanceof RoutineKeep)=>result.kept.push({run,reason:String(error),routine});
  const host=options.host??hostObservations(),ownership=options.ownership??liveReclaimOwnership;
  for(const root of options.roots){
    let lock:GateResource|null=null;
    try{
      let rootIdentity:Stats;
      try{rootIdentity=directory(root);}catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')continue;throw error;}
      lock=GateResource.tryAcquire(root+'.cost-retention.lock');
      if(!lock){keep(root,'raw-cost collector lock held');continue;}
      const ledger=new Ledger((options.ledger??costLedger)(root)),decisions=new Decisions(ledger,options,host);
      const completed:{run:string;identity:Stats;summary:string;summaryDir:Stats;gate:string;payloads:string[];terminal:ReturnType<typeof terminal>}[]=[];
      for(const name of readdirSync(root)){
        if(name.startsWith('.'))continue;
        const run=join(root,name);
        try{
          const info=lstatSync(run);
          if(!info.isDirectory()||info.isSymbolicLink())throw new RoutineKeep('not a run directory');
          const identity=directory(run);
          let gate=run,summary=join(run,'summary.json'),summaryDir=identity,payloads=[run];
          if(!hasRawCosts(run)){
            // Until the proof publishes a completed summary, its attempts are
            // diagnostic evidence and do not enter the completed window.
            const verdict=proofVerdictDirectory(run), published=join(verdict,'summary.json');
            if(!/^(dry-run|owed-tests)-[a-f0-9]{12}-\d+$/.test(name)||!lstatExists(published))throw new RoutineKeep('no raw costs or detach receipt');
            summaryDir=directory(verdict);
            gate=proofGateDirectory(run);
            directory(gate);
            summary=published;
            payloads=proofAttempts(gate).filter(hasRawCosts);
            if(!payloads.length)throw new RoutineKeep('no raw costs or detach receipt');
          }
          if(!lstatExists(summary))throw new RoutineKeep('no summary.json');
          completed.push({run,identity,summary,summaryDir,gate,payloads,terminal:terminal(gate,summary,decisions)});
        }catch(error){keep(run,error);}
      }
      // Ranking needs every completed run's finish: while one is unread, the
      // root removes nothing and its pass resumes from the ledger next time.
      // A pass that rebuilt the ledger is an inventory: its removals wait for
      // the next pass, which decides from what this one recorded.
      const hold=decisions.unread?'raw-cost inventory incomplete: removals wait for the next pass':
        ledger.rebuilt!==undefined?'raw-cost ledger rebuilt: removals wait for the next pass':null;
      if(hold){for(const {run} of completed)keep(run,new Unread(hold));completed.length=0;}
      // Runs with no raw payload cannot lose evidence. Ranking the remaining
      // completed runs conservatively retains at least the newest three overall.
      completed.sort((a,b)=>b.terminal.finished-a.terminal.finished||b.run.localeCompare(a.run));
      // The wall clock is read once a root has a keep to age.
      let wallNow:number|undefined;const now=()=>wallNow??=host.wallNow();
      let window=0;
      for(const row of completed){
        const {run}=row,decision=row.terminal.decision;
        const place=decision.completed?window++:Infinity;
        try{
          if(options.onlyRun!==undefined&&resolve(run)!==resolve(options.onlyRun))throw new RoutineKeep('outside selected candidate');
          if(place<RAW_COST_COMPLETED_RUNS)throw new RoutineKeep('newest three completed runs');
          const released=expire(runKeeps(decision.verdict,decision),decision.finished,now,decision.completed);
          decisions.confirm(row.summary,decision);
          const expired=new Set(released?[released]:[]);
          let removedBytes:number|undefined;
          for(const measurement of row.payloads)try{
            const measurementIdentity=directory(measurement);
            const evidenceFile=join(measurement,'summary.json');
            const evidence=evidenceFile===row.summary?row.terminal:terminal(measurement,evidenceFile,decisions);
            if(evidence!==row.terminal){
              const attempt=expire(runKeeps(null,evidence.decision),evidence.finished,now);
              if(attempt)expired.add(attempt);
            }
            decisions.confirm(evidenceFile,evidence.decision);
            const receipt=join(measurement,'.cost-retention.json');
            type Detach={version:1;name:string;dev:number;ino:number;uid:number;summary:string};
            let parked:Detach|null=null;
            try{
              const value=record(receipt);
              if(value.version!==1||typeof value.name!=='string'||!/^\.retired-costs-[a-f0-9-]{36}$/.test(value.name)||
                !['dev','ino','uid'].every(key=>Number.isSafeInteger(value[key]))||typeof value.summary!=='string')throw Error('unknown raw-cost detach receipt');
              parked=value as Detach;
            }catch(error){if((error as NodeJS.ErrnoException).code!=='ENOENT')throw error;}
            const digest=evidence.summaryDigest;
            if(parked&&parked.summary!==digest)throw Error('raw-cost detach summary changed');
            const ordinary=join(measurement,'costs'),detached=join(measurement,parked?.name??'.retired-costs-'+randomUUID());
            const path=parked&&lstatExists(detached)?detached:ordinary;
            let identity:Stats;
            try{identity=directory(path);}catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')continue;throw error;}
            if(parked&&(parked.dev!==identity.dev||parked.ino!==identity.ino||parked.uid!==identity.uid))throw Error('raw-cost detach identity changed');
            const allocatedBytes=host.allocatedBytes(path);
            ownership(run,path);
            if(!same(rootIdentity,directory(root))||!same(row.identity,directory(run))||!same(row.summaryDir,directory(dirname(row.summary)))||
                !same(measurementIdentity,directory(measurement))||!same(identity,directory(path)))throw Error('raw-cost directory identity changed');
            checkTerminal(row.gate,row.summary,row.terminal);
            if(evidenceFile!==row.summary)checkTerminal(measurement,evidenceFile,evidence);
            if(options.inventoryOnly){keep(run,new RoutineKeep('inventory only: eligible raw costs'));removedBytes=(removedBytes??0)+allocatedBytes;continue;}
            // A private sibling detachment fixes the deletion grant to the
            // observed directory. A new producer at costs/ is outside it.
            if(path===ordinary){
              durableRecord(receipt,{version:1,name:detached.slice(measurement.length+1),dev:identity.dev,ino:identity.ino,uid:identity.uid,summary:digest});
              renameSync(path,detached);
            }
            const remove=()=>rmSync(detached,{recursive:true});
            if(options.removePayload)options.removePayload(detached,remove);else remove();
            unlinkSync(receipt);
            removedBytes=(removedBytes??0)+allocatedBytes;
          }catch(error){keep(run,error);}
          if(removedBytes!==undefined)(options.inventoryOnly?result.eligible:result.removed)
            .push({run,allocatedBytes:removedBytes,expired:RAW_COST_KEEP_DAYS.map(keep=>keep.reason).filter(reason=>expired.has(reason))});
        }catch(error){keep(run,error);}
      }
      ledger.forgetMissing();
      const {parsed,ledgered,unread,deferredRemovals}=decisions;
      result.inventory.push({root,parsed,ledgered,unread,deferredRemovals,...ledger.rebuilt===undefined?{}:{rebuilt:ledger.rebuilt}});
    }catch(error){keep(root,error);}
    finally{lock?.close();}
  }
  return result;
}
