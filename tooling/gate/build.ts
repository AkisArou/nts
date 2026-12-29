// The compiler's build: Cargo under one admitted lifetime, and proof that its
// binaries were made from this tree's sources.
import {execFileSync,spawn} from 'node:child_process';
import {isAbsolute,resolve} from 'node:path';
import {createInterface} from 'node:readline';
import {CARGO_OWNER} from './cargo.ts';
import {DiskCapacity} from './disk-capacity.ts';
import {runAsCommand,isCommandExit,registerCommandCloser} from '../differential/command-entry/main.ts';
import {ownedProcessGroup} from './process-group.ts';
import {ToolingInstrumentError,publishToolingFailure} from './step-result.ts';
import {gitArguments} from './git-arguments/main.ts';
import {requireCoveredDepInfo,UncoveredBinaryInputs} from '../bench/source-identity.ts';
import {cargoArtifactVerifier,compilerArtifact,type CompilerArtifact} from './cargo-artifact-receipts.ts';

type BuildEffects = {
  admit:(target:string,what:string,env:NodeJS.ProcessEnv)=>Promise<void>;
  cargo:typeof captureCargo;
  verifySources:(cwd:string,artifacts:readonly CompilerArtifact[])=>void;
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
  admit: (target,what,env) => new DiskCapacity({env}).admit(target,what),
  cargo:captureCargo, verifySources,
};

export async function build(args:readonly string[],env:NodeJS.ProcessEnv=process.env,cwd=process.cwd(),effects=liveBuildEffects):Promise<number>{
  const [flag,profile,...rest]=args;
  if(flag!=='--profile'||!['release','nts-dev'].includes(profile??'')||rest.length)
    throw new ToolingInstrumentError('tooling-setup','build: expected --profile <release|nts-dev>');
  // The build's target filesystem must be above its floor (statfs).
  if(profile==='nts-dev')await effects.admit(resolve(cwd,env.CARGO_TARGET_DIR??'target'),'the '+profile+' build',env);
  const ran=await effects.cargo(['build','--profile',profile!,'--message-format=json-render-diagnostics'],{cwd,env});
  if(ran.error||ran.signal)throw new ToolingInstrumentError('tooling-setup','build: Cargo '+(ran.error?.message??'killed by '+ran.signal));
  if(ran.status!==0)return ran.status??2;
  try{effects.verifySources(cwd,ran.artifacts);}
  catch(error){
    if(!(error instanceof UncoveredBinaryInputs))throw error;
    console.error(error.message);
    return 1;
  }
  return 0;
}

runAsCommand(import.meta.url,async()=>{
  try{return await build(process.argv.slice(2));}
  catch(error){
    if(isCommandExit(error))throw error;
    if(error instanceof ToolingInstrumentError){publishToolingFailure(error);console.error('NOT MEASURED: '+String(error));return 2;}
    throw error;
  }
});
