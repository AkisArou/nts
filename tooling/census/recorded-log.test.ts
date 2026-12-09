import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import {fileInput} from '../gate/reader-inputs/main.ts';
import {recordedCensusLog} from './recorded-log.ts';
import {CENSUS_HELD_STATUS,CENSUS_INCOMPLETE_STATUS,censusReconciliation} from './recorded-run.ts';
import {runEvidence} from '../conformance/terminal-verdict.ts';

// Captured from ~/.cache/nts-full-check/runs/core-988f1271357b-20261128T022645Z/test262-cases.log.
// Input SHA-256: a735bde1549869b5f3038734dbdcd140be3cfd062d702d66d566d7116b367d1b.
// Expected stdout was generated with test262_recorded's awk filter from 057c244c930e:tooling/gate/all.sh.
const rawLog=readFileSync(fileInput(new URL('./fixtures/recorded-log-input.txt',import.meta.url)),'utf8');
const awkOutput=readFileSync(fileInput(new URL('./fixtures/recorded-log-awk.txt',import.meta.url)),'utf8');

const stdout=(lines:readonly string[])=>lines.map(line=>line+'\n').join('');
function withoutCount(text:string,counter:'pass-count'|'negatives-accepted'):string{
  return text.split('\n').filter(line=>!line.startsWith('  '+counter+':')).join('\n');
}

test('the recorded census keeps the same output bytes as the old awk filter',()=>{
  const {lines,status}=recordedCensusLog(rawLog,0);
  assert.equal(status,0);
  assert.equal(stdout(lines),awkOutput);
});

test('a green census without a pass count reports that the run measured nothing',()=>{
  const {lines,status}=recordedCensusLog(withoutCount(rawLog,'pass-count'),0);
  assert.equal(status,1);
  assert.equal(stdout(lines),withoutCount(awkOutput,'pass-count')+
    '  no pass-count line: the run measured nothing, which is not zero\n');
});

test('a green census without an accepted negatives count fails',()=>{
  const {lines,status}=recordedCensusLog(withoutCount(rawLog,'negatives-accepted'),0);
  assert.equal(status,1);
  assert.equal(stdout(lines),withoutCount(awkOutput,'negatives-accepted')+
    '  no negatives-accepted line: the run counted nothing, which is not zero\n');
});

test('a failed census still prints its filtered output',()=>{
  const {lines,status}=recordedCensusLog(withoutCount(rawLog,'pass-count'),2);
  assert.equal(status,1);
  assert.equal(stdout(lines),withoutCount(awkOutput,'pass-count'));
});

test('all recorded C selections go through the census step owner',()=>{
  const gateScript=readFileSync(fileInput(new URL('../gate/all.sh',import.meta.url)),'utf8');
  for(const [step,slices] of [
    ['test262_cases',['language']],['test262_builtins_cases',['builtins']],['test262_rest_cases',['annexb','staging','harness']],
  ] as const){
    const records=slices.map(slice=>`results/test262/c/${slice}.tsv`).join(' ');
    assert.ok(gateScript.includes(`${step}() {\n  test262_backend c ${records}\n}`));
  }
  assert.match(gateScript,/^  node tooling\/census\/step262\.ts --recorded /m);
});

test('the recorded census keeps completed failure diagnostics through its log filter',()=>{
  const failure='  COMPLETED FAILURE: self-check "test/staging: self-check assertion sabotage": a deliberately failing assertion reported strict-pass, not a thrown Test262Error';
  const audit='  COMPLETED FAILURE: exclusion-audit "test/staging feature:malformed": no authority (features.json)';
  assert.deepEqual(recordedCensusLog(`${failure}\n${audit}\n`,1),{lines:[failure,audit],status:1});
});

test('a green census without its reconciled line fails: the claim is positive, never a default',()=>{
  const text=rawLog.split('\n').filter(line=>line!=='  reconciled').join('\n');
  assert.notEqual(text,rawLog,'the captured green log carries the reconciled line');
  const {lines,status}=recordedCensusLog(text,0);
  assert.equal(status,1);
  assert.equal(lines.at(-1),'  no reconciled line: the run compared nothing, which is not reconciled');
});

test('an incomplete census keeps its status line through the filter',()=>{
  const instrument='  INSTRUMENT FAILURE: census test/language, 0 of 8403 case(s) delivered: unknown standalone policy override: NTS_GATE_STEP';
  assert.deepEqual(recordedCensusLog(`  pass-count: 0\n${CENSUS_INCOMPLETE_STATUS}\n${instrument}\n`,2),
    {lines:['  pass-count: 0',CENSUS_INCOMPLETE_STATUS,instrument],status:1});
});

test('only a complete, unheld, instrument-clean run with a clean comparison is reconciled',()=>{
  const evidence=(change:(value:ReturnType<typeof runEvidence>)=>void)=>{const value=runEvidence();change(value);return value;};
  const clean=runEvidence();
  assert.deepEqual(censusReconciliation(clean,true),['  reconciled']);
  // The #1502 reproduction: the oracle preparation refused, so nothing was measured.
  assert.deepEqual(censusReconciliation(clean,false),[CENSUS_INCOMPLETE_STATUS]);
  const refused=evidence(value=>value.instruments.push({kind:'tooling-setup',reason:'census test/language, 0 of 8403 case(s) delivered: unknown standalone policy override: NTS_GATE_STEP'}));
  assert.deepEqual(censusReconciliation(refused,true),[CENSUS_INCOMPLETE_STATUS]);
  const held=evidence(value=>value.holds.push({kind:'hung',path:'test/staging/a.js',reason:'emit stopped making progress'}));
  assert.deepEqual(censusReconciliation(held,true),[CENSUS_HELD_STATUS]);
  const changed=evidence(value=>value.failures.push({kind:'record-comparison',subject:'results/test262/c/staging.tsv',reason:'REGRESSED test/staging/a.js: pass -> fail'}));
  assert.deepEqual(censusReconciliation(changed,true),['  NOT RECONCILED: the recorded outcomes changed; see above, then re-record with --record if intended']);
  changed.instruments.push(...refused.instruments);changed.holds.push(...held.holds);
  assert.deepEqual(censusReconciliation(changed,false),[CENSUS_HELD_STATUS,'  NOT RECONCILED: the recorded outcomes changed; see above, then re-record with --record if intended']);
  const unsummed=evidence(value=>value.failures.push({kind:'census-reconciliation',subject:'test/language',reason:'outcomes sum to 2, not the 3 cases selected'}));
  assert.deepEqual(censusReconciliation(unsummed,true),['  NOT RECONCILED: outcomes sum to 2, not the 3 cases selected']);
  // A completed audit failure fails the run; the comparison itself still reconciled.
  const audit=evidence(value=>value.failures.push({kind:'exclusion-audit',subject:'test/staging feature:x',reason:'no authority'}));
  assert.deepEqual(censusReconciliation(audit,true),['  reconciled']);
});
