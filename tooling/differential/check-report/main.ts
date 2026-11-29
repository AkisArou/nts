import {oracleCommandOptions} from '../../gate/oracle-entry-options.ts';
import {isCommandExit,runAsCommand} from '../command-entry/main.ts';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {withPreparedOracle} from '../../gate/canonical-environment.ts';
import {projectedCheck,runConsumer} from '../check-command.ts';
import {compiledAnswersVerdict,declineLine,declineSubject,finishCheckStep,reportCheckFailure} from '../check-report.ts';
const USAGE='usage: check-report/main.ts finish <failures> | compare <c-answers> <jvm-answers> [--rows <n>] | project compiled-answers <nts> <project> | declines <nts> <project> | consume <consumer> <nts> <project>';
runAsCommand(import.meta.url,async()=>{
  const argv=process.argv.slice(2),command=argv[0];
  try{
    if(command==='finish'){process.exitCode=finishCheckStep(Number(argv[1]));return;}
    if(command==='compare'){
      const [,c,jvm,flag,rows,...extra]=argv;
      assert.ok(c&&jvm&&extra.length===0&&(flag===undefined||flag==='--rows'&&rows!==undefined&&/^\d+$/.test(rows)),USAGE);
      const verdict=compiledAnswersVerdict(readFileSync(c,'utf8'),readFileSync(jvm,'utf8'),rows===undefined?undefined:Number(rows));
      for(const line of verdict.stdout)console.log(line);
      for(const line of verdict.stderr)console.error(line);
      process.exitCode=verdict.status;
      return;
    }
    if(command==='declines'){
      assert.ok(argv.length===3,USAGE);
      // A config the instrument does not ask about runs no check.
      if(declineSubject(argv[2]!)===undefined)return;
    }else if(command==='project'){
      assert.ok(argv.length===4&&argv[1]==='compiled-answers',USAGE);
    }else{
      assert.ok(command==='consume'&&argv.length===4,USAGE);
      assert.ok(argv[1]==='program'||argv[1]==='benchmark'||argv[1]==='refusal','unknown check consumer');
    }
    const [binary,project]=command==='declines'?[argv[1]!,argv[2]!]:[argv[2]!,argv[3]!];
    await withPreparedOracle(()=>{}, {entry:import.meta.url,ambient:true,owned:oracleCommandOptions(process.env,{NTS_BACKEND:'backend',NTS_CHECKERS:'positive',NTS_RC:'toggle',NTS_POISON:'toggle'})});
    if(command==='project'){
      for(const line of await projectedCheck(binary,project,'compiled-answers'))console.log(line);
    }else if(command==='declines'){
      const line=declineLine(declineSubject(project)!,await projectedCheck(binary,project,'backend-refusals'));
      if(line!==undefined)console.log(line);
    }else{
      const {result,exitCode}=await runConsumer(binary,project,argv[1] as 'program'|'benchmark'|'refusal');
      process.stdout.write(result.stdout??'');process.stderr.write(result.stderr??'');process.exitCode=exitCode;
    }
  }catch(error){if(isCommandExit(error))throw error;console.error('check NOT MEASURED:',error instanceof Error?error.message:String(error));process.exitCode=reportCheckFailure(error);}
});
