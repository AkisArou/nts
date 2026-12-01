// Compiler builds and doctest prerequisite compilation share one admitted
// build lifetime. Listing examples builds their exact Cargo graph without
// executing or compiling the examples themselves.
import {execFileSync,spawn} from 'node:child_process';
import {rmSync} from 'node:fs';
import {isAbsolute,join,resolve} from 'node:path';
import {createInterface} from 'node:readline';
import {CARGO_OWNER} from './cargo.ts';
import {DiskCapacity} from './disk-capacity.ts';
import {runTestProfile} from './test-profile.ts';
import {runAsCommand,isCommandExit,registerCommandCloser} from '../differential/command-entry/main.ts';
import {ownedProcessGroup} from './process-group.ts';
import {ToolingInstrumentError,publishToolingFailure} from './step-result.ts';
import {gitArguments} from './git-arguments/main.ts';
import {requireCoveredDepInfo,UncoveredBinaryInputs} from '../bench/source-identity.ts';
import {cargoArtifactVerifier,compilerArtifact,type CompilerArtifact} from './cargo-artifact-receipts.ts';

type BuildEffects = {
  remove: (file:string)=>void;
  admit:(target:string,what:string,env:NodeJS.ProcessEnv)=>Promise<void>;
  cargo:typeof captureCargo;
  verifySources:(cwd:string,artifacts:readonly CompilerArtifact[])=>void;
  runTests:typeof runTestProfile;
};
async function captureCargo(args:readonly string[],options:{cwd:string;env:NodeJS.ProcessEnv}){
  const child=spawn(process.execPath,[CARGO_OWNER,...args],{...options,detached:true,stdio:['inherit','pipe','inherit']});
  let fault:Error|undefined,cleanup:unknown;
  const completed=new Promise<{status:number|null;signal:NodeJS.Signals|null}>(resolve=>{
    child.once('error',error=>{fault=error;});
    child.once('close',(status,signal)=>resolve({status,signal}));
  });
  const group=ownedProcessGroup(child);
  const stop=()=>group?.signal('SIGKILL');
  child.once('exit',()=>{try{stop();}catch(error){cleanup=error;}});
  const unregister=registerCommandCloser('Cargo compiler build',{cancel:stop,close:async()=>{await completed;group?.assertEmpty();}});
  const artifacts:CompilerArtifact[]=[];
  let bytes=0;
  const lines=createInterface({input:child.stdout,crlfDelay:Infinity});
  // Meter raw bytes before readline can retain an unterminated record.
  const refuse=(error:Error)=>{
    fault=error;
    try{stop();}catch(error){cleanup??=error;}
    lines.close();
  };
  const countOutput=(chunk:Buffer)=>{
    bytes+=chunk.length;
    if(bytes>(64<<20)&&!fault)refuse(new Error('Cargo artifact receipt exceeds 64 MiB'));
  };
  child.stdout.prependListener('data',countOutput);
  lines.on('line',line=>{
    if(fault)return;
    const artifact=compilerArtifact(line);
    if(artifact)artifacts.push(artifact);
    else process.stdout.write(line+'\n');
  });
  try{
    const result=await completed;
    if(cleanup)throw cleanup;
    group?.assertEmpty();
    if(result.status===0&&!fault&&artifacts.length){
      const {cwd,env}=options;
      const profile=args[args.indexOf('--profile')+1]!;
      const root=resolve(cwd,env.CARGO_TARGET_DIR??'target');
      const verify=cargoArtifactVerifier({cwd,env,args,profileDirectory:resolve(root,env.CARGO_BUILD_TARGET??'',profile)});
      for(const row of artifacts)verify(row);
    }
    return {...result,error:fault,artifacts:fault?[]:artifacts};
  }finally{child.stdout.off('data',countOutput);lines.close();unregister();}
}
function verifySources(cwd:string,artifacts:readonly CompilerArtifact[]):void{
  const revision=execFileSync('git',gitArguments(['rev-parse','HEAD']),{cwd,encoding:'utf8'}).trim();
  const names=['nts','nts-bench'] as const;
  const executables=new Map<string,{file:string;packageId:string}>();
  for(const row of artifacts){
    if(!row.target.kind.includes('bin')||!names.some(name=>name===row.target.name))continue;
    const {name}=row.target;
    const previous=executables.get(name);
    if(!row.executable||!isAbsolute(row.executable)||
      previous&&(previous.file!==row.executable||previous.packageId!==row.package_id))
      throw new ToolingInstrumentError('tooling-setup','build: invalid Cargo executable receipt for '+name);
    executables.set(name,{file:row.executable,packageId:row.package_id});
  }
  for(const name of names){
    const executable=executables.get(name)?.file;
    if(!executable)throw new ToolingInstrumentError('tooling-setup','build: Cargo reported no executable for '+name);
    requireCoveredDepInfo(executable,name,cwd,revision);
  }
  console.log('Binary source coverage: nts and nts-bench at '+revision);
}
const liveBuildEffects: BuildEffects = {
  remove: file => rmSync(file,{force:true}),
  admit: (target,what,env) => new DiskCapacity({env}).admit(target,what),
  cargo:captureCargo, verifySources, runTests:runTestProfile,
};

