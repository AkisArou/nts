// One ordered teardown for a fixture that runs gate work in a slice of its
// own (#1586). The slice is the complete owner of what the fixture started,
// including each run temporary's backstop, so the teardown observes that
// slice and the backstops its runs armed, never the host's /proc.
import {existsSync,readFileSync,readdirSync,rmSync} from 'node:fs';
import {join} from 'node:path';
import {removable} from './run-temporary.ts';
import {testUserManager} from './test-unit.ts';
import {stopToolingSlice} from './tooling-slice.ts';
import {UserManagerError,type UserManagerResult,type UserManagerSpawn} from './user-manager.ts';

type Teardown={
  env:()=>NodeJS.ProcessEnv|undefined;
  /** The fixture's slice, once started; undefined if it never was. */
  slice:()=>string|undefined;
  /** Units to stop before the slice, in order. */
  units?:()=>readonly string[];
  /** Run directories whose `temporary-owner-*.json` receipts name backstops. */
  runs:()=>readonly string[];
  /** Settles once the fixture's own launch clients have ended. */
  joins?:()=>readonly Promise<unknown>[];
  scratch:string;
  /** The user manager's systemctl, as the fixture's tests answer it; the real one by default. */
  systemctl?:(args:readonly string[],env:NodeJS.ProcessEnv|undefined)=>UserManagerResult;
  /** The slice stop's spawn, for the same tests. */
  spawn?:UserManagerSpawn;
};

/** The backstops the receipts in `runs` armed, by unit name. */
export function armedBackstops(runs:readonly string[]):string[]{
  return runs.flatMap(run=>!existsSync(run)?[]:readdirSync(run)
    .filter(name=>/^temporary-owner-[a-f0-9-]{36}\.json$/.test(name))
    .map(name=>(JSON.parse(readFileSync(join(run,name),'utf8')) as {backstop:string}).backstop));
}

const ENDED=['inactive','failed'];

/**
 * The teardown's outcome as one error. Unanswered user-manager calls alone
 * stay the host-state fault they are, so the tooling runner holds the file
 * rather than counting a completed failure (completedHostFault); every other
 * diagnostic is kept in the message. Any other failure makes it a failure.
 */
export function teardownFailure(failures:readonly unknown[],note?:string):unknown{
  const [first]=failures;
  if(first===undefined)return note===undefined?undefined:Error(note);
  const text=failures.map(String).join('; ')+(note===undefined?'':`; ${note}`);
  if(failures.every(failure=>failure instanceof UserManagerError))
    return failures.length===1&&note===undefined?first:(first as UserManagerError).within(`fixture teardown met the user manager unanswered ${failures.length} time(s) (${text})`);
  if(failures.length===1&&note===undefined)return first;
  return new AggregateError(failures,text);
}

/**
 * Stop the units, then the slice; confirm the slice has ended; only once that
 * owner stop is confirmed, join the launch clients and confirm every armed
 * backstop has ended, stopping (and so draining) one still running after its
 * owner; only once departure is confirmed, restore
 * write permission (a run's diagnostics may hold a mode-000 directory) and
 * remove the scratch. Every step runs whatever an earlier one did, a later
 * failure is appended to the first, and an unconfirmed departure keeps the
 * scratch, named. Idempotent: a second call returns the first's outcome, so
 * the fixture may also call it before the test ends.
 */
