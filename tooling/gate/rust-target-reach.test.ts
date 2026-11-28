import assert from 'node:assert/strict';
import {test} from 'node:test';
import {binariesRun,narrowReplay,owedRustTargets,pathAttributes,rustTargetReach,type RustTargetGraph,type RustTargetPackage} from './rust-target-reach.ts';

const target=(pkg:string,kind:string,name:string,source:string)=>({package:pkg,kind,name,source});
// A small workspace with the shapes the real one has: a library graph, a
// dev-only edge, a harness with a shared helper, and a test that runs the CLI
// binary of a package it has no Cargo edge to.
const packages:RustTargetPackage[]=[
  {name:'common',directory:'compiler/common',targets:[target('common','lib','common','compiler/common/src/lib.rs')],dependencies:[]},
  {name:'backend',directory:'compiler/backend',targets:[target('backend','lib','backend','compiler/backend/src/lib.rs'),target('backend','test','integration','compiler/backend/tests/integration.rs')],
    dependencies:[{directory:'compiler/common',kind:'normal'}]},
  {name:'builder',directory:'build',targets:[target('builder','lib','builder','build/src/lib.rs')],dependencies:[{directory:'compiler/backend',kind:'dev'}]},
  {name:'cli',directory:'tooling/cli',targets:[target('cli','bin','nts','tooling/cli/src/main.rs'),target('cli','test','integration','tooling/cli/tests/integration.rs')],
    dependencies:[{directory:'compiler/backend',kind:'normal'}]},
  {name:'differential',directory:'tooling/differential',targets:[target('differential','lib','differential','tooling/differential/src/lib.rs'),target('differential','test','integration','tooling/differential/tests/integration.rs')],
    dependencies:[{directory:'compiler/common',kind:'normal'}]},
  {name:'lone',directory:'tooling/lone',targets:[target('lone','lib','lone','tooling/lone/src/lib.rs')],dependencies:[]},
];
const graph=(binaryRuns:[string,string[]][]=[['tooling/differential/tests/whole_program.rs',['nts']]]):RustTargetGraph=>({packages,
  harnessFiles:new Map([
    ['compiler/backend/tests/integration.rs',['compiler/backend/tests/integration.rs']],
    ['compiler/backend/tests/emit.rs',['compiler/backend/tests/integration.rs']],
    ['compiler/test-support/scratch.rs',['compiler/backend/tests/integration.rs','tooling/cli/tests/integration.rs']],
    ['tooling/differential/tests/whole_program.rs',['tooling/differential/tests/integration.rs']],
  ]),
  includers:new Map([['compiler/test-support/self_test.rs',['tooling/differential/src/lib.rs']]]),
  binaryRuns:new Map(binaryRuns)});
const sorted=(set:Set<string>|null)=>set?[...set].sort():null;

test('a library change owes its targets and its dependents\' by every Cargo kind',()=>{
  const reach=rustTargetReach(graph());
  assert.deepEqual(sorted(reach.ofSource('compiler/backend/src/emit.rs')),
    ['build/src/lib.rs','compiler/backend/src/lib.rs','compiler/backend/tests/integration.rs','tooling/cli/src/main.rs','tooling/cli/tests/integration.rs','tooling/differential/tests/integration.rs']);
  // `builder` reaches backend only through a dev-dependency; its tests still link it.
  assert.ok(reach.ofPackage('compiler/backend').has('build/src/lib.rs'));
  assert.deepEqual(sorted(reach.ofSource('tooling/lone/src/lib.rs')),['tooling/lone/src/lib.rs']);
});

test('a test that runs another package\'s binary is owed by that binary\'s whole closure',()=>{
  // The counterfactual: without the binary scan, a backend change misses the
  // differential harness whose whole-program tests run the compiler.
  const missing=rustTargetReach(graph([])).ofSource('compiler/backend/src/emit.rs');
  assert.ok(!missing?.has('tooling/differential/tests/integration.rs'));
  for(const changed of ['compiler/backend/src/emit.rs','compiler/common/src/lib.rs','tooling/cli/src/main.rs'])
    assert.ok(rustTargetReach(graph()).ofSource(changed)?.has('tooling/differential/tests/integration.rs'),changed);
});

test('a harness case owes only its harness, and a shared helper every harness compiling it',()=>{
  const reach=rustTargetReach(graph());
  assert.deepEqual(sorted(reach.ofSource('compiler/backend/tests/emit.rs')),['compiler/backend/tests/integration.rs']);
  // A test module no harness declares stays within its package's harnesses.
  assert.deepEqual(sorted(reach.ofSource('compiler/backend/tests/emit/nested.rs')),['compiler/backend/tests/integration.rs']);
  assert.deepEqual(sorted(reach.ofSource('compiler/test-support/scratch.rs')),['compiler/backend/tests/integration.rs','tooling/cli/tests/integration.rs']);
  // Outside every package, a `#[path]` includer carries its own reach.
  assert.deepEqual(sorted(reach.ofSource('compiler/test-support/self_test.rs')),['tooling/differential/src/lib.rs','tooling/differential/tests/integration.rs']);
  assert.equal(reach.ofSource('compiler/test-support/unused.rs'),null);
});

test('source scans name the binaries a file runs and the modules it includes by path',()=>{
  assert.deepEqual(binariesRun('Command::new(env!("CARGO_BIN_EXE_nts-bench")); std::env::var("NTS_BIN"); join("target/release/nts-suite")'),['nts','nts-bench','nts-suite']);
  assert.deepEqual(binariesRun('let NTS_BINARY = 1;'),[]);
  assert.deepEqual(pathAttributes('compiler/core/tests/integration_scalars.rs','#[path = "scalars.rs"] mod scalars;\n#[path = "../../test-support/scratch.rs"]\nmod scratch;'),
    ['compiler/core/tests/scalars.rs','compiler/test-support/scratch.rs']);
});

test('a narrowed run replays only the owed targets\' binaries, and a target with none is a stale list',()=>{
  const binaries=[{exe:'/t/deps/integration-1',source:'compiler/backend/tests/integration.rs'},{exe:'/t/deps/backend-2',source:'compiler/backend/src/lib.rs'},{exe:'/t/deps/nts-3',source:'tooling/cli/src/main.rs'}];
  const source=(row:{source:string})=>row.source;
  assert.deepEqual(narrowReplay(binaries,source,undefined).replayed,binaries,'no list replays every binary');
  const owed=owedRustTargets('compiler/backend/tests/integration.rs\ntooling/cli/src/main.rs\n');
  assert.deepEqual(narrowReplay(binaries,source,owed),{replayed:[binaries[0],binaries[2]],missing:[]});
  assert.deepEqual(narrowReplay(binaries,source,owedRustTargets('tooling/gone/tests/integration.rs')).missing,['tooling/gone/tests/integration.rs']);
  assert.equal(owedRustTargets(''),undefined);
  for(const bad of ['../outside.rs','compiler/core','a b.rs','/abs/lib.rs'])assert.throws(()=>owedRustTargets(bad),/not a target's root source/,bad);
});

test('a harness layout the graph cannot attribute leaves every source unattributed, so it owes every target',()=>{
  const reach=rustTargetReach({...graph(),problem:'the Rust test layout: case new_case.rs has 0 owners'});
  assert.equal(reach.ofSource('compiler/backend/tests/emit.rs'),null);
  assert.match(reach.problem??'',/0 owners/);
});
