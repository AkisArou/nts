// The shared build prepares Cargo's exact doctest graph. The execution step
// accepts only successful preparation for its working directory, profile,
// target and selection. Cargo's freshness check validates current inputs.
import {existsSync,readFileSync,realpathSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {testInvocation} from './test-profile.ts';
import {ToolingInstrumentError} from './step-result.ts';
import {gateEnvironment} from './canonical-environment.ts';
import {reserveJob} from './memory-ledger.ts';
import {build} from './build.ts';

type PreparationReceipt = {
  read(path:string, encoding:'utf8'):string;
  realpath(path:string):string;
};
const livePreparationReceipt: PreparationReceipt = {read:readFileSync,realpath:realpathSync};

export function assertDoctestPreparation(env:NodeJS.ProcessEnv=process.env,cwd=process.cwd(),files=livePreparationReceipt):void {
  const expected=testInvocation('doctests-build',[],env,cwd),path=env.NTS_DOCTEST_PREPARATION;
  try{
    if(!path||resolve(path)!==path)throw Error('missing preparation receipt');
    const row=JSON.parse(files.read(path,'utf8'));
    if(row.version!==2||row.status!==0||row.buildFinished!==true||!Array.isArray(row.artifacts)||!row.artifacts.length
      ||row.buildNamespace!==files.realpath(expected.targetDirectory)
      ||JSON.stringify(row.invocation)!==JSON.stringify({cwd:expected.cwd,profileDirectory:expected.profileDirectory,args:expected.args}))
      throw Error('preparation does not match working directory, selected crates, profile and target');
  }catch(error){throw new ToolingInstrumentError('tooling-setup','doctests needs successful shared build preparation: '+String(error),{cause:error});}
}

type DoctestPreparationEffects = {
  environment(env:NodeJS.ProcessEnv, run:string, owned:Record<string,string>):NodeJS.ProcessEnv;
  exists(path:string):boolean;
  reserve:typeof reserveJob;
  build:typeof build;
  validate:typeof assertDoctestPreparation;
};

const liveDoctestPreparation: DoctestPreparationEffects = {
  environment: (env,run,owned) => gateEnvironment(env,{run,owned}).env,
  exists:existsSync, reserve:reserveJob, build, validate:assertDoctestPreparation,
};

/** A direct selection prepares the doctest graph before any step scope starts. */
export async function prepareGateDoctests(
  plan:readonly string[],env:NodeJS.ProcessEnv,run:string,target:string,root:string,signal:AbortSignal,
  effects=liveDoctestPreparation,
):Promise<string>{
  const supplied=env.NTS_DOCTEST_PREPARATION,receipt=supplied??join(run,'doctest-build.json');
  const preparationEnv=effects.environment(env,run,{CARGO_TARGET_DIR:target,NTS_BUILD_DOCTESTS:'1',NTS_DOCTEST_PREPARATION:receipt});
  // Pinned and landing launchers prepare through this same build owner.
  if(!supplied&&!effects.exists(receipt)){
    const hold=await effects.reserve({key:'pinned-build',what:'gate doctest prerequisite preparation'},
      {env:preparationEnv,signal});
    try{
      const args=plan.includes('build')?['--profile','release']:['--profile','nts-dev','--no-compiler'];
      const status=await effects.build(args,preparationEnv,root);
      if(status!==0)throw new ToolingInstrumentError('tooling-setup','doctests shared build preparation exited '+status);
    }finally{hold.release();await hold.closed;}
  }
  effects.validate(preparationEnv,root);
  return receipt;
}
