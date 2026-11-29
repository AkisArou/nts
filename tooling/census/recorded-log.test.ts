import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import {fileInput} from '../gate/reader-inputs/main.ts';
import {recordedCensusLog} from './recorded-log.ts';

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

test('the recorded census shell step sends its log and exit status through the count guard',()=>{
  const gateScript=readFileSync(fileInput(new URL('../gate/all.sh',import.meta.url)),'utf8');
  const recordedStep=gateScript.match(/^test262_recorded\(\) \{\n([\s\S]*?)^\}/m)?.[1];
  assert.ok(recordedStep?.split('\n').includes("  printf '%s\\n' \"$out\" | node tooling/census/recorded-log.ts \"$status\""));
});
