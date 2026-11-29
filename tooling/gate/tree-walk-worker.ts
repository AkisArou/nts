// The tree audit's walk on a thread of its own (tree-walker.ts). A walk is
// synchronous lstat calls; here they cost the runner's event loop nothing.
// Requests arrive on the port in workerData; the parent port carries only the
// service's stop and its final reply (worker-lifecycle.ts).
import { parentPort, workerData, type MessagePort } from "node:worker_threads";
import { TreeAuditError, listTree } from "./tree-writes.ts";
import { recordWorkerTerminal } from "./worker-lifecycle.ts";
import { hostObservations } from "./host-observations.ts";

export type WalkRequest = { id: number; root: string; excluded: string[] };
export type WalkReply = { id: number; listing: ReturnType<typeof listTree> } | { id: number; error: string; audit: boolean };

function startThread(): void {
  const control = parentPort;
  if (!control) throw new Error("tree walker has no parent port");
  const { port, terminal, observations } = workerData as { port: MessagePort; terminal: SharedArrayBuffer; observations: NodeJS.ProcessEnv };
  recordWorkerTerminal(new BigInt64Array(terminal), () => hostObservations(observations).wallNow());
  port.on("message", ({ id, root, excluded }: WalkRequest) => {
    let reply: WalkReply;
    try { reply = { id, listing: listTree(root, excluded) }; }
    catch (error) { reply = { id, error: (error as Error).message, audit: error instanceof TreeAuditError }; }
    port.postMessage(reply);
  });
  control.on("message", (message: { kind?: unknown }) => {
    if (message?.kind !== "stop") throw new Error("tree walker received an unknown message");
    port.close();
    control.postMessage({ kind: "stopped", peak: 0 });
    control.close();
  });
}

startThread();
