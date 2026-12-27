import assert from 'node:assert/strict';
import {test} from 'node:test';
import {readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {testScratch} from './test-scratch.ts';
import {KEPT_PEAKS} from './step-scheduling.ts';
import {captureCost,WORKER_BASE_BYTES} from './rust-input-coverage-pool.ts';
import {CAPTURE_HISTORY_NAME,MEASURED_VALIDATOR_PEAK_BYTES,captureHistoryFile,captureKey,expectedCaptureCost,readCaptureHistory,writeCaptureHistory} from './rust-input-capture-history.ts';

test('a capture expects what its own last validations held; with none, its raw\'s size, or followed, the largest held, or the largest measured',()=>{
  const history=new Map([['src/big.rs',[{rawBytes:1000,peakBytes:400},{rawBytes:2000,peakBytes:700}]],['src/small.rs',[{rawBytes:10,peakBytes:50}]]]);
  assert.deepEqual(expectedCaptureCost(history,'src/big.rs'),{bytes:WORKER_BASE_BYTES+700,rule:'history'},'followed: the most it held');
  assert.deepEqual(expectedCaptureCost(history,'src/big.rs',4000),{bytes:WORKER_BASE_BYTES+1600,rule:'history'},'a larger raw scales what each validation held');
  assert.deepEqual(expectedCaptureCost(history,'src/big.rs',500),{bytes:WORKER_BASE_BYTES+700,rule:'history'},'a smaller raw never expects less');
  assert.deepEqual(expectedCaptureCost(history,'src/new.rs',3000),{bytes:captureCost(3000),rule:'raw-size'});
  assert.deepEqual(expectedCaptureCost(history,'src/new.rs'),{bytes:WORKER_BASE_BYTES+700,rule:'largest-history'});
  assert.deepEqual(expectedCaptureCost(new Map(),'src/new.rs'),{bytes:WORKER_BASE_BYTES+MEASURED_VALIDATOR_PEAK_BYTES,rule:'measured'});
  assert.equal(captureKey({target:{package:'p',source:'src/big.rs',name:'big',kind:['test']}}),'src/big.rs');
  assert.equal(captureKey({}),'cargo');
});

test('the history keeps each capture\'s last validations; a run the gate did not start keeps none, and a bad file reads as empty',t=>{
  const directory=testScratch(t,'rust-input-capture-history'),file=captureHistoryFile({NTS_GATE_COSTS_DIR:directory})!;
  assert.equal(file,join(directory,CAPTURE_HISTORY_NAME));
  assert.equal(captureHistoryFile({}),undefined);
  assert.equal(readCaptureHistory(undefined).size,0);
  assert.equal(readCaptureHistory(file).size,0,'missing');
  for(let run=1;run<=KEPT_PEAKS+2;run++)
    assert.equal(writeCaptureHistory(file,[{key:'src/a.rs',rawBytes:run,peakBytes:run*10},{key:'cargo',rawBytes:5,peakBytes:7}]),undefined);
  const history=readCaptureHistory(file);
  assert.deepEqual(history.get('src/a.rs')?.map(row=>row.rawBytes),[3,4,5,6,7],'the last few');
  assert.equal(history.get(captureKey({}))?.length,KEPT_PEAKS);
  assert.match(String(writeCaptureHistory(file,[{key:'src/a.rs',rawBytes:0,peakBytes:1}])),/invalid capture observation/);
  assert.equal(readCaptureHistory(file).get('src/a.rs')?.length,KEPT_PEAKS,'a refused observation changes nothing');
  writeFileSync(file,'{"version":1,"captures":{"src/a.rs":[{"rawBytes":-1,"peakBytes":2}]}}');
  assert.equal(readCaptureHistory(file).size,0,'unreadable: the pool expects more, never less');
  writeFileSync(file,'{"version":2,"captures":{}}');
  assert.match(String(writeCaptureHistory(file,[{key:'cargo',rawBytes:1,peakBytes:1}])),/version/,'a newer history is never overwritten');
  assert.equal(readFileSync(file,'utf8'),'{"version":2,"captures":{}}');
});
