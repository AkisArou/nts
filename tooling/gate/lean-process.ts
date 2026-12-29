// A long-lived tooling process that mostly waits or watches (admit.ts, a gate
// run's run.mjs) replaces itself once, at its start, with one that holds
// less, keeping its pid, its arguments and its standard streams
// (process.execve).
//
// Without Node's compile cache, every process that loads TypeScript loads
// the type stripper too: its bundled source, its WebAssembly and their
// memory stay for the life of the process, about 25 MiB of a waiting
// admit.ts's 42, and as much again in each worker thread. A process started
// with the cache warm loads none of it. The cache is the one the gate's
// canonical environment names (`nodeCompileCacheRoot`); a launcher's own is
// kept. A caller adds its V8 flags: admit.ts, which allocates little, a small
// young generation and one helper thread (LEAN_FLAGS) and its heap limit; a
// gate run, which builds its summary in memory (up to 430 MB on a wide run),
// none.
//
// A process that was handed a descriptor never replaces itself (`handedOver`):
// Node marks every inherited descriptor close-on-exec at start-up, so the new
// image would hold one of Node's own in its place. The gate lock a pinned.sh,
// landing or full-check run hands over on descriptor 8 (NTS_GATE_LOCK_FD) then
// names another file, an IPC channel is gone, and a test's host-state grant
// is lost. Such a run keeps what it holds and forgoes the saving.
import { realpathSync } from "node:fs";
import { flushCompileCache } from "node:module";
import { fileURLToPath } from "node:url";
import { hostStateGrantHanded } from "../differential/command-entry/host-state-receipt.ts";
import { nodeCompileCacheRoot } from "./host-environment.ts";

/** V8 flags for a process that allocates little: a 1 MiB young generation and one helper thread. */
export const LEAN_FLAGS = ["--max-semi-space-size=1", "--v8-pool-size=1"] as const;
/** The type stripper's module, in `process.moduleLoadList` once a start had to strip a file the cache did not hold. */
const STRIPPER = "NativeModule internal/deps/amaro/dist/index";
/** Set on the one extra start that follows a start whose cache missed; removed at once, so no child sees it. */
const RESTARTED = "NTS_LEAN_RESTARTED";

/**
 * What this process was handed that a replaced image would lose, or null: the
 * gate lock's descriptor (NTS_GATE_LOCK_FD), an IPC channel
 * (`process.channel`), or a test's host-state grant. A pure function.
 */
export function handedOver(env: NodeJS.ProcessEnv, channel: boolean, grant: boolean): string | null {
  if (env.NTS_GATE_LOCK_FD !== undefined) return `the gate lock on descriptor ${env.NTS_GATE_LOCK_FD} (NTS_GATE_LOCK_FD)`;
  if (channel) return "an IPC channel";
  if (grant) return "a host-state grant";
  return null;
}

/**
 * The flags and environment this process starts again with to run lean, or
 * null when it already does. A pure function.
 */
export function leanExec(execArgv: readonly string[], env: NodeJS.ProcessEnv, flags: readonly string[],
  cacheRoot: () => string): { flags: string[]; env: NodeJS.ProcessEnv } | null {
  const missing = flags.filter(flag => !execArgv.includes(flag));
  // With the cache off (a fixture's modules, test-environment.ts) there is none to gain.
  const off = env.NODE_DISABLE_COMPILE_CACHE !== undefined;
  if (missing.length === 0 && (off || env.NODE_COMPILE_CACHE)) return null;
  return { flags: [...missing, ...execArgv], env: off ? { ...env } : { ...env, NODE_COMPILE_CACHE: env.NODE_COMPILE_CACHE || cacheRoot() } };
}

/**
 * Replaces this process with its lean form when it is `entryUrl`'s command
 * and not lean yet; returns once it is. A lean start keeps what it stripped in
 * the cache at once, and when it had to strip anything (a file changed since
 * the cache last held it) starts once more, from the cache. A process handed
 * a descriptor (`handedOver`) stays as it is. Call it first, before any side
 * effect: nothing of a replaced image survives.
 */
export function leanProcess(entryUrl: string, flags: readonly string[] = []): void {
  const entry = process.argv[1];
  if (entry === undefined || realpathSync(entry) !== realpathSync(fileURLToPath(entryUrl))) return;
  if (handedOver(process.env, process.channel !== undefined, hostStateGrantHanded()) !== null) return;
  const execve = process.execve;
  if (execve === undefined) throw new Error("lean-process: this Node has no process.execve");
  const restart = (flags: readonly string[], env: NodeJS.ProcessEnv) =>
    execve.call(process, process.execPath, [process.argv[0]!, ...flags, ...process.argv.slice(1)], env as Record<string, string>);
  const next = leanExec(process.execArgv, process.env, flags, () => nodeCompileCacheRoot());
  if (next) return restart(next.flags, next.env);
  flushCompileCache();
  const again = process.env[RESTARTED] === undefined && process.env.NODE_DISABLE_COMPILE_CACHE === undefined &&
    (process as unknown as { moduleLoadList?: string[] }).moduleLoadList?.includes(STRIPPER);
  delete process.env[RESTARTED];
  if (again) restart(process.execArgv, { ...process.env, [RESTARTED]: "1" });
}
