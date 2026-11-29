// The tree audit's walk, run on a worker thread (tree-walk-worker.ts): the
// synchronous walk's speed, and none of its stall. On the runner's own thread
// a listing of a pool tree blocked starting steps, bound timers and memory
// samplers for 0.1-0.5 s each step end; a walk on promises kept the loop free
// but took three to five times as long, and a step's dependents and the run's
// memory wait for its listing. One walk at a time is the audit's own rule
// (tree-writes.ts), so one thread serves them all. The thread keeps the
// previous listing and sends back only the comparison: copying a whole
// listing to the runner's thread cost it 20-40 ms a walk.
import { MessageChannel, Worker } from "node:worker_threads";
import { TreeAuditError, type TreeListed } from "./tree-writes.ts";
import { newWorkerTerminal, workerDrainClock, workerLifecycle } from "./worker-lifecycle.ts";
import { hostObservationEnvironment } from "./host-observations.ts";
import type { WalkReply, WalkRequest } from "./tree-walk-worker.ts";

const WORKER = new URL("./tree-walk-worker.ts", import.meta.url);

export type TreeWalker = {
  /** A listing on the walker's thread, compared there with its previous one (a TreeLister). A walker that failed fails every listing as the audit's own failure. */
  list(root: string, excluded: readonly string[]): Promise<TreeListed>;
  /** Stops the thread once no listing is outstanding; `closed` settles when it has. */
  stop(): void;
  closed: Promise<void>;
};

export function startTreeWalker(env: NodeJS.ProcessEnv, report: (line: string) => void): TreeWalker {
  const terminal = newWorkerTerminal(), channel = new MessageChannel();
  const worker = new Worker(WORKER, { execArgv: [], workerData: { port: channel.port2, terminal: terminal.buffer, observations: hostObservationEnvironment(env) }, transferList: [channel.port2] });
  const lifecycle = workerLifecycle(worker, "tree walker", report, workerDrainClock(env), terminal);
  const waiting = new Map<number, { resolve: (listed: TreeListed) => void; reject: (error: Error) => void }>();
  let next = 0, broken: string | undefined;
  // An outstanding listing holds the runner's event loop, as the walk on its
  // own thread did; an idle walker never keeps the process alive.
  const settle = () => { if (waiting.size === 0) channel.port1.unref(); };
  const breakAll = (why: string) => {
    broken ??= why;
    for (const [, request] of waiting) request.reject(new TreeAuditError(`the tree audit's walker ${broken}`));
    waiting.clear();
    settle();
  };
  channel.port1.on("message", (reply: WalkReply) => {
    const request = waiting.get(reply.id);
    if (!request) return;
    waiting.delete(reply.id);
    settle();
    if ("listed" in reply) request.resolve(reply.listed);
    // An audit error is the tree's or the walk's, as listTree says; any other is the walker's.
    else request.reject(reply.audit ? new TreeAuditError(reply.error) : new TreeAuditError(`the tree audit's walker failed: ${reply.error}`));
  });
  channel.port1.unref();
  worker.on("error", (error: Error) => breakAll(`failed: ${error.message}`));
  worker.on("exit", code => breakAll(`exited (status ${code})`));
  return {
    list(root, excluded) {
      if (broken) return Promise.reject(new TreeAuditError(`the tree audit's walker ${broken}`));
      const id = next++;
      return new Promise<TreeListed>((resolve, reject) => {
        waiting.set(id, { resolve, reject });
        channel.port1.ref();
        channel.port1.postMessage({ id, root, excluded: [...excluded] } satisfies WalkRequest);
      });
    },
    stop() { channel.port1.close(); lifecycle.stop(); },
    closed: lifecycle.closed,
  };
}
