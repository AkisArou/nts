import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest} from './test-wait.ts';
import {completedStep} from './step-result.ts';

// #1857 was refused with "error: this function has too many lines (102/100)"
// and no file: the clippy step printed each diagnostic's header line alone.
test('the clippy step prints each diagnostic whole, with its place, and leaves out Cargo progress', t => {
  const tree = join(testScratch(t, 'clippy-step'), 'tree');
  copyModuleClosure(['tooling/gate/all.sh'], tree);
  // Clippy's rendered output as Cargo prints it under the gate: progress on
  // stderr, each diagnostic followed by its place and source.
  const rendered = [
    '    Checking nts-core v0.1.0 (/tree/compiler/core)',
    'error: this function has too many lines (102/100)',
    '   --> compiler/core/src/lower/calls.rs:120:5',
    '    |',
    '120 | /     pub fn lower(&mut self) {',
    '    = help: for further information visit https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines',
    '',
    'error: could not compile `nts-core` (lib) due to 1 previous error',
  ];
  writeFileSync(join(tree, 'tooling/gate/clippy.ts'), `process.stderr.write(${JSON.stringify(rendered.join('\n') + '\n')});process.exitCode=101;\n`);
  const ran = spawnTest('sh', [join(tree, 'tooling/gate/all.sh'), '--call', 'clippy'], {cwd: tree, env: fixtureEnvironment(t), encoding: 'utf8'});
  assert.equal(ran.status, 1, ran.stdout + ran.stderr);
  const printed = ran.stdout + ran.stderr;
  for (const line of rendered.slice(1, 6)) assert.ok(printed.includes(line), `printed ${JSON.stringify(line)}:\n${printed}`);
  assert.doesNotMatch(printed, /Checking nts-core/);
  assert.equal(completedStep(ran.status, null, printed).reason,
    'exit 1; first at compiler/core/src/lower/calls.rs:120:5: error: this function has too many lines (102/100)');
});
