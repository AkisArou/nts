// A run's scratch has one authenticated lifetime, including after SIGKILL.
// Acquisition and close check the same physical, owned receipt parent and
// its direct tmp child. Mode 0700 on tmp protects it from other UIDs; the
// parent cannot be group- or world-writable for the private path to qualify.
// Same-UID access follows the launcher's cwd, environment and descriptor
// handoff into its unit and the managed hierarchy it starts.
//
// Who can hold a private tmp at close is decided from the run's ownership,
// never from where the closer runs. The run hands the path only to its owner
// unit and the units its receipt records before each launch; cgroup
// membership survives fork, and only the user manager moves a process. So a
// process inside those units' cgroups, or below a cgroup named like one of
// them (a collected unit can leave a process behind), may hold it, and when
// its links are unreadable it refuses. An unreadable same-UID process
// elsewhere was never handed the path by the run and does not keep tmp.
// That exemption does not protect a process outside the run that learned the
// path another way, such as from a log. The cost is bounded: tmp is the ended
// run's private scratch, never shared state. Readable processes are still
// judged by their cwd, executable and descriptors wherever they run. A tmp
// that is no longer private gets the strict scan instead: every same-UID
// process with a denied link refuses, in any cgroup, terminal scopes included.
// The pool and reclamation rule for non-nts cgroups never applies here.
import {createHash,randomUUID} from 'node:crypto';
import {appendFileSync,closeSync,constants,existsSync,fchmodSync,fstatSync,fsyncSync,lstatSync,mkdirSync,mkdtempSync,openSync,readFileSync,readdirSync,readSync,renameSync,writeFileSync,writeSync} from 'node:fs';
import {dirname,join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {StringDecoder} from 'node:string_decoder';
import {durableRecord} from './durable-record.ts';
import {assertRunTemporary,assertRunTemporaryOpen,discardRunTemporary,removable,runTemporaryImageRoots,type RunTemporary} from './run-temporary.ts';
import {hostObservations,HOST_OBSERVATIONS,type HostObservations,type UnitOwnershipObservation} from './host-observations.ts';
import {hostEnvironment} from './host-environment.ts';
import {infrastructureProbe,type InfrastructureProbe} from './infrastructure-probe.ts';
import {assertNoObservedProcessUsers,type TreeProcessScope} from '../landing/tree-users.ts';
import {assertNoUnitUsers,assertUnitTreeUnused,type UnitTreeOwnership} from './disk-reclamation.ts';
import {processIdentity} from '../landing/lock.ts';
import {lockStateFile} from './state-file.ts';
import {ownUnit,requireOwnUnit,requirePlacement} from './scopes/bound-slice.ts';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {acquireTemporaryPlacement,observeTemporaryUnit,temporaryOwnerGroup} from './run-temporary-placement.ts';
import {RUN_DIAGNOSTIC_BYTES,RUN_DIAGNOSTIC_FILES,TOKEN,diagnosticPath,diagnosticShape,diagnosticStagePrefix,identity,readReceipt,sameTemporary,sliceName,type Diagnostics,type Receipt,type TemporaryDisposition} from './run-temporary-receipt.ts';

export type {TemporaryDisposition} from './run-temporary-receipt.ts';
type DiagnosticCheckpoint=(phase:'copying'|'prepared'|'published',directory:string)=>void;
const ENTRY=new URL('./run-temporary-lifetime.ts',import.meta.url);

function privateTemporary(temporary:RunTemporary):boolean{
  return temporary.path===join(temporary.parent,'tmp')&&
    (lstatSync(temporary.parent).mode&0o022)===0&&(lstatSync(temporary.path).mode&0o7777)===0o700;
}
/** The running gate may acquire the old landing service's entire prepared
 * root by identity, including any scratch. This explicit handoff is never
 * historical discovery. Remove it once the landing service runs the #841
 * launcher and no pre-lifetime landing service can hand the direct runner
 * a prepared root, proving both facts at deletion (follow-up #1009). */
export function adoptPreparedRunTemporary(temporary:RunTemporary,run:string,home:string):RunTemporary&{creation:NonNullable<RunTemporary['creation']>}{
  assertRunTemporaryOpen(run,home);assertRunTemporary(temporary,home);
  if(temporary.creation)throw Error('run temporary already has creation authority: '+temporary.path);
  if(temporary.path!==join(resolve(run),'tmp')||temporary.parent!==resolve(run))throw Error('prepared run temporary path differs from its run: '+temporary.path);
  const parent=identity(temporary.parent);
  const receipt=readdirSync(parent.path).sort().find(name=>name.startsWith('temporary-owner-'));
  if(receipt)throw Error('prepared run temporary already has a lifetime receipt: '+join(parent.path,receipt));
  if((lstatSync(parent.path).mode&0o022)!==0)throw Error('prepared run temporary parent is writable by other users: '+parent.path);
  const fd=openSync(temporary.path,constants.O_RDONLY|constants.O_DIRECTORY|constants.O_NOFOLLOW);
  try{
    const stat=fstatSync(fd);
    if(stat.dev!==temporary.dev||stat.ino!==temporary.ino||stat.uid!==temporary.uid)
      throw Error('prepared run temporary identity changed: '+run);
    fchmodSync(fd,0o700);
  }finally{closeSync(fd);}
  assertRunTemporary(temporary,home);
  if(JSON.stringify(identity(temporary.parent))!==JSON.stringify(parent))throw Error('prepared run temporary parent identity changed: '+run);
  if(!privateTemporary(temporary))throw Error('prepared run temporary is not private: '+run);
  return {...temporary,creation:{token:randomUUID(),parentDev:parent.dev,parentIno:parent.ino}};
}
function control(args:string[]):string{
  return infrastructureProbe({purpose:'run temporary lifetime',command:'systemctl',args:['--user',...args]}).stdout.trim();
}
function syncDirectory(path:string):void{
  const fd=openSync(path,'r');try{fsyncSync(fd);}finally{closeSync(fd);}
}
function verifyDiagnosticPublication(r:Receipt,at:string):Diagnostics{
  const d=r.diagnostics!,actual=identity(at),manifest=join(at,'manifest.json'),info=lstatSync(manifest);
  if(actual.dev!==d.directory.dev||actual.ino!==d.directory.ino||actual.uid!==d.directory.uid||
    !info.isFile()||info.isSymbolicLink()||info.nlink!==1||info.uid!==r.parent.uid||
    createHash('sha256').update(readFileSync(manifest)).digest('hex')!==d.manifest_sha256)
    throw Error('diagnostic publication was replaced: '+at);
  return d.result;
}
function publishDiagnostics(r:Receipt,home:string):Diagnostics{
  const d=r.diagnostics!,path=d.result.path;sameTemporary(r,home);
  if(lstatSync(path,{throwIfNoEntry:false})){
    verifyDiagnosticPublication(r,path);
    if(lstatSync(d.stage,{throwIfNoEntry:false}))throw Error('diagnostic publication has both staged and published roots: '+r.run);
    return d.result;
  }
  verifyDiagnosticPublication(r,d.stage);sameTemporary(r,home);renameSync(d.stage,path);
  syncDirectory(r.run);syncDirectory(r.temporary.path);return verifyDiagnosticPublication(r,path);
}
/** The step logs are the reference inventory, including a child which died
 * before its producer could publish a separate retention record. Keep their
 * referenced top-level artifacts ahead of unreferenced scratch. Read bounded
 * chunks; a filesystem component cannot exceed 255 bytes. */
function referencedArtifacts(r:Receipt,log:(line:string)=>void):{roots:Map<string,string[]>;capped:boolean}{
  const references=new Map<string,string[]>(),prefix=r.temporary.path+'/';let capped=false;
  // Match the real component names, including spaces, rather than guessing
  // where a producer's quoted or unquoted path ends.
  const components=readdirSync(r.temporary.path,{encoding:'buffer'}).filter(name=>Buffer.from(name.toString()).equals(name))
    .map(name=>name.toString()).sort((a,b)=>b.length-a.length);
  for(const name of readdirSync(r.run).filter(name=>name.endsWith('.log')).sort()){
    const path=join(r.run,name),s=lstatSync(path);
    if(!s.isFile()||s.isSymbolicLink()||s.uid!==r.parent.uid)continue;
    let fd;try{fd=openSync(path,constants.O_RDONLY|constants.O_NOFOLLOW);}catch(error){
      const code=(error as NodeJS.ErrnoException).code;if(code!=='EACCES'&&code!=='EPERM')throw error;
      log(`gate tmp: diagnostic reference log skipped: run=${r.run} path=${JSON.stringify(path)} reason=${code}`);continue;
    }
    const decoder=new StringDecoder('utf8'),buffer=Buffer.alloc(64*1024);
    let tail='';
    try{
      for(;;){
        const n=readSync(fd,buffer,0,buffer.length,null),text=tail+(n?decoder.write(buffer.subarray(0,n)):decoder.end());
        let at=0;
        while((at=text.indexOf(prefix,at))!==-1){
          const start=at+prefix.length,rest=text.slice(start);
          if(rest.length<256&&n)break;
          const component=components.find(name=>rest.startsWith(name)&&(!rest[name.length]||/[\/\s"'`<>(){}\[\],;:\x00-\x1f]/.test(rest[name.length]!)));
          if(component){
            if(references.has(component)||references.size<RUN_DIAGNOSTIC_FILES){
              const logs=references.get(component)??[];if(!logs.includes(name))logs.push(name);references.set(component,logs);
            }else capped=true;
          }
          at=start+Math.max(component?.length??0,1);
        }
        if(!n)break;
        tail=text.slice(-Math.max(prefix.length+256,512));
      }
    }finally{closeSync(fd);}
  }
  if(capped)log(`gate tmp: diagnostic reference cap hit: run=${r.run} roots=${RUN_DIAGNOSTIC_FILES}`);
  return {roots:references,capped};
}
/** Files are a bounded diagnostic fallback, never a retained dependency image.
 * Relative paths preserve failing inputs, stderr, generated reproducers and any
 * existing core. Symlinks and sockets are never followed. */
function retainDiagnostics(file:string,r:Receipt,home:string,capBytes:number,capFiles:number,log:(line:string)=>void,probe:InfrastructureProbe,checkpoint?:DiagnosticCheckpoint):Diagnostics{
  if(r.diagnostics)return publishDiagnostics(r,home);
  const path=diagnosticPath(r),result:Diagnostics={path,bytes:0,files:0,capped:false,cap_bytes:capBytes,cap_files:capFiles};
  if(!diagnosticShape(result,path))throw Error('invalid diagnostic retention bounds: '+r.run);
  if(lstatSync(path,{throwIfNoEntry:false}))throw Error('unregistered diagnostic publication: '+path);
  const stage=mkdtempSync(join(r.temporary.path,diagnosticStagePrefix(r)));mkdirSync(join(stage,'files'),{mode:0o700});
  checkpoint?.('copying',stage);
  const excluded=runTemporaryImageRoots(r.temporary,home);
  excluded.push(join(r.temporary.path,'.nts-oracle-images-v1'),join(r.temporary.path,TOKEN));
  const skip=new Set(excluded.map(path=>Buffer.from(path).toString('hex'))),root=Buffer.from(r.temporary.path),slash=Buffer.from('/');
  const inventory=referencedArtifacts(r,log),references=inventory.roots,skipped:{path_hex:string;reason:string}[]=[],incomplete=new Set<string>();
  const unreadable=(path:Buffer,error:unknown):boolean=>{
    const code=(error as NodeJS.ErrnoException).code;if(code!=='EACCES'&&code!=='EPERM')return false;
    if(skipped.length<capFiles)skipped.push({path_hex:path.subarray(root.length+1).toString('hex'),reason:code});
    incomplete.add(path.subarray(root.length+1).toString().split('/')[0]!);
    log(`gate tmp: diagnostic skipped: run=${r.run} path=${JSON.stringify(path.toString())} reason=${code}`);return true;
  };
  const walk=(source:Buffer):void=>{
    let names:Buffer[];
    try{names=readdirSync(source,{encoding:'buffer'});}catch(error){if(unreadable(source,error))return;throw error;}
    names.sort((a,b)=>source.equals(root)?Number(references.has(b.toString()))-Number(references.has(a.toString()))||Buffer.compare(a,b):Buffer.compare(a,b));
    for(const name of names){
      // Interrupted attempts are disposable copies inside this authenticated
      // tmp, never source diagnostics and never separately retained evidence.
      if(source.equals(root)&&name.subarray(0,Buffer.byteLength(diagnosticStagePrefix(r))).equals(Buffer.from(diagnosticStagePrefix(r))))continue;
      const from=Buffer.concat([source,slash,name]);
      if(skip.has(from.toString('hex')))continue;
      if(result.files>=capFiles||result.bytes>=capBytes){result.capped=true;incomplete.add(from.subarray(root.length+1).toString().split('/')[0]!);continue;}
      let s;try{s=lstatSync(from);}catch(error){if(unreadable(from,error))continue;throw error;}
      if(s.isSymbolicLink())continue;
      if(s.isDirectory()){walk(from);continue;}
      if(!s.isFile()||s.uid!==r.parent.uid)continue;
      if(s.size>capBytes-result.bytes){result.capped=true;incomplete.add(from.subarray(root.length+1).toString().split('/')[0]!);continue;}
      sameTemporary(r,home);
      let fd;try{fd=openSync(from,constants.O_RDONLY|constants.O_NOFOLLOW);}catch(error){if(unreadable(from,error))continue;throw error;}
      try{
        const actual=fstatSync(fd);
        if(actual.dev!==s.dev||actual.ino!==s.ino||actual.size!==s.size)throw Error('diagnostic changed during close: '+from);
        const to=Buffer.concat([Buffer.from(join(stage,'files')),slash,from.subarray(root.length+1)]);
        mkdirSync(to.subarray(0,to.lastIndexOf(47)),{recursive:true});
        const output=openSync(to,'wx',0o600);
        try{
          const buffer=Buffer.alloc(Math.min(64*1024,s.size));let copied=0;
          while(copied<s.size){
            const n=readSync(fd,buffer,0,Math.min(buffer.length,s.size-copied),null);if(!n)throw Error('diagnostic truncated during close: '+from);
            let written=0;while(written<n){const count=writeSync(output,buffer,written,n-written);if(!count)throw Error('diagnostic write made no progress');written+=count;}
            copied+=n;
          }
          if(fstatSync(fd).size!==s.size)throw Error('diagnostic changed during close: '+from);
          result.bytes+=copied;result.files++;
        }finally{closeSync(output);}
      }finally{closeSync(fd);}
    }
  };
  walk(root);
  // All payload descriptors are closed. One syncfs barrier makes their data
  // and directory entries durable before the manifest and receipt can promise
  // a complete publication, without a journal commit for every copied file.
  probe({purpose:'flush run diagnostic stage',command:'sync',args:['-f','--',stage]});
  const mapped=[...references].map(([name,logs])=>({original:join(r.temporary.path,name),logs,
    retained:existsSync(join(stage,'files',name))?join(path,'files',name):null,
    state:incomplete.has(name)?'partial':existsSync(join(stage,'files',name))?'retained':'not retained'}));
  durableRecord(join(stage,'manifest.json'),{version:1,run:r.run,token:r.token,original_root:r.temporary.path,...result,
    retained:['failing inputs','stderr','reproducers','existing cores'],excluded,skipped,references:mapped,references_capped:inventory.capped,mapping:'original_root/<relative path bytes> -> path/files/<relative path bytes>'});
  r.diagnostics={version:1,stage,directory:identity(stage),manifest_sha256:createHash('sha256').update(readFileSync(join(stage,'manifest.json'))).digest('hex'),result};
  durableRecord(file,r);checkpoint?.('prepared',stage);
  const published=publishDiagnostics(r,home);checkpoint?.('published',published.path);return published;
}
/** The units the receipt records and their cgroups: those recorded at
 * acquisition and each unit's current one from the unit view. A unit the
 * view no longer shows still names its cgroup by its unit name. Read under
 * the receipt's lock, so no launch can add a binding meanwhile. */
function runOwnership(r:Receipt,view:UnitOwnershipObservation):TreeProcessScope{
  const units=[...new Set([r.unit,...(r.placement?.slice?[r.placement.slice.unit]:[]),...(r.bindings??[]).map(row=>row.unit)])];
  const groups=new Set<string>();
  if(r.placement){groups.add(r.placement.group);if(r.placement.slice)groups.add(r.placement.slice.group);}
  for(const unit of units){
    const group=view.kind==='fixed'?view.units.find(row=>row.unit===unit)?.controlGroup:observeTemporaryUnit(unit,'tooling-cleanup').group;
    if(group)groups.add(group);
  }
  return {kind:'private-run-temporary',groups:[...groups],units};
}
/** Shared by the normal drain and the unit's ExecStop. A closed receipt is
 * idempotent only while its tmp remains absent; it never authorizes a new root. */
export function closeRunTemporary(file:string,token:string,home:string,green:boolean,host:HostObservations|undefined,
  options:{backstop?:boolean;capBytes?:number;capFiles?:number;units?:readonly UnitTreeOwnership[];log?:(line:string)=>void;probe?:InfrastructureProbe;checkpoint?:DiagnosticCheckpoint}={}):TemporaryDisposition{
  const unlock=lockStateFile(file);if(!unlock)throw Error('run temporary receipt stayed locked: '+file);
  try{
    const r=readReceipt(file,token),log=options.log??(line=>{appendFileSync(join(r.run,'temporary.log'),line+'\n');process.stderr.write(line+'\n');});
    if(r.closed){if(lstatSync(r.temporary.path,{throwIfNoEntry:false}))throw Error('closed run temporary is present again: '+r.run);return r.closed;}
    if(options.backstop){
      if(ownUnit()!==r.backstop)throw Error('run temporary backstop unit mismatch: '+r.run);
      const {invocation,state}=observeTemporaryUnit(r.unit,'tooling-cleanup');
      if(invocation&&invocation!==r.invocation)throw Error('run temporary owner unit invocation changed: '+r.run);
      if(!['inactive','failed'].includes(state))throw Error('run temporary owner unit has not ended: '+r.run+'; '+r.unit+' '+state);
      const pid=Number(r.owner.split(' ')[1]);
      if(processIdentity(pid)===r.owner)throw Error('run temporary owner is still alive: '+r.run);
    }
    if(!lstatSync(r.temporary.path,{throwIfNoEntry:false})){
      const diagnostics=r.diagnostics?verifyDiagnosticPublication(r,r.diagnostics.result.path):undefined;
      const closed:TemporaryDisposition={path:r.temporary.path,state:'already absent',bytes:0,run:r.run,...(r.temporary.enclosing?{enclosing:r.temporary.enclosing.path}:{}),...(diagnostics?{diagnostics}:{})};
      durableRecord(file,{...r,closed});return closed;
    }
    sameTemporary(r,home);
    host??=hostObservations();
    const processUsers:HostObservations['processUsers']=roots=>{
      const reading=host!.processUsers(roots,privateTemporary(r.temporary)?runOwnership(r,host!.unitUsers()):{kind:'strict-run-temporary'});
      for(const row of reading.outsideRun??[]){
        log(`gate tmp: excluded unreadable pid ${row.pid} ${JSON.stringify(row.command)} outside the run's cgroups; birth ${row.birth}; cgroup ${row.group}; denied ${JSON.stringify(row.denied)}`);
      }
      return reading;
    };
    const assertUnused=()=>{
      assertNoObservedProcessUsers(processUsers([r.temporary.path]));
      if(options.units)for(const unit of options.units)assertUnitTreeUnused([r.temporary.path],unit);
      else{
        const units=host!.unitUsers();
        if(units.kind==='live')assertNoUnitUsers([r.temporary.path]);
        else for(const unit of units.units)assertUnitTreeUnused([r.temporary.path],unit);
      }
    };
    assertUnused();
    const diagnostics=green&&!r.diagnostics?undefined:retainDiagnostics(file,r,home,options.capBytes??RUN_DIAGNOSTIC_BYTES,options.capFiles??RUN_DIAGNOSTIC_FILES,log,options.probe??infrastructureProbe,options.checkpoint);
    if(diagnostics)log(`gate tmp: diagnostic references: run=${r.run} manifest=${join(diagnostics.path,'manifest.json')}`);
    if(diagnostics?.capped)log(`gate tmp: diagnostic cap hit: run=${r.run} bytes=${diagnostics.bytes} files=${diagnostics.files} cap_bytes=${diagnostics.cap_bytes} cap_files=${diagnostics.cap_files}`);
    sameTemporary(r,home);
    assertUnused();
    removable(r.temporary.path);
    const bytes=host.allocatedBytes(r.temporary.path);if(!Number.isSafeInteger(bytes)||bytes<0)throw Error('invalid run temporary bytes: '+r.run);
    sameTemporary(r,home);assertUnused();
    log(`gate tmp: removing run=${r.run} path=${r.temporary.path} bytes=${bytes}`);
    discardRunTemporary(r.temporary,home,{processUsers});
    const closed:TemporaryDisposition={path:r.temporary.path,state:green?'removed after green':'removed after red',bytes,run:r.run,...(r.temporary.enclosing?{enclosing:r.temporary.enclosing.path}:{}),...(diagnostics?{diagnostics}:{})};
    durableRecord(file,{...r,closed});
    log(`gate tmp: removed run=${r.run} path=${r.temporary.path} bytes=${bytes}`);return closed;
  }finally{unlock();}
}

/**
 * Where the backstop runs: in its owner unit's own slice, as the manager
 * places that unit, whether a service or a scope. Whoever stops that slice
 * then stops the owner first (Before=) and waits for the backstop's
 * ExecStopPost, so nothing a run started outlives its slice's stop (#1586).
 * In app.slice, before, a normal close's --no-block disarm still ran it after
 * the owner's launcher had stopped everything and removed the run's scratch.
 * An owner the manager names no slice for keeps the manager's default
 * placement. A named slice is checked like any joined slice (#1369).
 */
export function backstopSliceProperties(slice:string,place:(slice:string)=>void=at=>{requirePlacement(at,'join');}):string[][]{
  if(!slice)return [];
  if(!sliceName.test(slice))throw Error('run temporary owner slice is not a slice unit name: '+JSON.stringify(slice));
  place(slice);
  return [['Slice','s',slice]];
}
/** Arm before starting work. Nested launchers borrow exactly this token; the
 * creator owns disarming, and every borrower can join the same guarded close. */
export function ownRunTemporary(temporary:RunTemporary,env:NodeJS.ProcessEnv,host:HostObservations){
  const home=env.HOME!;assertRunTemporary(temporary,home);
  if(!temporary.creation)throw Error('run temporary was not created for this lifetime: '+temporary.path);
  const file=join(temporary.parent,'temporary-owner-'+temporary.creation.token+'.json');
  let r:Receipt,created=false;
  if(existsSync(file)&&!readReceipt(file).closed){r=readReceipt(file);sameTemporary(r,home);
    if(r.temporary.dev!==temporary.dev||r.temporary.ino!==temporary.ino)throw Error('run temporary handoff changed: '+file);
    if(processIdentity(Number(r.owner.split(' ')[1]))!==r.owner)throw Error('run temporary owner has ended: '+file);
  }else{
    const unit=requireOwnUnit(),owner=processIdentity(process.pid);if(!owner)throw Error('run temporary owner identity unavailable');
    const parent=identity(temporary.parent),creation=temporary.creation;
    if(!creation||creation.parentDev!==parent.dev||creation.parentIno!==parent.ino)throw Error('run temporary was not created for this lifetime: '+temporary.path);
    const shown=observeTemporaryUnit(unit),ownerPlacement=acquireTemporaryPlacement(unit,shown,temporaryOwnerGroup(process.pid));
    const token=creation.token,invocation=shown.invocation,placement=backstopSliceProperties(shown.slice);
    const backstop=`nts-tmp${token.replaceAll('-','')}.service`;
    r={version:1,token,run:temporary.parent,temporary,parent,owner,unit,invocation,placement:ownerPlacement,backstop,
      bindings:[{unit:backstop,boundTo:unit,...(shown.slice?{slice:shown.slice}:{})}]};
    writeFileSync(join(temporary.path,TOKEN),token,{flag:'wx',mode:0o400});durableRecord(file,r);readReceipt(file,token);
    const args=[process.execPath,fileURLToPath(ENTRY),file,token,home],environment=Object.entries(hostEnvironment(env)).flatMap(([key,value])=>value===undefined?[]:[key+'='+value]);
    if(env[HOST_OBSERVATIONS])environment.push(HOST_OBSERVATIONS+'='+env[HOST_OBSERVATIONS]);
    const properties=[...placement,['Type','s','oneshot'],['RemainAfterExit','b','true'],['CollectMode','s','inactive-or-failed'],
      ['BindsTo','as','1',unit],['Before','as','1',unit],['LimitCORE','t','0'],['Nice','i','19'],['CPUWeight','t','20'],
      ['TimeoutStopUSec','t','300000000'],['WorkingDirectory','s',dirname(fileURLToPath(ENTRY))],['Environment','as',String(environment.length),...environment],
      ['ExecStart','a(sasb)','1','/usr/bin/true','1','/usr/bin/true','false'],
      ['ExecStopPost','a(sasb)','1',process.execPath,String(args.length),...args,'false']];
    try{
      infrastructureProbe({purpose:'arm run temporary backstop',command:'busctl',args:['--user','call','org.freedesktop.systemd1','/org/freedesktop/systemd1',
        'org.freedesktop.systemd1.Manager','StartTransientUnit','ssa(sv)a(sa(sv))',r.backstop,'fail',String(properties.length),...properties.flat(),'0']});
      // StartTransientUnit returns a job, not activation completion. Work must
      // not reach readiness while a forced stop could still cancel that job.
      control(['start',r.backstop]);
      if(control(['show',r.backstop,'--property=ActiveState','--value'])!=='active')throw Error('run temporary backstop did not activate: '+r.run);
    }catch(primary){
      try{closeRunTemporary(file,token,home,false,host);control(['stop','--no-block',r.backstop]);}
      catch(cleanup){throw new AggregateError([primary,cleanup],'run temporary backstop setup and cleanup failed');}
      throw primary;
    }
    created=true;
  }
  return {file,token:r.token,close(green:boolean){
    const result=closeRunTemporary(file,r.token,home,green,host,{log:line=>appendFileSync(join(r.run,'temporary.log'),line+'\n')});
    if(created)control(['stop','--no-block',r.backstop]);return result;
  }};
}

runAsCommand(import.meta.url,()=>{
  const [file,token,home]=process.argv.slice(2);
  if(!file||!token||!home)throw Error('run temporary backstop needs receipt, token and home');
  if(!lstatSync(file,{throwIfNoEntry:false})&&!lstatSync(join(dirname(file),'tmp'),{throwIfNoEntry:false})){
    process.stderr.write('gate tmp: backstop has no remaining temporary: run='+dirname(file)+'\n');return;
  }
  closeRunTemporary(file,token,home,false,undefined,{backstop:true});
});