export function ownedSliceTeardown(options:Teardown):()=>Promise<void>{
  let done:Promise<void>|undefined;
  const systemctl=options.systemctl??((args,env)=>testUserManager('systemctl',args,env?{env}:{}));
  return ()=>done??=(async()=>{
    const failures:unknown[]=[];
    let departed=true;
    const step=async(what:string,run:()=>unknown):Promise<boolean>=>{
      try{await run();return true;}
      catch(error){failures.push(error instanceof Error?Object.assign(error,{message:`${what}: ${error.message}`}):Error(`${what}: ${String(error)}`));return false;}
    };
    const env=options.env(),slice=options.slice();
    const state=(unit:string)=>{
      const shown=systemctl(['show',unit,'--property=ActiveState','--value'],env);
      if(shown.status!==0)throw Error(`${unit}: the user manager gave no state: ${shown.stderr.trim()}`);
      return shown.stdout.trim();
    };
    let stopsAnswered=true;
    for(const unit of options.units?.()??[])if(!await step(`stopping ${unit}`,()=>{systemctl(['stop',unit],env);}))stopsAnswered=false;
    if(slice!==undefined)stopsAnswered=await step(`stopping ${slice}`,()=>{stopToolingSlice(slice,options.spawn);});
    // The owners' stop is confirmed only by an answered stop and an inactive
    // slice. An unconfirmed stop is terminal: a launch client whose units may
    // still run need never end, so it is not joined, nothing more is asserted
    // or stopped, and the scratch stays. A lost stop reply with the slice
    // still going is the manager's fault alone, reported with the slice's
    // last observed state.
    let ownerGone=stopsAnswered,lastSeen:string|undefined;
    if(slice!==undefined){
      if(!await step(`${slice} after its stop`,()=>{lastSeen=state(slice);}))ownerGone=false;
      else if(lastSeen!=='inactive'){
        if(stopsAnswered)failures.push(Error(`${slice} after its stop: still ${lastSeen}`));
        ownerGone=false;
      }
    }
    if(ownerGone)await step('joining launch clients',()=>Promise.allSettled(options.joins?.()??[]));
    else departed=false;
    let backstops:string[]=[];
    if(ownerGone&&!await step('reading armed backstops',()=>{backstops=armedBackstops(options.runs());}))departed=false;
    for(const unit of backstops){
      let now:string|undefined;
      if(!await step(`${unit} after the stops`,()=>{now=state(unit);}))departed=false;
      else if(!ENDED.includes(now!)){
        // The ordering failure stands; the backstop still drains before its
        // scratch goes, so the failure is not compounded by a half-removed tree.
        failures.push(Error(`armed backstop after the stops: ${unit} is still ${now}`));
        await step(`draining ${unit}`,()=>{systemctl(['stop',unit],env);});
        if(!await step(`${unit} after its drain`,()=>{const after=state(unit);if(!ENDED.includes(after))throw Error(`still ${after}`);}))departed=false;
      }
    }
    if(departed)await step(`removing ${options.scratch}`,()=>{if(existsSync(options.scratch)){removable(options.scratch);rmSync(options.scratch,{recursive:true,force:true});}});
    const seen=slice!==undefined&&lastSeen!==undefined&&!ownerGone?` (${slice} last seen ${lastSeen})`:'';
    const failure=teardownFailure(failures,departed?undefined:`kept ${options.scratch}: the fixture's units were not confirmed gone${seen}`);
    if(failure!==undefined)throw failure;
  })();
}

type AfterHooks={after(fn:()=>void|Promise<void>):void};
const registered=new WeakMap<AfterHooks,(()=>Promise<void>)[]>();
/**
 * Register `teardown` on test `t`. A test may own several fixtures; they
 * share one after hook, which runs every teardown whatever an earlier one
 * did and then reports their failures together (teardownFailure), so one
 * fixture's failure never leaves another's slice and scratch behind. A
 * second hook would never run once the first threw.
 */
export function registerOwnedTeardown(t:AfterHooks,teardown:()=>Promise<void>):void{
  let teardowns=registered.get(t);
  if(!teardowns){
    const owned:(()=>Promise<void>)[]=[];teardowns=owned;registered.set(t,owned);
    t.after(async()=>{
      const failures:unknown[]=[];
      for(const run of [...owned].reverse())await run().catch((error:unknown)=>{failures.push(error);});
      const failure=teardownFailure(failures);
      if(failure!==undefined)throw failure;
    });
  }
  teardowns.push(teardown);
}