export async function build(args:readonly string[],env:NodeJS.ProcessEnv=process.env,cwd=process.cwd(),effects=liveBuildEffects):Promise<number>{
  const [flag,profile,...tail]=args,gate=tail.indexOf('--gate'),rest=gate<0?tail:tail.slice(0,gate);
  if(flag!=='--profile'||!['release','nts-dev'].includes(profile??'')||rest.some(arg=>arg!=='--no-compiler'))
    throw new ToolingInstrumentError('tooling-setup','build: expected --profile <release|nts-dev> [--no-compiler] [--gate steps...]');
  if(gate>=0){
    const requested=tail.slice(gate+1),raw=requested.length?requested.join(' '):env.NTS_GATE_STEPS;
    if(requested.length&&env.NTS_GATE_STEPS?.trim())throw new ToolingInstrumentError('tooling-setup','build: gate steps supplied both as arguments and NTS_GATE_STEPS');
    const selected=raw===undefined||raw.trim()===''||raw.trim().split(/\s+/).includes('doctests');
    if(selected&&!env.NTS_GATE_RUN_DIR)throw new ToolingInstrumentError('tooling-setup','build: doctest preparation needs the gate run directory');
    env={...env,NTS_BUILD_DOCTESTS:selected?'1':'0',
      NTS_DOCTEST_PREPARATION:selected?join(env.NTS_GATE_RUN_DIR!,'doctest-build.json'):undefined};
  }
  const preparation=env.NTS_BUILD_DOCTESTS==='1'?env.NTS_DOCTEST_PREPARATION:undefined;
  if(env.NTS_BUILD_DOCTESTS==='1'&&(!preparation||resolve(preparation)!==preparation))
    throw new ToolingInstrumentError('tooling-setup','build: doctests needs an absolute preparation receipt');
  if(preparation)effects.remove(preparation);
  // The build's target filesystem must be above its floor (statfs).
  if(profile==='nts-dev'||preparation)await effects.admit(resolve(cwd,env.CARGO_TARGET_DIR??'target'),'the '+profile+' build',env);
  if(!rest.includes('--no-compiler')){
    const ran=await effects.cargo(['build','--profile',profile!,'--message-format=json-render-diagnostics'],{cwd,env});
    if(ran.error||ran.signal)throw new ToolingInstrumentError('tooling-setup','build: Cargo '+(ran.error?.message??'killed by '+ran.signal));
    if(ran.status!==0)return ran.status??2;
    try{effects.verifySources(cwd,ran.artifacts);}
    catch(error){
      if(!(error instanceof UncoveredBinaryInputs))throw error;
      console.error(error.message);
      return 1;
    }
  }
  return preparation?await effects.runTests('doctests-build',[],env,cwd,{artifacts:preparation}):0;
}

runAsCommand(import.meta.url,async()=>{
  try{return await build(process.argv.slice(2));}
  catch(error){
    if(isCommandExit(error))throw error;
    if(error instanceof ToolingInstrumentError){publishToolingFailure(error);console.error('NOT MEASURED: '+String(error));return 2;}
    throw error;
  }
});
