// The tree audit's walk on a thread of its own (tree-walker.ts). A walk is
// synchronous lstat calls; here they cost the runner's event loop nothing.
// Requests arrive on the port in workerData; the parent port carries only the
// service's stop and its final reply (worker-lifecycle.ts).
import { parentPort, workerData, type MessagePort } from "node:worker_threads";
import { TreeAuditError, diffListings, listTree, type TreeListed, type TreeListing } from "./tree-writes.ts";
import { recordWorkerTerminal } from "./worker-lifecycle.ts";
import { hostObservations } from "./host-observations.ts";

export type WalkRequest = { id: number; root: string; excluded: string[] };
/** Only the comparison crosses back: copying a whole listing to the runner's thread cost it 20-40 ms a walk. */
export type WalkReply = { id: number; listed: TreeListed } | { id: number; error: string; audit: boolean };

function startThread(): void {
  const control = parentPort;
  if (!control) throw new Error("tree walker has no parent port");
  const { port, terminal, observations } = workerData as { port: MessagePort; terminal: SharedArrayBuffer; observations: NodeJS.ProcessEnv };
  recordWorkerTerminal(new BigInt64Array(terminal), () => hostObservations(observations).wallNow());
  // The previous listing stays here; a failed listing leaves it as it was.
  let previous: TreeListing | undefined;
  port.on("message", ({ id, root, excluded }: WalkRequest) => {
    let reply: WalkReply;
    try {
      const listing = listTree(root, excluded);
      const changes = previous ? diffListings(previous, listing) : [];
      previous = listing;
      reply = { id, listed: { changes, unreadable: [...listing].filter(([, entry]) => entry.unreadable).map(([path, entry]) => ({ path, reason: entry.unreadable! })) } };
    }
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
