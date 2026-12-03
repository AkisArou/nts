import assert from "node:assert/strict";
import { createFeed, type CaseToken } from "../gate/admission.ts";
import { acquireToken, runWithToken, releaseToken } from "../gate/tokens.mjs";

/**
 * Run `cells` (a benchmark case's compile on a backend, or its count) on up
 * to `lanes` at once, taken in their order: each holds one of the gate's
 * tokens while it runs (`token`, tokens.mjs's; none outside a gate). The
 * outcomes come back in the cells' order, whatever order the cells ended in,
 * and `ended` hears each as it ends. The first cell that throws stops the
 * feed: the ones running then end, and it is thrown, so nothing is measured
 * past it, as one at a time.
 */
export async function runCells<Cell extends { path: string; backend: string }, Outcome>(cells: readonly Cell[], lanes: number, compile: (cell: Cell, lane: number) => Promise<Outcome>,
  { token = (cell, signal) => acquireToken({ project: cell.path, backend: cell.backend }, signal), ended = () => {} }: {
    token?: (cell: Cell, signal: AbortSignal) => Promise<(() => void) | null>;
    ended?: (cell: Cell, outcome: Outcome) => void;
  } = {}): Promise<Outcome[]> {
  assert.ok(Number.isSafeInteger(lanes) && lanes >= 1, `compile lanes are a whole number of at least 1, not ${lanes}`);
  const outcomes: Outcome[] = new Array(cells.length), stop = new AbortController();
  let failure: { error: unknown } | undefined;
  const failed = (error: unknown) => { failure ??= { error }; stop.abort(); };
  const cellToken: CaseToken = (entry, signal) => token(cells[Number(entry)]!, signal);
  const feed = createFeed(cells.map((_, index) => String(index)), { token: cellToken });
  const lane = async (index: number) => {
    for (;;) {
      let taken: { cell: number; release: () => void } | undefined;
      await feed.feed({ write: (entry, release) => { taken = { cell: Number(entry), release }; }, end: () => {}, exited: () => failure !== undefined, signal: stop.signal });
      if (taken === undefined) return;
      const active=taken;
      try {
        const outcome = await runWithToken(active.release,()=>compile(cells[active.cell]!, index));
        outcomes[taken.cell] = outcome;
        ended(cells[taken.cell]!, outcome);
      } catch (error) {
        failed(error);
      } finally { await releaseToken(taken.release); }
    }
  };
  // Admission and token-release errors must drain the other lanes too:
  // callers own sources and output directories for their whole lifetime.
  await Promise.all(Array.from({ length: Math.min(lanes, cells.length) }, (_, index) => lane(index).catch(failed)));
  if (failure) throw failure.error;
  return outcomes;
}
