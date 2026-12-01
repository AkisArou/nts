import {CARGO_OWNER} from './cargo.ts';
// Every Rust test build uses this owner, including rustdoc and shell callers.
// Cargo's JSON reports prove the files came from the selected profile; the
// manifest and environment checks also cover settings absent from that report.
import {spawn} from 'node:child_process';
import {createHash} from 'node:crypto';
import {accessSync,constants,readFileSync,realpathSync,statSync} from 'node:fs';
import {basename,dirname,isAbsolute,join,relative,resolve,sep} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {ToolingInstrumentError,publishToolingFailure} from './step-result.ts';
import {completeBuild} from './build-completion.ts';
import {DiskCapacity} from './disk-capacity.ts';
import {ENVIRONMENT_CONTEXT,assertSealedOracleRun} from '../differential/oracle-seal/main.ts';
import {durableRecord} from './durable-record.ts';
import {ownedProcessGroup} from './process-group.ts';
import {registerCommandCloser} from '../differential/command-entry/main.ts';
import {canonicalLocation} from './source-containment.ts';
import {assignOwnedValues} from './environment-values.ts';
import {binaryBundleIdentity,gateBinaryPinRoot,pinBinaries,type BinaryPin,type PinTiming} from './binary-pins.ts';
import {cargoArtifactVerifier,compilerArtifact,type CompilerArtifact} from './cargo-artifact-receipts.ts';

export const TEST_PROFILE='nts-dev';
export const TEST_INCREMENTAL='1';
export const TEST_PROFILE_MANIFEST=fileURLToPath(new URL('../../Cargo.toml',import.meta.url));
export const TEST_ROUTES=['workspace','inner','frontend','doctests','doctests-build'] as const;
export type TestRoute=typeof TEST_ROUTES[number];
export type TestInvocation={route:TestRoute;args:string[];env:NodeJS.ProcessEnv;cwd:string;profileDirectory:string;targetDirectory:string};
function fail(why:string):never {throw new ToolingInstrumentError('tooling-setup','Rust test profile: '+why);}
const fields={inherits:'"release"',debug:'0',incremental:'true',lto:'false','codegen-units':'16','overflow-checks':'true','debug-assertions':'true'} as const;

