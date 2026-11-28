// A narrowed landing step leaves its step's scheduling history unchanged.
//
//   node tooling/gate/tooling-runner.ts tooling/gate/narrowed-steps.test.ts
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {join} from 'node:path';
import {narrowedSteps,wholeSteps} from './narrowed-steps.ts';
import {readCostHistory,stepCpu,writeCostHistory} from './step-scheduling.ts';
import {testScratch} from './test-scratch.ts';
import {STEP_CPU_MEASURE} from './step-time.ts';

test('the landing\'s scopes name the steps it narrowed',()=>{
  assert.deepEqual([...narrowedSteps({NTS_RUST_TARGETS:'compiler/core/src/lib.rs',NTS_TOOLING_FILES:'tooling/a.test.ts'})].sort(),['tests','tooling']);
  assert.deepEqual(wholeSteps(['build','tests','tooling'],{}),['build','tests','tooling']);
  assert.deepEqual(wholeSteps(['build','tests','tooling'],{NTS_RUST_TARGETS:'compiler/core/src/lib.rs'}),['build','tooling']);
});

test('a narrowed run leaves the step\'s recorded CPU and peaks to its whole runs',t=>{
  const file=join(testScratch(t,'narrowed-history'),'steps.json');
  const whole={name:'tests',verdict:'PASS',cpu:5000,cpu_measure:STEP_CPU_MEASURE,memory:{unit:'step' as const,peak:9e9}};
  assert.equal(writeCostHistory(file,{steps:[whole]}),undefined);
  const narrowed={name:'tests',verdict:'PASS',cpu:20,cpu_measure:STEP_CPU_MEASURE,memory:{unit:'step' as const,peak:9e8}};
  const env={NTS_RUST_TARGETS:'compiler/core/tests/integration_memory.rs'};
  assert.equal(writeCostHistory(file,{steps:wholeSteps(['tests'],env).map(()=>narrowed)}),undefined);
  const kept=readCostHistory(file);
  assert.equal(stepCpu(kept).get('tests'),5000,'the next full run\'s budget is its own');
  assert.deepEqual(kept.steps.get('tests')?.memory?.peaks,[9e9]);
  // Counterfactual: recorded, the 1-binary run's CPU becomes the whole step's.
  assert.equal(writeCostHistory(file,{steps:[narrowed]}),undefined);
  assert.equal(stepCpu(readCostHistory(file)).get('tests'),20);
});
