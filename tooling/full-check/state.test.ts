import { coverage } from "../bench/own-best-coverage.ts";
import assert from 'node:assert/strict';
import {existsSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {fixtureEnvironment} from '../gate/test-environment.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {spawnTest} from '../gate/test-wait.ts';
import {answerTask,emptyState,layout,newTask,readState,retainTaskHistory,writeState} from './state.ts';

const AT='2026-11-13T01:00:00.000Z';

test('the core evidence retry marker survives state adoption and defaults to absent', t => {
  const file = join(testScratch(t, 'core-approval-retry'), 'state-v2.json');
  const state = emptyState();
  state.core.last_run = { commit: 'a'.repeat(40), run: '/run', verdict: 'red', at: AT, failed: ['native-counts'] };
  writeState(file, state);
  assert.equal(readState(file).core.last_run?.approval_evidence_retry, undefined);

  state.core.last_run.approval_evidence_retry = true;
  writeFileSync(file, JSON.stringify({ ...state, version: 2 }));
  const adopted = readState(file);
  assert.equal(adopted.version, state.version);
  assert.equal(adopted.core.last_run?.approval_evidence_retry, true);
  writeState(file, adopted);
  assert.equal(readState(file).core.last_run?.approval_evidence_retry, true);
});

test('older state has no wide postponement and a full verified SHA survives restart', t => {
  const file = join(testScratch(t, 'wide-postponement'), 'state-v2.json');
  writeState(file, emptyState());
  const state = readState(file);
  assert.equal(state.wide.postponed_for_verified, undefined);
  state.wide.postponed_for_verified = 'a'.repeat(40);
  writeState(file, state);
  assert.equal(readState(file).wide.postponed_for_verified, 'a'.repeat(40));
  delete state.wide.postponed_for_verified;
  writeState(file, state);
  assert.equal(readState(file).wide.postponed_for_verified, undefined);
});

test('a stored due night recovers overdue priority once without rewriting on read', t => {
  for (const version of [1, 2]) {
    const file = join(testScratch(t, 'overdue-reader'), 'state-v2.json');
    const state = emptyState();
    state.nightly = '2026-11-13T03:30:00.000Z';
    state.benchmarks_due = { since: state.nightly, until: '2026-11-14T03:00:00.000Z' };
    state.bench = { commit: 'a'.repeat(40), at: '2026-11-12T03:30:00.000Z', run: '', result: 'not run: the core goes first', measured: false, submitted: null };
    const original = JSON.stringify({ ...state, version });
    writeFileSync(file, original);
    const adopted = readState(file);
    assert.equal(adopted.benchmarks_overdue, true);
    assert.equal(readFileSync(file, 'utf8'), original, 'reading does not publish a migration');
    writeState(file, adopted);
    assert.equal(JSON.parse(readFileSync(file, 'utf8')).benchmarks_overdue, true, 'the next ordinary write retains the inferred marker');
    assert.equal(readState(file).benchmarks_overdue, true);
  }
});

for (const route of ['explicit-false', 'explicit-true', 'measured', 'no-prior', 'not-due'] as const) test(`overdue adoption preserves ${route} state`, t => {
  const file = join(testScratch(t, 'overdue-reader-control'), 'state-v2.json'), state = emptyState();
  state.nightly = '2026-11-13T03:30:00.000Z';
  state.benchmarks_due = { since: state.nightly, until: '2026-11-14T03:00:00.000Z' };
  state.bench = { commit: 'a'.repeat(40), at: '2026-11-12T03:30:00.000Z', run: '', result: 'prior night', measured: route === 'measured', submitted: null };
  if (route === 'explicit-false') state.benchmarks_overdue = false;
  if (route === 'explicit-true') state.benchmarks_overdue = true;
  if (route === 'no-prior') delete state.bench;
  if (route === 'not-due') delete state.benchmarks_due;
  const original = JSON.stringify(state); writeFileSync(file, original);
  assert.equal(readState(file).benchmarks_overdue, route === 'explicit-false' ? false : route === 'explicit-true' ? true : undefined);
  assert.equal(readFileSync(file, 'utf8'), original);
});

for (const version of [0, 4]) test(`overdue adoption cannot bypass protected state version ${version}`, t => {
  const file = join(testScratch(t, 'overdue-version'), 'state-v2.json'), state = emptyState();
  state.benchmarks_due = { since: AT, until: '2026-11-14T03:00:00.000Z' };
  state.bench = { commit: 'a'.repeat(40), at: '2026-11-12T03:30:00.000Z', run: '', result: 'not run', measured: false, submitted: null };
  const original = JSON.stringify({ ...state, version }); writeFileSync(file, original);
  assert.throws(() => readState(file), /version/);
  assert.equal(readFileSync(file, 'utf8'), original);
});

test('legacy task rows migrate once with stable distinct identities and no answers',t=>{
  const root=testScratch(t,'task-migration'),legacy=join(root,'state.json'),file=join(root,'state-v2.json');
  const rows=[{at:AT,line:'- one unhandled report'},{at:AT,line:'- one unhandled report'}];
  const original=JSON.stringify({version:1,core:{},wide:{},culprits:[],probes:[],tasks:rows});
  writeFileSync(legacy,original);
  const migrated=readState(file);
  assert.equal(migrated.version,3);
  assert.deepEqual(migrated.tasks.map(({at,line,answer})=>({at,line,answer})),rows.map(row=>({...row,answer:undefined})));
  assert.notEqual(migrated.tasks[0]!.id,migrated.tasks[1]!.id);
  assert.deepEqual(readState(file).tasks,migrated.tasks);
  assert.equal(existsSync(file),false,'reading a legacy view does not publish a premature migration');
  assert.throws(()=>answerTask(file,migrated.tasks[0]!.id,{issue:592},new Date(AT)),/controller to adopt/);
  writeState(file,migrated);
  assert.equal(readFileSync(legacy,'utf8'),original);
  writeFileSync(legacy,JSON.stringify({version:1,core:{},wide:{},culprits:[],probes:[],tasks:[]}));
  assert.deepEqual(readState(file).tasks,migrated.tasks,'an old-format writer cannot replace v2');
});

for (const version of [1, 2]) test(`a v${version} benchmark publication is adopted once`, t => {
  const file = join(testScratch(t, 'benchmark-publication-adoption'), 'state-v2.json');
  const bench = { commit: 'a'.repeat(40), at: AT, run: '/run', record: '/run/record.json', result: 'submitted',
    outcome: 'submitted', measured: true, submitted: 'b'.repeat(40), attempts: 1, base: 'c'.repeat(40) };
  const original = JSON.stringify({ ...emptyState(), version, bench });
  writeFileSync(file, original);
  const migrated = readState(file);
  assert.deepEqual(migrated.bench_publication, bench);
  assert.equal(migrated.bench?.outcome, 'record');
  assert.equal(migrated.bench.record, undefined);
  assert.equal(readFileSync(file, 'utf8'), original);
  writeState(file, migrated);
  assert.deepEqual(readState(file), migrated);
  assert.equal(migrated.version, 3);
});

test('answers survive a controller publication from before the answer',t=>{
  const file=join(testScratch(t,'task-stale-writer'),'state-v2.json'),state=emptyState();
  state.tasks.push(newTask(state,AT,'- a report'));
  writeState(file,state);
  const stale=readState(file),id=state.tasks[0]!.id;
  const answered=answerTask(file,id,{issue:746},new Date(AT));
  stale.core.last_green={commit:'c'.repeat(40),run:'/run',verdict:'green',at:AT,failed:[]};
  writeState(file,stale);
  assert.deepEqual(readState(file).tasks[0],answered);
  assert.equal(readState(file).core.last_green?.commit,'c'.repeat(40));
  assert.deepEqual(answerTask(file,id,{issue:746},new Date('2026-11-14T01:00:00.000Z')),answered,'the same acknowledgement is idempotent');
  assert.throws(()=>answerTask(file,id,{reason:'a different answer'},new Date(AT)),/already answered/);
  const forged=readState(file);forged.tasks[0]!.line='- another report';
  assert.throws(()=>writeState(file,forged),/immutable identity/);
});

test('only answered history expires by supplied time, without stale resurrection',t=>{
  const file=join(testScratch(t,'task-retention'),'state-v2.json'),state=emptyState();
  const open=newTask(state,'2020-01-01T00:00:00.000Z','- still owed');
  const old=newTask(state,'2026-01-01T00:00:00.000Z','- handled long ago');old.answer={reason:'accounted for',at:'2026-01-02T00:00:00.000Z'};
  const recent=newTask(state,AT,'- handled recently');recent.answer={issue:592,at:AT};
  state.tasks=[open,old,recent];writeState(file,state);
  const stale=readState(file);
  retainTaskHistory(state,new Date('2026-11-14T00:00:00.000Z'));writeState(file,state);
  assert.deepEqual(readState(file).tasks.map(task=>task.id),[open.id,recent.id]);
  writeState(file,stale);
  assert.deepEqual(readState(file).tasks.map(task=>task.id),[open.id,recent.id]);
  const omitted=readState(file);omitted.tasks=[];writeState(file,omitted);
  assert.deepEqual(readState(file).tasks.map(task=>task.id),[open.id,recent.id],'a progress writer cannot silently delete open or retained answered rows');
});

test('answering a withheld oracle row assigns its owner without releasing the row', t => {
  const file = join(testScratch(t, 'withheld-owner'), 'state-v2.json'), state = emptyState();
  const task = newTask(state, AT, '- assign an owner to a withheld row');
  state.tasks.push(task);
  const fixture = 'tests/programs/withheld', commit = 'a'.repeat(40);
  state.withheld_records = [{fixture, shard: `results/oracle-counts/${fixture}.json`, sources: 'b'.repeat(64),
    culprit: commit, found_on: commit, at: AT, failures: [], task: task.id}];
  writeState(file, state);
  const stale = readState(file);
  answerTask(file, task.id, {issue: 592}, new Date(AT));
  writeState(file, stale);
  assert.deepEqual(readState(file).withheld_records, [{...state.withheld_records[0], issue: 592}]);
});

test('a pre-answer snapshot cannot reopen a retired report but keeps its new report',t=>{
  const file=join(testScratch(t,'task-before-answer'),'state-v2.json'),state=emptyState();
  const original=newTask(state,AT,'- the original report');state.tasks.push(original);writeState(file,state);
  const stale=readState(file);
  answerTask(file,original.id,{issue:592},new Date(AT));
  const current=readState(file);retainTaskHistory(current,new Date('2026-12-15T00:00:00.000Z'));writeState(file,current);
  assert.deepEqual(readState(file).tasks,[]);
  assert.equal(readState(file).task_sequence,1,'retirement retains the published high-water');
  const fresh=newTask(stale,'2026-12-15T00:00:00.000Z','- a new report');stale.tasks.push(fresh);
  writeState(file,stale);
  assert.deepEqual(readState(file).tasks.map(task=>task.id),[fresh.id]);
  assert.equal(readState(file).task_sequence,2);
});

test('task row sequences are validated against their retained publication counter',t=>{
  const file=join(testScratch(t,'task-sequence'),'state-v2.json'),state=emptyState();
  state.tasks.push(newTask(state,AT,'- a report'));writeState(file,state);
  const original=readFileSync(file,'utf8');
  for(const counter of [-1,0,1.5]){
    writeFileSync(file,JSON.stringify({...state,task_sequence:counter}));
    assert.throws(()=>readState(file),/invalid task/);
  }
  writeFileSync(file,original);
  const malformed=readState(file);malformed.tasks[0]!.sequence=2;
  assert.throws(()=>writeState(file,malformed),/invalid task/);
  assert.equal(readFileSync(file,'utf8'),original);
});

test('the answer CLI owns only answers and works beside the controller lifetime lock',t=>{
  const env=fixtureEnvironment(t),where=layout(join(env.HOME!,'.cache')),state=emptyState();
  state.tasks=[newTask(state,AT,'- first report'),newTask(state,AT,'- second report')];
  writeState(where.state,state);
  mkdirSync(where.lock);writeFileSync(join(where.lock,'pid'),String(process.pid));
  const call=(args:string[])=>spawnTest(process.execPath,['tooling/full-check/service.ts',...args],{env,encoding:'utf8'});
  let result=call(['--answer',state.tasks[0]!.id,'--issue','592']);
  assert.equal(result.status,0,result.stdout+result.stderr);
  assert.match(result.stdout,/issue #592/);
  result=call(['--answer',state.tasks[1]!.id,'--reason','fixed forward by #746']);
  assert.equal(result.status,0,result.stdout+result.stderr);
  assert.deepEqual(readState(where.state).tasks.map(task=>task.answer?.issue??task.answer?.reason),[592,'fixed forward by #746']);
  assert.equal(readFileSync(join(where.lock,'pid'),'utf8'),String(process.pid));
  result=call(['--answer','f'.repeat(16),'--issue','592']);
  assert.notEqual(result.status,0);assert.match(result.stdout+result.stderr,/unknown task/);
});


test('benchmark coverage accepts old state and rejects malformed persisted values by name', t => {
  const file = join(testScratch(t, 'benchmark-coverage'), 'state-v2.json'), state = emptyState();
  state.bench = { commit: 'a'.repeat(40), at: AT, run: '/run', result: 'old night', measured: true, submitted: null };
  writeState(file, state);
  assert.equal(readState(file).bench?.coverage, undefined);
  const valid = { 'nts C': coverage(80, 100), 'nts LLVM': coverage(0, 100), 'nts JVM': coverage(0, 0) };
  for (const value of [null, valid]) {
    state.bench.coverage = value; writeState(file, state);
    assert.deepEqual(readState(file).bench?.coverage, value);
  }
  for (const malformed of [false, [], {}, { ...valid, 'nts C': null },
    { ...valid, 'nts C': { established: 101, total: 100, verdict: 'green' } },
    { ...valid, 'nts LLVM': { established: 0, total: 100, verdict: 'green' } }]) {
    writeFileSync(file, JSON.stringify({ ...state, bench: { ...state.bench, coverage: malformed } }));
    assert.throws(() => readState(file), /invalid benchmark own-best coverage/);
  }
});
