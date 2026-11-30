import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test, type TestContext } from 'node:test';
import { generatedJavaScript } from './generated-javascript.ts';
import { lockStateFile, versionedRecord } from './state-file.ts';
import { fixtureEnvironment } from './test-environment.ts';
import { testScratch } from './test-scratch.ts';
import { startTestUnit, testUserManager } from './test-unit.ts';
import { spawnTest, waitFor } from './test-wait.ts';

const commandEntry = new URL('../differential/command-entry/main.ts', import.meta.url).href;

function stopBarrier(t: TestContext, root: string): string {
  const fifo = join(root, 'until-stopped');
  const made = spawnTest('mkfifo', [fifo], {env: fixtureEnvironment(t), encoding: 'utf8'});
  assert.equal(made.status, 0, made.stderr);
  return fifo;
}

function startLockUnit(t: TestContext, name: string, script: string, settings: readonly string[] = []) {
  const unit = `nts-test-${name}-${randomUUID()}.service`;
  const env = fixtureEnvironment(t);
  const run = startTestUnit(['--unit='+unit, '--collect', '--wait', '--pipe', '--quiet',
    '-p', 'Nice=19', '-p', 'CPUAffinity=0-3 6-31', '-p', 'LimitCORE=0', '-p', 'RuntimeMaxSec=120s',
    '-p', 'TimeoutStopSec=45s', ...settings, process.execPath, script], {env});
  t.after(() => { testUserManager('systemctl', ['stop', unit], {env}); });
  return {...run, stop(args: readonly string[] = ['stop', '--no-block']) {
    const sent = testUserManager('systemctl', [...args, unit], {env, once: true});
    assert.equal(sent.status, 0, sent.stderr);
  }};
}

for (const timing of ['after', 'before'] as const) test(`a unit stop ${timing} the lock helper installs its trap completes the state-file write and exits 143`, async t => {
  const root = testScratch(t, 'state-file-stop');
  const path = join(root, 'history.json'), ready = join(root, 'lock-helper-ready'), bin = join(root, 'bin');
  const prior = {version: 1, state: 'prior'}, next = {version: 1, state: 'complete write'};
  versionedRecord(path, 1, prior);
  mkdirSync(bin);
  if (timing === 'after') writeFileSync(join(bin, 'flock'), `#!/bin/sh
printf ready > ${JSON.stringify(ready)}
exec /usr/bin/flock "$@"
`, {mode: 0o755});
  else writeFileSync(join(bin, 'sh'), `#!/bin/sh
if [ -e ${JSON.stringify(ready)} ]; then exec /usr/bin/sh "$@"; fi
printf ready > ${JSON.stringify(ready)}
read -r stopped < ${JSON.stringify(stopBarrier(t, root))}
`, {mode: 0o755});
  const script = join(root, 'write-state.ts');
  writeFileSync(script, generatedJavaScript(`
import {MessageChannel} from 'node:worker_threads';
import {runAsCommand} from ${JSON.stringify(commandEntry)};
import {versionedRecord} from ${JSON.stringify(new URL('./state-file.ts', import.meta.url).href)};
runAsCommand(import.meta.url, async () => {
  versionedRecord(${JSON.stringify(path)}, 1, ${JSON.stringify(next)});
  new MessageChannel().port1.on('message', () => {});
  await new Promise(() => {});
});
`));
  const unlock = lockStateFile(path);
  assert.ok(unlock);
  const run = startLockUnit(t, 'state-file-stop', script, ['--setenv=PATH='+bin+':'+fixtureEnvironment(t).PATH]);
  try {
    await waitFor('the contended state-file helper', () => existsSync(ready), {stopped: run.stopped});
    assert.deepEqual(JSON.parse(readFileSync(path, 'utf8')), prior);
    // Deliver the stop before releasing contention, so a raw helper cannot
    // finish in the gap between queuing the stop and sending SIGTERM.
    run.stop(['kill', '--kill-whom=all', '--signal=SIGTERM']);
  } finally { unlock(); }
  const result = await run.ended;
  assert.deepEqual([result.status, result.signal], [143, null], result.stdout+result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(path, 'utf8')), next);
});

test('a unit stop interrupts a command-duration lock before TimeoutStopSec', async t => {
  const root = testScratch(t, 'held-file-lock-stop');
  const ready = join(root, 'held-command-ready'), script = join(root, 'hold-command.ts');
  const fifo = stopBarrier(t, root);
  writeFileSync(script, generatedJavaScript(`
import {MessageChannel} from 'node:worker_threads';
import {runAsCommand} from ${JSON.stringify(commandEntry)};
import {runUnderFileLock} from ${JSON.stringify(new URL('../differential/file-lock.ts', import.meta.url).href)};
runAsCommand(import.meta.url, async () => {
  const result = runUnderFileLock(${JSON.stringify(join(root, 'held.lock'))},
    ['sh', '-c', 'printf ready > "$1"; read -r stopped < "$2"', 'held-command', ${JSON.stringify(ready)}, ${JSON.stringify(fifo)}], {encoding: 'utf8'});
  if (result.signal !== 'SIGTERM') throw Error('lock command ended ' + (result.signal ?? result.status) + ': ' + result.stderr);
  new MessageChannel().port1.on('message', () => {});
  await new Promise(() => {});
});
`));
  const run = startLockUnit(t, 'held-file-lock-stop', script);
  await waitFor('the locked command to start', () => existsSync(ready), {stopped: run.stopped});
  run.stop();
  let terminal: Awaited<typeof run.ended> | undefined;
  void run.ended.then(result => { terminal = result; }, () => {});
  await waitFor('the held lock to stop', () => terminal !== undefined, {timeoutMs: 10_000});
  const result = await run.ended;
  assert.deepEqual([result.status, result.signal], [143, null], result.stdout+result.stderr);
});