export function assertTestProfileManifest(source:string):void {
  const section=source.split(/(?=^\[)/m).find(part=>part.startsWith('[profile.'+TEST_PROFILE+']\n'));
  if(!section)fail('manifest has no '+TEST_PROFILE+' profile');
  for(const [name,value] of Object.entries(fields)){
    const matches=[...section.matchAll(new RegExp('^'+name+'\\s*=\\s*([^#\\n]+)','gm'))];
    if(matches.length!==1||matches[0]?.[1]?.trim()!==value)fail('manifest '+TEST_PROFILE+'.'+name+' must be '+value);
  }
}

/** Refuse caller policy before constructing a command, rather than silently
 * replacing it and letting an experiment masquerade as the shared route. */
export function assertTestInvocation(invocation:TestInvocation):void {
  const {args,env}=invocation,stop=args.indexOf('--'),cargo=stop<0?args:args.slice(0,stop);
  if(cargo[0]!=='test'||cargo.filter(arg=>arg==='--profile').length!==1||cargo[cargo.indexOf('--profile')+1]!==TEST_PROFILE
      ||cargo.some(arg=>arg==='--release'||arg==='-r'||arg.startsWith('--profile=')))fail(invocation.route+' must build with --profile '+TEST_PROFILE);
  if(cargo.some(arg=>/^--(?:config|manifest-path|target-dir)(?:=|$)/.test(arg)))fail(invocation.route+' cannot replace the owned manifest, target or profile configuration');
  if(!cargo.includes('--no-fail-fast')||!cargo.includes('--message-format=json'))fail(invocation.route+' lost failure or artifact evidence');
  if(env.CARGO_INCREMENTAL!==TEST_INCREMENTAL)fail(invocation.route+' requires CARGO_INCREMENTAL='+TEST_INCREMENTAL);
  if(env.NTS_TEST_PROFILE!==undefined&&env.NTS_TEST_PROFILE!==TEST_PROFILE)fail('NTS_TEST_PROFILE must be '+TEST_PROFILE);
  for(const name of ['RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS'])if(env[name])fail('conflicting '+name+' overrides the test build');
  for(const [name,value] of Object.entries(env))if(name.startsWith('CARGO_PROFILE_NTS_DEV_')&&value!==undefined){
    const field=name.slice('CARGO_PROFILE_NTS_DEV_'.length).toLowerCase().replaceAll('_','-');
    if(!(field in fields)||value!==fields[field as keyof typeof fields].replaceAll('"',''))fail('conflicting '+name+'='+value);
  }
}

export function testInvocation(route:TestRoute,selection:readonly string[]=[],environment:NodeJS.ProcessEnv=process.env,cwd=process.cwd()):TestInvocation {
  if(!TEST_ROUTES.includes(route))fail('unknown route '+String(route));
  if(environment.CARGO_INCREMENTAL!==undefined&&environment.CARGO_INCREMENTAL!==TEST_INCREMENTAL)fail(route+' requires CARGO_INCREMENTAL='+TEST_INCREMENTAL);
  const env:NodeJS.ProcessEnv={...environment,CARGO_INCREMENTAL:TEST_INCREMENTAL,NTS_CHECKERS:'1'};
  // Doc examples compile against libraries and never run the compiler, so the
  // doctests step needs no build (step-table.mjs). Withholding the compiler
  // keeps that true: an example that reached for it fails by name instead of
  // running a binary left by an earlier commit.
  if(route==='doctests'||route==='doctests-build'){delete env.NTS_BIN;delete env.NTS_SUITE_BIN;}
  let chosen:string[];
  if(route==='workspace')chosen=['--workspace',...selection];
  else if(route==='frontend'){
    if(selection.length)fail('frontend route takes no arguments');
    chosen=['-p','nts-frontend-ts','--test','integration','--jobs','4','--','native_invariants::','--ignored','--test-threads=1'];
  }else if(route==='doctests'||route==='doctests-build'){
    if(selection.length)fail('doctests selects crates through NTS_DOCTEST_CRATES');
    const crates=(env.NTS_DOCTEST_CRATES??'').trim().split(/\s+/).filter(Boolean);
    if(crates.some(name=>!/^[A-Za-z0-9_-]+$/.test(name)))fail('invalid NTS_DOCTEST_CRATES');
    chosen=['--doc',...(crates.length?[...new Set(crates)].flatMap(name=>['-p',name]):['--workspace'])];
    if(route==='doctests-build')chosen.push('--','--list');
  }else chosen=[...selection];
  const args=['test','--profile',TEST_PROFILE,'--no-fail-fast','--message-format=json',...chosen];
  const targetAt=args.indexOf('--target'),target=targetAt<0?env.CARGO_BUILD_TARGET:args[targetAt+1];
  const targetDirectory=resolve(cwd,env.CARGO_TARGET_DIR??'target');
  const invocation={route,args,env,cwd,targetDirectory,profileDirectory:resolve(targetDirectory,target??'',TEST_PROFILE)};
  assertTestInvocation(invocation);
  return invocation;
}

/** Without a gate build or an explicit compiler, workspace tests drive the
 * binary that their own Cargo invocation builds before replay.
 */
export function workspaceTestStep(name:string):boolean {
  return name==='tests'||name==='rust-inputs';
}
export function workspaceTestCompiler(steps:readonly {readonly name:string;readonly nts?:boolean}[],env:NodeJS.ProcessEnv,cwd:string,experiments:readonly {name:string}[],target=env.CARGO_TARGET_DIR):string|undefined {
  if(experiments.some(entry=>entry.name==='NTS_BIN')||steps.some(step=>step.name==='build'||step.nts)||!steps.some(step=>workspaceTestStep(step.name)))return undefined;
  const {profileDirectory}=testInvocation('workspace',[],{...env,CARGO_TARGET_DIR:target},cwd);
  const compiler=resolve(profileDirectory,'nts');
  try{
    if(env.NTS_BIN===undefined||canonicalLocation(resolve(cwd,env.NTS_BIN))===canonicalLocation(compiler))return compiler;
  }catch(error){fail('tooling/gate/test-profile.ts cannot resolve workspace NTS_BIN '+compiler+': '+String(error));}
  return undefined;
}

type WorkspaceCompiler = { path:string; sha256:string };

/** A successful Cargo build must report its normal binary at the owned path. */
function workspaceCompilerEvidence(invocation:TestInvocation,artifacts:readonly unknown[]):WorkspaceCompiler {
  const compiler=resolve(invocation.profileDirectory,'nts');
  try{
    const path=realpathSync(compiler);
    if(!artifacts.some(row=>{
      const artifact=row as {executable?:unknown;profile?:{test?:unknown};target?:{name?:unknown;kind?:unknown}};
      return artifact.profile?.test===false&&artifact.target?.name==='nts'&&Array.isArray(artifact.target.kind)
        &&artifact.target.kind.includes('bin')&&typeof artifact.executable==='string'
        &&canonicalLocation(artifact.executable)===path;
    }))throw Error('Cargo did not report the workspace NTS_BIN');
    accessSync(path,constants.X_OK);
    return {path,sha256:createHash('sha256').update(readFileSync(path)).digest('hex')};
  }catch(error){fail('tooling/gate/test-profile.ts cannot bind the workspace NTS_BIN at '+compiler+': '+String(error));}
}

/** Retain the compiler proved by Cargo after its replay and scratch have drained. */
export function pinWorkspaceTestCompiler(invocation:TestInvocation,receipt:string) {
  const compiler=resolve(invocation.profileDirectory,'nts');
  try{
    const evidence=JSON.parse(readFileSync(receipt,'utf8')) as {version?:unknown;status?:unknown;buildFinished?:unknown;workspaceCompiler?:WorkspaceCompiler};
    if(evidence.version!==2||evidence.status!==0||evidence.buildFinished!==true)throw Error('incomplete Cargo artifact receipt');
    const observed=evidence.workspaceCompiler;
    if(!observed||observed.path!==realpathSync(compiler))throw Error('Cargo receipt does not name this compiler');
    return pinBinaries({root:gateBinaryPinRoot(invocation.env),hash:observed.sha256,
      run:invocation.env.NTS_GATE_RUN_DIR??dirname(receipt),binaries:{nts:observed.path}});
  }catch(error){fail('tooling/gate/test-profile.ts cannot pin workspace NTS_BIN at '+compiler+': '+String(error));}
}

type WorkspacePinIdentity=WorkspaceCompiler&{pinned:string;pin_lock:PinTiming;bundle:{sha256:string;members:Record<string,string>}};
const digest=/^[0-9a-f]{64}$/;
function workspacePinReceipt(run:string,step:string):string {
  if(!workspaceTestStep(step))fail('no workspace test compiler receipt for '+step);
  return join(run,step+'.workspace-compiler.json');
}

/** The pin's owner reports what replay uses before handing it to any reader. */
export function publishWorkspaceTestPin(run:string,step:string,invocation:TestInvocation,pin:BinaryPin):void {
  const identity={path:resolve(invocation.profileDirectory,'nts'),sha256:pin.members.nts!,pinned:pin.paths.nts!,
    pin_lock:pin.timing,bundle:{sha256:pin.bundleSha256,members:pin.members}} satisfies WorkspacePinIdentity;
  durableRecord(workspacePinReceipt(run,step),{version:1,identity});
}

export function readWorkspaceTestPin(run:string,step:string,compiler:string):WorkspacePinIdentity {
  const receipt=workspacePinReceipt(run,step);
  try{
    const row=JSON.parse(readFileSync(receipt,'utf8')) as {version?:unknown;identity?:WorkspacePinIdentity};
    const pin=row.identity;
    if(row.version!==1||!pin||pin.path!==compiler||typeof pin.sha256!=='string'||!digest.test(pin.sha256)
      ||typeof pin.pinned!=='string'||!isAbsolute(pin.pinned)||basename(pin.pinned)!=='nts'
      ||!pin.bundle||typeof pin.bundle.sha256!=='string'||!digest.test(pin.bundle.sha256)||basename(dirname(pin.pinned))!==pin.bundle.sha256
      ||pin.bundle.members?.nts!==pin.sha256||Object.keys(pin.bundle.members).length!==1
      ||!pin.pin_lock||![pin.pin_lock.waitMs,pin.pin_lock.heldMs].every(ms=>Number.isFinite(ms)&&ms>=0))throw Error('invalid identity for '+compiler);
    if(binaryBundleIdentity(pin.bundle.members).sha256!==pin.bundle.sha256)throw Error('bundle digest disagrees with its members');
    return pin;
  }catch(error){fail('workspace test compiler receipt for '+step+' at '+receipt+': '+String(error));}
}

/** Every compiler artifact, including a doctest's input library, belongs below
 * the selected profile. A false test flag cannot hide a wrong-profile file. */
export function assertTestArtifact(invocation:TestInvocation,value:unknown):boolean {
  if(!value||typeof value!=='object')return false;
  const row=value as {reason?:unknown;filenames?:unknown;executable?:unknown;profile?:{debuginfo?:unknown;test?:unknown}};
  if(row.reason!=='compiler-artifact')return false;
  if(!Array.isArray(row.filenames)||!row.filenames.length||row.filenames.some(file=>typeof file!=='string'))fail('invalid compiler-artifact filenames');
  for(const file of [...row.filenames,...(typeof row.executable==='string'?[row.executable]:[])]){
    const part=relative(invocation.profileDirectory,resolve(invocation.cwd,file as string));
    if(isAbsolute(part)||part==='..'||part.startsWith('..'+sep))fail(invocation.route+' artifact outside '+invocation.profileDirectory+': '+String(file));
  }
  if(row.profile?.debuginfo!==0)fail(invocation.route+' artifact has debug info: '+String(row.profile?.debuginfo));
  return true;
}

export async function runTestProfile(route:TestRoute,selection:readonly string[]=[],env:NodeJS.ProcessEnv=process.env,cwd=process.cwd(),evidence?:{artifacts?:string;requireFresh?:boolean;replayCompiler?:boolean}):Promise<number> {
  if(evidence?.artifacts&&!isAbsolute(evidence.artifacts))fail('artifact evidence needs an absolute path');
  const invocation=testInvocation(route,selection,env,cwd);
  assertPreparedInnerTests(invocation);
  assertTestProfileManifest(readFileSync(resolve(cwd,'Cargo.toml'),'utf8'));
  if(evidence?.replayCompiler){
    if(route!=='workspace'||!evidence.artifacts||invocation.env.NTS_BIN!==undefined)fail('workspace replay compiler requires a Cargo receipt and no explicit NTS_BIN');
    // A Cargo-phase reader must name the missing compiler instead of
    // discovering a previous executable through its own fallback.
    assignOwnedValues(invocation.env,{NTS_BIN:resolve(dirname(evidence.artifacts),'NTS_BIN-unavailable-before-replay','tooling/gate/test-profile.ts')});
  }
  // Validate the exact values handed to spawn, not a separate policy projection.
  assertTestInvocation(invocation);
  await new DiskCapacity({env:invocation.env}).admit(resolve(invocation.profileDirectory,'..'),'the '+route+' Rust test build');
  const verifyFresh=evidence?.requireFresh?cargoArtifactVerifier(invocation):undefined;
  const child=spawn(process.execPath,[CARGO_OWNER,...invocation.args],{cwd,env:invocation.env,detached:true,stdio:['inherit','pipe','inherit']});
  let group:ReturnType<typeof ownedProcessGroup>;
  let pending='',buildFinished=false,buildSucceeded=false,problem:unknown;
  const stop=()=>group?.signal('SIGKILL');
  const statusPromise=new Promise<number>((done,reject)=>{
    child.once('error',error=>reject(new ToolingInstrumentError('tooling-setup','Rust test profile: cannot start cargo',{cause:error})));
    child.once('exit',()=>{try{stop();}catch(error){problem??=error;}});
    child.once('close',(code,signal)=>{if(signal&&!problem)reject(new ToolingInstrumentError('tooling-setup','Rust test profile: cargo killed by '+signal));else done(code??2);});
  });
  const unregister=registerCommandCloser('Cargo test command',{cancel:stop,close:async()=>{await statusPromise;group?.assertEmpty();}});
  try{
  try{group=ownedProcessGroup(child);}catch(error){problem=error;}
  const artifactRows:CompilerArtifact[]=[],buildScripts:unknown[]=[];
  const line=(text:string)=>{
    if(buildFinished){process.stdout.write(text+'\n');return;}
    const artifact=compilerArtifact(text);
    if(artifact){
      try{
        if(verifyFresh){
          verifyFresh(artifact);assertTestArtifact(invocation,artifact);
          if(!artifact.fresh)fail('doctests compiled an artifact instead of reusing its build preparation');
        }
        artifactRows.push(artifact);
      }catch(error){if(!problem){problem=error;stop();}}
      return;
    }
    let value:unknown;
    try{value=JSON.parse(text);}catch{process.stdout.write(text+'\n');return;}
    const event=value as {reason?:unknown;message?:{rendered?:unknown}};
    if(event&&typeof event==='object'&&['compiler-message','build-script-executed','build-finished'].includes(String(event.reason))){
      if(event.reason==='build-script-executed'){
        const script=event as {package_id?:unknown;out_dir?:unknown};
        if(typeof script.package_id!=='string'||!script.package_id||typeof script.out_dir!=='string'||!isAbsolute(script.out_dir)
          ||relative(invocation.profileDirectory,script.out_dir).split(sep).includes('..'))problem??=new ToolingInstrumentError('tooling-setup','Rust test profile: invalid build-script OUT_DIR');
        else if(evidence?.artifacts)buildScripts.push(event);
      }
      if(event.reason==='compiler-message'&&typeof event.message?.rendered==='string')process.stdout.write(event.message.rendered);
      if(event.reason==='build-finished'){
        buildFinished=true;
        buildSucceeded=(event as {success?:unknown}).success===true;
      }
    }else process.stdout.write(text+'\n');
  };
  child.stdout.setEncoding('utf8');
  child.stdout.on('data',(chunk:string)=>{pending+=chunk;let end:number;while((end=pending.indexOf('\n'))>=0){line(pending.slice(0,end));pending=pending.slice(end+1);}});
  const status=await statusPromise;
  group?.assertEmpty();
  if(pending)line(pending);
  if(problem)throw problem;
  if(status===0){
    if(!artifactRows.length)fail(route+' produced no compiler-artifact evidence');
    if(!buildSucceeded)fail(route+' produced no successful build-finished evidence');
    if(!verifyFresh){
      const verify=cargoArtifactVerifier(invocation);
      for(const row of artifactRows){verify(row);assertTestArtifact(invocation,row);}
    }
    if(route==='workspace'&&selection.every(arg=>['--no-run','--locked','--offline','--frozen'].includes(arg)))
      completeBuild(cwd,TEST_PROFILE,invocation.profileDirectory);
  }
  const workspaceCompiler=status===0&&evidence?.replayCompiler?workspaceCompilerEvidence(invocation,artifactRows):undefined;
  if(evidence?.artifacts)durableRecord(evidence.artifacts,{version:2,status,buildFinished,artifacts:status===0?artifactRows:[],buildScripts,workspaceCompiler,
    invocation:{cwd:invocation.cwd,profileDirectory:invocation.profileDirectory,args:invocation.args},
    buildNamespace:status===0?realpathSync(invocation.targetDirectory):invocation.targetDirectory});
  if(evidence?.requireFresh&&status===0)console.log('doctests: reused '+artifactRows.length+' fresh Cargo artifacts; compiled 0');
  return status;
  }finally{unregister();}
}

/** inner.ts owns preparation; this module owns only the Cargo invocation.
 * Compile-only invocations need neither an oracle nor an executable. */
export function assertPreparedInnerTests(invocation:TestInvocation):void{
  const stop=invocation.args.indexOf('--'),cargo=stop<0?invocation.args:invocation.args.slice(0,stop);
  if(invocation.route!=='inner'||cargo.includes('--no-run'))return;
  const command='node tooling/gate/inner.ts --no-agree';
  const missing=[ENVIRONMENT_CONTEXT,'NTS_ORACLE_DEPENDENCIES','NTS_BIN'].filter(name=>!invocation.env[name]);
  if(missing.length)fail('inner tests need prepared '+missing.join(', ')+'; run '+command);
  try{assertSealedOracleRun(invocation.env);}
  catch(error){fail('inner tests need a sealed oracle capability: '+String(error)+'; run '+command);}
  const compiler=resolve(invocation.profileDirectory,'nts');
  if(!isAbsolute(invocation.env.NTS_BIN!)||resolve(invocation.env.NTS_BIN!)!==compiler)
    fail('inner NTS_BIN must name the compiler built by '+command+' at '+compiler);
  try{if(!statSync(compiler).isFile())throw Error('not a file');accessSync(compiler,constants.X_OK);}
  catch(error){fail('inner NTS_BIN is unavailable at '+compiler+': '+String(error)+'; run '+command);}
}

if(process.argv[1]&&pathToFileURL(resolve(process.argv[1])).href===import.meta.url){
  const args=process.argv.slice(2),artifacts=args[0]==='--artifacts'?args.splice(0,2)[1]:undefined;
  const replayCompiler=args[0]==='--workspace-replay-compiler';if(replayCompiler)args.shift();
  const [route,...selection]=args;
  runTestProfile(route as TestRoute,selection,process.env,process.cwd(),{artifacts,replayCompiler}).then(status=>{process.exitCode=status;},error=>{if(error instanceof ToolingInstrumentError)publishToolingFailure(error);console.error('NOT MEASURED: '+String(error));process.exitCode=2;});
}
