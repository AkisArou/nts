import { spawn, spawnSync, type SpawnOptionsWithoutStdio, type SpawnSyncOptionsWithStringEncoding, type StdioOptions } from 'node:child_process';
import { closeSync, openSync } from 'node:fs';

export type FileLock = { release(): void };
export const FILE_LOCK_WAIT_SECONDS = 10;
// Bound a wedged helper independently of flock's contention timeout.
const LOCK_HELPER_WEDGE_MS = 5 * 60_000;

// Flock waits in real time, even where admission uses a simulated clock.
const now = () => performance.now();
export const fileLockDeadline = (seconds = FILE_LOCK_WAIT_SECONDS) => now() + seconds * 1000;
const secondsLeft = (deadline: number) => Math.floor(deadline - now()) / 1000;

type LockResult = { status: number | null; signal: NodeJS.Signals | null; error?: Error; stderr: string };
const descriptorPipes = ['ignore', 'ignore', 'pipe', null, null, null, null, null] as const;

// An ignored disposition survives exec. Retry if a unit stop reaches the
// short-lived helper before it installs the trap, within the original bound.
export const descriptorLockHelper = {
  command: 'sh',
  prefix: ['-c', `trap '' TERM INT HUP; exec flock "$@"`, 'file-lock'],
  contention: 75,
  handoff: descriptorPipes.length,
} as const;

function descriptorArgs(seconds: number | null): string[] {
  const wait = seconds === null ? ['-n'] : ['-w', String(seconds)];
  return [...descriptorLockHelper.prefix, ...wait, '-E', String(descriptorLockHelper.contention), String(descriptorLockHelper.handoff)];
}
const interrupted = (signal: NodeJS.Signals | null) => signal === 'SIGTERM' || signal === 'SIGINT' || signal === 'SIGHUP';
const descriptorStdio = (fd: number): StdioOptions => [...descriptorPipes, fd];

function acquired(result: LockResult, subject: string): boolean {
  if (result.status === 0) return true;
  if (result.status === descriptorLockHelper.contention) return false;
  throw new Error(`cannot lock ${subject}: ${result.error?.message ?? (result.stderr.trim() || `flock ended ${result.status ?? result.signal}`)}`);
}

/** The parent owns fd and keeps the lock after the helper exits. A try never waits on another holder. */
export function lockDescriptorSync(fd: number, subject: string, deadline = fileLockDeadline(), wait = false): boolean {
  for (;;) {
    const seconds = wait ? secondsLeft(deadline) : null;
    if (seconds !== null && seconds <= 0) return false;
    const result = spawnSync(descriptorLockHelper.command, descriptorArgs(seconds), {
      stdio: descriptorStdio(fd), encoding: 'utf8', timeout: LOCK_HELPER_WEDGE_MS, killSignal: 'SIGKILL',
    });
    if (!interrupted(result.signal) || now() >= deadline) return acquired(result, subject);
  }
}

function waitOnDescriptor(fd: number, seconds: number): Promise<LockResult> {
  return new Promise(resolve => {
    const child = spawn(descriptorLockHelper.command, descriptorArgs(seconds), { stdio: descriptorStdio(fd) });
    let stderr = '', error: Error | undefined;
    child.stderr!.setEncoding('utf8').on('data', (part: string) => { stderr += part; });
    child.once('error', caught => { error = caught; });
    child.once('close', (status, signal) => resolve({ status, signal, error, stderr }));
  });
}

function lease(fd: number): FileLock {
  let held = true;
  return { release() { if (held) { held = false; closeSync(fd); } } };
}

export function lockFileSync(path: string, subject: string, deadline: number, wait = false): FileLock | null {
  const fd = openSync(path, 'a', 0o600);
  let held = false;
  try {
    held = lockDescriptorSync(fd, subject, deadline, wait);
    return held ? lease(fd) : null;
  } finally {
    if (!held) closeSync(fd);
  }
}

/** Flock waits in its child so a caller can keep servicing the event loop. */
export async function waitForFileLock(path: string, subject: string, deadline: number): Promise<FileLock | null> {
  if (secondsLeft(deadline) <= 0) return null;
  const fd = openSync(path, 'a', 0o600);
  let held = false;
  try {
    for (let seconds = secondsLeft(deadline); seconds > 0; seconds = secondsLeft(deadline)) {
      const result = await waitOnDescriptor(fd, seconds);
      if (interrupted(result.signal) && now() < deadline) continue;
      held = acquired(result, subject);
      return held ? lease(fd) : null;
    }
    return null;
  } finally {
    if (!held) closeSync(fd);
  }
}

// These locks live for the whole command. Flock and the command must both
// receive a unit stop with their usual signal dispositions.
const commandArgs = (path: string, command: readonly string[]) => ['--exclusive', path, ...command];

export function spawnUnderFileLock(path: string, command: readonly string[], options: SpawnOptionsWithoutStdio) {
  return spawn('flock', commandArgs(path, command), options);
}

export function runUnderFileLock(path: string, command: readonly string[], options: SpawnSyncOptionsWithStringEncoding) {
  return spawnSync('flock', commandArgs(path, command), options);
}
