import {readFileSync} from 'node:fs';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {CENSUS_HELD_STATUS,CENSUS_INCOMPLETE_STATUS} from './recorded-run.ts';

/** Keep the recorded census's verdict details. A green exit needs both
 * counters and the census's positive `reconciled` claim (#1502). */
export function recordedCensusLog(raw:string,exit:number):{lines:string[];status:0|1}{
  const source=raw.split('\n');
  const lines=source.filter(line=>
    line.startsWith("  COMPLETED FAILURE: ") || ((line===CENSUS_HELD_STATUS||line===CENSUS_INCOMPLETE_STATUS
      ||/^  (outcome|pass|fail|refused|unsupported|no-verdict|sum|recorded cases|record age|pass-count|negatives-accepted|against |reconciled|NOT RECONCILED|INSTRUMENT (FAILURE|HOLD)|TIMEOUT DIAGNOSTIC|self-checks|compiler)/.test(line)
      ||/REGRESSED|CHANGED|MISSING|FIXED|NEW (PASS|FAIL)|^              /.test(line))
    && !/ranked by|by what|by family/.test(line)
    && !/\((test262-exclusions|features)\.json\)$/.test(line)));
  if(exit!==0)return {lines,status:1};
  for(const [prefix,missing] of [
    ['pass-count','  no pass-count line: the run measured nothing, which is not zero'],
    ['negatives-accepted','  no negatives-accepted line: the run counted nothing, which is not zero'],
  ] as const){
    if(source.some(line=>new RegExp(`^  ${prefix}: [0-9]+$`).test(line)))continue;
    lines.push(missing);
    return {lines,status:1};
  }
  if(!source.includes('  reconciled')){
    lines.push('  no reconciled line: the run compared nothing, which is not reconciled');
    return {lines,status:1};
  }
  return {lines,status:0};
}

runAsCommand(import.meta.url,()=>{
  const {lines,status}=recordedCensusLog(readFileSync(0,'utf8'),Number(process.argv[2]));
  if(lines.length)process.stdout.write(lines.join('\n')+'\n');
  return status;
});
