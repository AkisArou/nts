// A narrowed step keeps its peaks under its own key and leaves its whole step's history unchanged.
//
//   node tooling/gate/tooling-runner.ts tooling/gate/narrowed-steps.test.ts
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {join} from 'node:path';
import {historyKey,narrowedSteps,rustTestSelection,wholeSteps} from './narrowed-steps.ts';
import {COST_HISTORY_NAME,readCostHistory,readPreviousStepCpu,rustTestForecast,stepForecast,writeCostHistory} from './step-scheduling.ts';
import {readFileSync,writeFileSync} from 'node:fs';
import {testScratch} from './test-scratch.ts';
import {STEP_CPU_MEASURE} from './step-time.ts';

test('the landing\'s scopes name the steps it narrowed',()=>{
  assert.deepEqual([...narrowedSteps({NTS_RUST_TARGETS:'compiler/core/src/lib.rs',NTS_TOOLING_FILES:'tooling/a.test.ts'})].sort(),['tests','tooling']);
  assert.deepEqual(wholeSteps(['build','tests','tooling'],{}),['build','tests','tooling']);
  assert.deepEqual(wholeSteps(['build','tests','tooling'],{NTS_RUST_TARGETS:'compiler/core/src/lib.rs'}),['build','tooling']);
  assert.deepEqual(wholeSteps(['tests','tooling'],{NTS_TOOLING_DEFERRED:'tooling/a.test.ts'}),['tests']);
  assert.deepEqual(rustTestSelection({NTS_RUST_TARGETS:'core/b.rs\ncore/a.rs\ncore/b.rs'},()=>assert.fail('narrow route discovered all targets')),['core/a.rs','core/b.rs']);
  assert.deepEqual(rustTestSelection({},()=>['core/b.rs','core/a.rs']),['core/a.rs','core/b.rs']);
});

test('unlabelled tests and tooling rows cannot come back through migration or summary bootstrap',t=>{
  const root=testScratch(t,'narrowed-history'),file=join(root,COST_HISTORY_NAME),legacy=join(root,'steps-v7.json'),summary=join(root,'summary.json');
  const legacyBytes=JSON.stringify({version:7,cpu_measure:STEP_CPU_MEASURE,jobs:{build:{basis:'job',observations:[{peak:500,width:1}]}},
    steps:{tests:{cpu:5000,memory:{unit:'step',peaks:[9e9]}},tooling:{cpu:20,memory:{unit:'token',peaks:[9e8]}},format:{cpu:1}}});
  writeFileSync(legacy,legacyBytes);
  writeFileSync(summary,JSON.stringify({schema:1,environment:{canonical:true},steps:['tests','tooling','format'].map(name=>({name,verdict:'PASS',cpu:42,cpu_measure:STEP_CPU_MEASURE}))}));
  const seed=readPreviousStepCpu(summary);
  assert.deepEqual([...seed],[['format',42]]);
  assert.deepEqual([...readCostHistory(file).steps.keys()],['format']);
  assert.equal(writeCostHistory(file,{},seed),undefined);
  assert.equal(readFileSync(legacy,'utf8'),legacyBytes);
  const migrated=readCostHistory(file);
  assert.deepEqual([...migrated.steps.keys()],['format']);
  assert.equal(migrated.jobs.get('build')?.observations[0]?.peak,500);
  assert.deepEqual(rustTestForecast(migrated,['core/a.rs'],8).missing,['workspace','core/a.rs','native']);
});

test('a narrowed tooling step is kept and forecast under its own key, beside the whole step\'s, which it never reads or changes',t=>{
  // 12-29 08:08Z: a landing's reached tooling (9.2 GB at 20 tokens) was forecast from the full check's whole runs, 17.8 GB at 24.
  const file=join(testScratch(t,'narrowed-key'),COST_HISTORY_NAME),narrowed=narrowedSteps({NTS_TOOLING_FILES:'tooling/a.test.ts'}),whole=narrowedSteps({});
  assert.equal(historyKey('tooling',narrowed),'tooling-reached');
  assert.equal(historyKey('tooling',whole),'tooling',"control: a whole run's tooling keeps the step's own key");
  assert.equal(historyKey('format',narrowed),'format');
  const token=(peak:number,tokens:number)=>({unit:'token' as const,peak,tokens});
  assert.equal(writeCostHistory(file,{steps:[{name:historyKey('tooling',whole),verdict:'PASS',cpu:9000,memory:token(740e6,24)}]}),undefined);
  assert.equal(writeCostHistory(file,{steps:[{name:historyKey('tooling',narrowed),verdict:'PASS',cpu:600,memory:token(460e6,20)}]}),undefined);
  const history=readCostHistory(file),shape={unit:'token' as const,width:24};
  assert.deepEqual([...history.steps.keys()].sort(),['tooling','tooling-reached']);
  assert.equal(stepForecast(history,historyKey('tooling',narrowed),shape),460e6*24,'the reached runs alone forecast a narrowed step');
  assert.equal(stepForecast(history,historyKey('tooling',whole),shape),740e6*24,'the whole runs alone forecast a whole step');
});
