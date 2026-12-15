import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { moduleClosure } from './module-closure.ts';
import { fileInput } from './reader-inputs/main.ts';
import { inspectSourceBatches } from './source-facts.ts';
import { slicePlacementProblems, temporaryLaunchProblems } from "./slice-placers.ts";

test("a slice placement outside the reviewed placers is refused; a reviewed placer, a test and a look-alike flag are not", () => {
  const placements = [
    "spawn('systemd-run', ['--user', '--scope', `--slice=${slice}`, '--', 'true']);\n",
    "run(['systemd-run', '--slice', slice, 'true']);\n",
    "start(['Slice', 's', slice]);\n",
    "const unit = `Slice=${slice}`;\n",
    "const args = rankedScopeArgs(rank, env);\n",
    "const args = scopeArgs(cpus, placement, owner);\n",
    "const group = startBoundSlice(slice, owner);\n",
    "const args = toolingSliceArgs(env, rank);\n",
  ];
  for (const source of placements)
    assert.match(slicePlacementProblems("tooling/gate/new-launcher.ts", source).join("\n"), /places work in a named slice; .*requirePlacement/, source);
  assert.deepEqual(slicePlacementProblems("tooling/gate/admit.ts", placements[0]!), []);
  assert.deepEqual(slicePlacementProblems("tooling/gate/new-launcher.test.ts", placements[0]!), []);
  assert.deepEqual(slicePlacementProblems("tooling/census/run262.ts", "const slice1 = argv.includes('--slice1');\n"), []);
});

const {API}=createRequire(import.meta.url)('typescript/sync') as typeof import('typescript/sync');

function launchProblems(file:string,source:string):string[]{
  const api=new API(),problems:string[]=[];
  try{inspectSourceBatches(api,[{file,source}],facts=>problems.push(...temporaryLaunchProblems(facts)));}
  finally{api.close();}
  return problems;
}

test('a raw start cannot bypass the run scratch handoff',()=>{
  const unbound="spawn('systemd-run', ['--user', '--scope', 'true']);";
  const checked="import {temporaryScopeBinding} from '../gate/run-temporary-receipt.ts'; const binding=temporaryScopeBinding(unit, owner); spawn('systemd-run', ['--user', ...binding, 'true']);";
  const known="tooling/chromium/browser.ts";
  assert.match(launchProblems("tooling/gate/new-launcher.ts",unbound).join("\n"),/without a checked binding/);
  assert.match(launchProblems(known,unbound).join("\n"),/without a checked binding/);
  assert.deepEqual(launchProblems(known,checked),[]);
  assert.match(launchProblems(known,checked+'\n'+unbound).join("\n"),/without a checked binding/);
});

test('the Chromium launcher must pass its binding to systemd-run',()=>{
  const file='tooling/chromium/browser.ts';
  const original=readFileSync(fileInput(new URL('../chromium/browser.ts',import.meta.url)),'utf8');
  const unbound=original.replace('...binding, "dbus-run-session"','...[], "dbus-run-session"');
  assert.notEqual(unbound,original);
  assert.deepEqual(launchProblems(file,original),[]);
  assert.match(launchProblems(file,unbound).join("\n"),/tooling\/chromium\/browser\.ts:\d+: .*without a checked binding/);
});

test('the gate step enters its registered supervisor slice',()=>{
  const file='tooling/gate/scopes/step-scope.ts';
  const original=readFileSync(fileInput(new URL('./scopes/step-scope.ts',import.meta.url)),'utf8');
  const unplaced=original.replace(', `--slice=${this.supervisorSlice}`','');
  assert.notEqual(unplaced,original);
  assert.deepEqual(launchProblems(file,original),[]);
  assert.match(launchProblems(file,unplaced).join('\n'),/step-scope\.ts:\d+: .*without a checked binding/);
});

test('nested admit forwards the ranked scope without dropping its caller dependency',()=>{
  const file='tooling/gate/admit.ts';
  const original=readFileSync(fileInput(new URL('./admit.ts',import.meta.url)),'utf8');
  const unbound=original.replace('...placement, ...scopedInvocation','...placement.filter(arg => !arg.startsWith("--property=BindsTo=")), ...scopedInvocation');
  assert.notEqual(unbound,original);
  assert.deepEqual(launchProblems(file,original),[]);
  assert.match(launchProblems(file,unbound).join('\n'),/admit\.ts:\d+: .*without a checked binding/);
});

test('a bound slice must publish its own receipt entry before starting',()=>{
  const file='tooling/gate/scopes/bound-slice.ts';
  const original=readFileSync(fileInput(new URL('./scopes/bound-slice.ts',import.meta.url)),'utf8');
  const publication='  registerRunTemporaryLaunch(slice,boundTo,{env:policy.env});\n';
  const unpublished=original.replace(publication,'');
  const late=unpublished.replace("    control('tooling-setup','start',slice);","    control('tooling-setup','start',slice);\n"+publication);
  assert.notEqual(unpublished,original);
  assert.notEqual(late,unpublished);
  assert.deepEqual(launchProblems(file,original),[]);
  for(const source of [unpublished,late])
    assert.match(launchProblems(file,source).join('\n'),/bound-slice\.ts:\d+: .*without a checked binding/);
});

test('the gate root passes its canonical environment to bound-slice publication',()=>{
  const file='tooling/gate/scopes/step-scope.ts';
  const original=readFileSync(fileInput(new URL('./scopes/step-scope.ts',import.meta.url)),'utf8');
  const unhanded=original.replace('startBoundSlice(this.slice, owner, { rank, env })','startBoundSlice(this.slice, owner, { rank })');
  assert.notEqual(unhanded,original);
  assert.deepEqual(launchProblems(file,original),[]);
  assert.match(launchProblems(file,unhanded).join('\n'),/step-scope\.ts:\d+: gate root must start .* canonical environment/);
});

test('launch modules keep run temporary cleanup and record writers outside their closure',()=>{
  const root=fileURLToPath(new URL('../..',import.meta.url));
  const launchers=[
    new URL('./scopes/bound-slice.ts',import.meta.url),
    new URL('./affinity.ts',import.meta.url),
    new URL('./test-unit.ts',import.meta.url),
  ];
  const entries=launchers.map(url=>relative(root,fileURLToPath(url)));
  const forbidden=moduleClosure(entries,{sourceRoot:root}).filter(path=>
    path==='tooling/gate/run-temporary-lifetime.ts'||path.startsWith('tooling/records/'));
  assert.deepEqual(forbidden,[]);
});
