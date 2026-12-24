// Test infrastructure only. Elapsed time can report a hung fixture; it cannot
// prove that a child started, completed, released a token, or produced output.
import { spawnSync, type SpawnSyncOptionsWithStringEncoding, type SpawnSyncReturns } from "node:child_process";
import { setTimeout as poll } from "node:timers/promises";
import { randomUUID } from "node:crypto";
import { closeSync, existsSync, rmSync, watch } from "node:fs";
import { basename, dirname } from "node:path";
import { openHostStateGrant, readUserManagerFault } from "../differential/command-entry/host-state-receipt.ts";
import {testEnvironment} from './test-environment.ts';
import {newTestScratch} from './test-scratch.ts';

export const TEST_HANG_MS = 5 * 60_000;

/**
 * One hang guard shared by successive waits: each wait under it gets only what
 * remains of `limitMs`, so a sequence of named waits ends, by its name, inside
 * an enclosing bound such as node's test timeout.
 */
export type HangDeadline = { readonly limitMs: number; remaining(): number };
export function hangDeadline(limitMs: number): HangDeadline {
  const started = performance.now();
  return { limitMs, remaining: () => Math.max(0, limitMs - (performance.now() - started)) };
}

export async function waitFor(
  what: string,
  ready: () => boolean,
  options: { timeoutMs?: number; deadline?: HangDeadline; stopped?: () => string | undefined } = {},
): Promise<void> {
  if (options.deadline && options.timeoutMs !== undefined) throw new Error(`waitFor ${what}: give a timeout or a shared deadline, not both`);
  const limit = options.deadline?.remaining() ?? options.timeoutMs ?? TEST_HANG_MS;
  const guard = options.deadline ? `${options.deadline.limitMs} ms shared hang guard` : `${limit} ms hang guard`;
  const started = performance.now();
  while (!ready()) {
    const stopped = options.stopped?.();
    if (stopped) throw new Error(`test fixture stopped while waiting for ${what}: ${stopped}`);
    if (performance.now() - started >= limit) throw new Error(`test hung waiting for ${what} (${guard})`);
    await poll(10);
  }
}

/** Wait for an atomic publication in a fixture's existing directory. */
export async function waitForPublishedFile(
  what: string,
  file: string,
  { timeoutMs = TEST_HANG_MS, stopped }: { timeoutMs?: number; stopped?: () => string | undefined } = {},
): Promise<void> {
  const { promise, resolve, reject } = Promise.withResolvers<void>();
  const checkReady = () => {
    if (!existsSync(file)) return false;
    resolve();
    return true;
  };
  const name = basename(file);
  const watcher = watch(dirname(file), (_event, entry) => {
    if (entry === null || entry === name) checkReady();
  });
  watcher.once("error", reject);
  const checkStopped = () => {
    try {
      if (checkReady()) return;
      const reason = stopped?.();
      if (reason !== undefined) reject(new Error(`test fixture stopped while waiting for ${what}: ${reason}`));
    } catch (error) {
      reject(error);
    }
  };
  const guard = setTimeout(() => {
    if (!checkReady()) reject(new Error(`test hung waiting for ${what} (${timeoutMs} ms hang guard)`));
  }, timeoutMs);
  const liveness = stopped ? setInterval(checkStopped, 1_000) : undefined;
  try {
    // Cover a publication before the watch was installed or before it reports its first event.
    checkStopped();
    await promise;
  } finally {
    clearInterval(liveness);
    clearTimeout(guard);
    watcher.close();
  }
}

/** Keep the command's own exit status. A test wrapper timeout is not its result. */
export function testProcessResult<T>(result: SpawnSyncReturns<T>, what: string): SpawnSyncReturns<T> {
  if ((result.error as NodeJS.ErrnoException | undefined)?.code === "ETIMEDOUT") {
    throw new Error(`test hung waiting for ${what} (${TEST_HANG_MS} ms hang guard)\n${result.stdout ?? ""}${result.stderr ?? ""}`, { cause: result.error });
  }
  return result;
}

export function spawnTest(
  command: string,
  args: readonly string[],
  options: Omit<SpawnSyncOptionsWithStringEncoding, "timeout"> & {hostStateReceipt?: false},
  what = [command, ...args.slice(0, 2)].join(" "),
): SpawnSyncReturns<string> {
  const {hostStateReceipt, ...spawnOptions}=options;
  const env=spawnOptions.env??testEnvironment();
  const run=(stdio=spawnOptions.stdio)=>testProcessResult(spawnSync(command,args,{...spawnOptions,env,stdio,timeout:TEST_HANG_MS}),what);
  if(hostStateReceipt===false)return run();
  const {stdio='pipe'}=spawnOptions;
  const [stdin,stdout,stderr,handoff,...extra]=Array.isArray(stdio)?stdio:[stdio,stdio,stdio];
  if(handoff!=null&&handoff!=='ignore')throw Error('spawnTest fd 3 is reserved for the host-state receipt; pass hostStateReceipt: false to use fd 3');
  const grant={directory:newTestScratch('host-state'),nonce:randomUUID(),parent:process.pid};
  try{
    const fd=openHostStateGrant(grant);
    let result:SpawnSyncReturns<string>;
    try{
      result=run([stdin,stdout,stderr,fd,...extra]);
    }finally{closeSync(fd);}
    const fault=readUserManagerFault(grant,result.status);
    if(fault)throw fault;
    return result;
  }finally{rmSync(grant.directory,{recursive:true,force:true});}
}
