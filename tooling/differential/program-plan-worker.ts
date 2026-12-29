// Plans programs whose answers this machine may have kept: a plan says what
// this compiler asks of node, and so whether the kept answer still answers it.
// It opens no SDK. The pool owns admission, tokens and this process's scope.
import {readFileSync} from 'node:fs';
import {createInterface} from 'node:readline';
import {inResidentWorker} from '../census/worker-memory.ts';
import {requireSealedOracleRun} from '../gate/host-environment.ts';
import {programPlanner} from './program-planner.ts';
import type {ProgramOracleTask} from './program-oracles.ts';

const scratch=process.argv[2];
if(!scratch)throw Error('program plan worker has no owned scratch');
if(!inResidentWorker())throw Error('program plan worker requires its bounded scope');
requireSealedOracleRun(process.env);
const {plan}=programPlanner(scratch);
for await(const path of createInterface({input:process.stdin,crlfDelay:Infinity})){
  if(!path)continue;
  try{
    const planned=await plan(JSON.parse(readFileSync(path,'utf8')) as ProgramOracleTask);
    process.stdout.write(JSON.stringify({path,bucket:'oracle-plan',...('budget' in planned?{}:{driverSha256:planned.driverSha256,question:planned.question})})+'\n');
  }catch(error){process.stdout.write(JSON.stringify({path,bucket:'infrastructure-error',why:error instanceof Error?error.stack:String(error)})+'\n');}
}
