// What a program's oracle asks of node, as the compiler under test plans it:
// the generated cases and the driver that calls them. The planner is that
// compiler's own `oracle-plan`, so a plan is made again in every run.
import {dirname,join,resolve} from 'node:path';
import {gateEnvironment} from '../gate/canonical-environment.ts';
import {runNames,sealedRun} from './kept-answers.ts';
import {runOraclePlanner} from './oracle-execution.ts';
import {resultHash} from './oracle-results.ts';
import type {OracleBudget} from './oracle-runtime.ts';
import {REPOSITORY} from './oracle-services.ts';
import {programQuestion} from './program-kept-answers.ts';
import type {ProgramOracleTask} from './program-oracles.ts';

// The run builds and pins siblings together, in its chosen Cargo profile.
const planner=join(dirname(resolve(process.env.NTS_BIN??join(process.env.CARGO_TARGET_DIR??join(REPOSITORY,'target'),'release/nts'))),'oracle-plan');
/** `text` is the whole plan; `question` names what it asks in any run and checkout. */
export type ProgramPlan={text:string;driverSha256:string;cases:number;question?:string};

export function programPlanner(scratch:string){
  const env=gateEnvironment(process.env,{run:process.env.NTS_GATE_RUN_DIR??scratch,owned:{NTS_BACKEND:'c'}}).env;
  const names=runNames({run:sealedRun().run,repository:REPOSITORY});
  return {
    planner,env,
    async plan(task:ProgramOracleTask):Promise<ProgramPlan|{budget:OracleBudget&{phase:'plan'}}>{
      const planned=await runOraclePlanner(planner,[task.project],{env});
      if('budget' in planned)return {budget:planned.budget};
      const {driver,case_count:cases,supervisor}=JSON.parse(planned.plan) as {driver:string;case_count:number;supervisor?:string};
      // A planner that does not say what code will run node for it asks no
      // question another run could have answered.
      return {text:planned.plan,driverSha256:resultHash(driver),cases,...(supervisor?{question:programQuestion(task,names,planned.plan)}:{})};
    },
    question:(task:ProgramOracleTask):string=>programQuestion(task,names),
  };
}
