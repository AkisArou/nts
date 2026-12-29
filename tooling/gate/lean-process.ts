// A long-lived tooling process that mostly waits or watches (admit.ts) replaces
// itself once, at its start, with one that holds less, keeping its pid, its
// arguments and its standard streams (process.execve).
//
// Without Node's compile cache, every process that loads TypeScript loads
// the type stripper too: its bundled source, its WebAssembly and their
// memory stay for the life of the process, about 25 MiB of a waiting
// admit.ts's 42, and as much again in each worker thread. A process started
// with the cache warm loads none of it. The cache is the one the gate's
// canonical environment names (`nodeCompileCacheRoot`); a launcher's own is
// kept. V8's young generation and its helper threads are sized for a process
// that allocates little (LEAN_FLAGS), and a caller adds its heap limit.
import { realpathSync } from "node:fs";
import { flushCompileCache } from "node:module";
import { fileURLToPath } from "node:url";
import { nodeCompileCacheRoot } from "./host-environment.ts";

/** V8 flags for a process that allocates little: a 1 MiB young generation and one helper thread. */
export const LEAN_FLAGS = ["--max-semi-space-size=1", "--v8-pool-size=1"] as const;
/** The type stripper's module, in `process.moduleLoadList` once a start had to strip a file the cache did not hold. */
const STRIPPER = "NativeModule internal/deps/amaro/dist/index";
/** Set on the one extra start that follows a start whose cache missed; removed at once, so no child sees it. */
const RESTARTED = "NTS_LEAN_RESTARTED";

/**
 * The flags and environment this process starts again with to run lean, or
 * null when it already does. A pure function.
 */
export function leanExec(execArgv: readonly string[], env: NodeJS.ProcessEnv, flags: readonly string[],
  cacheRoot: () => string): { flags: string[]; env: NodeJS.ProcessEnv } | null {
  const missing = flags.filter(flag => !execArgv.includes(flag));
  if (missing.length === 0 && env.NODE_COMPILE_CACHE) return null;
  return { flags: [...missing, ...execArgv], env: { ...env, NODE_COMPILE_CACHE: env.NODE_COMPILE_CACHE || cacheRoot() } };
}

/**
 * Replaces this process with its lean form when it is `entryUrl`'s command
 * and not lean yet; returns once it is. A lean start keeps what it stripped in
 * the cache at once, and when it had to strip anything (a file changed since
 * the cache last held it) starts once more, from the cache. Call it first,
 * before any side effect: nothing of a replaced image survives.
 */
export function leanProcess(entryUrl: string, heapFlags: readonly string[] = []): void {
  const entry = process.argv[1];
  if (entry === undefined || realpathSync(entry) !== realpathSync(fileURLToPath(entryUrl))) return;
  const execve = process.execve;
  if (execve === undefined) throw new Error("lean-process: this Node has no process.execve");
  const restart = (flags: readonly string[], env: NodeJS.ProcessEnv) =>
    execve.call(process, process.execPath, [process.argv[0]!, ...flags, ...process.argv.slice(1)], env as Record<string, string>);
  const next = leanExec(process.execArgv, process.env, [...LEAN_FLAGS, ...heapFlags], () => nodeCompileCacheRoot());
  if (next) return restart(next.flags, next.env);
  flushCompileCache();
  const again = process.env[RESTARTED] === undefined && (process as unknown as { moduleLoadList?: string[] }).moduleLoadList?.includes(STRIPPER);
  delete process.env[RESTARTED];
  if (again) restart(process.execArgv, { ...process.env, [RESTARTED]: "1" });
}
