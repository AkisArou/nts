// The shared build prepares Cargo's exact doctest graph before execution.
import {existsSync} from 'node:fs';
import {join} from 'node:path';
import {assertDoctestPreparation} from './doctest-preparation-receipt.ts';
import {ToolingInstrumentError} from './step-result.ts';
import {gateEnvironment} from './canonical-environment.ts';
import {reserveJob} from './memory-ledger.ts';
import {build} from './build.ts';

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
