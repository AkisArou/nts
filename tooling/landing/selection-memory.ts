// The memory a landing selection holds (docs/workflow.md, "The machine").
//
// Selecting a commit's owed steps evaluates the rules at both endpoints of
// its range, each in a worker of its own (gate/owed-range.ts), and holds a
// few GiB while it does. It is heavy work, so it starts through the
// machine's line like any other job: under one stable key, whose measured
// history in the tree it selects for says what it still takes, at the rank
// its caller's code names. The landing service's selection is a landing's;
// the dry-run and owed-tests proofs select at an agent's rank, behind a
// waiting landing.
//
// The selection ends before the work it chose starts, which is admitted on
// its own: a landing's slice keeps its headroom for the whole time the
// service runs (live-admission.ts), so nothing waits for a gap between them.
import { admitJob, type JobAdmission, type JobRequest } from "../gate/job-admission.ts";
import { PRIORITY_ENV, type Priority } from "../gate/ranks.ts";

/** Who selects: the landing service or one of the worker proof modes. */
export type SelectionCaller = "service" | "dry-run" | "owed-tests";

/** The selection's name in the scheduling history, the same for every caller. */
export const SELECTION_KEY = "landing-selection";

/** Each caller's rank, from its own code, never from the shell it was started in. */
export const SELECTION_RANK = { service: "landing", "dry-run": "agent", "owed-tests": "agent" } as const satisfies Record<SelectionCaller, Priority>;

/**
 * The job a selection starts as: its key (a whole job: the selection is one
 * process and its endpoint workers), what it says in the line, and the
 * environment it starts in -- `env` with the caller's rank and the target
 * whose history measures it (the tree it selects for: the landing tree's for
 * the service, the agent's own for worker proofs).
 */
export function selectionJob(caller: SelectionCaller, commit: string, target: string, env: NodeJS.ProcessEnv = process.env): { request: JobRequest; env: NodeJS.ProcessEnv } {
  const what = `landing selection of ${commit.slice(0, 12)}${caller === "service" ? "" : ` (--${caller})`}`;
  return { request: { key: SELECTION_KEY, what }, env: { ...env, CARGO_TARGET_DIR: target, [PRIORITY_ENV]: SELECTION_RANK[caller] } };
}

/**
 * Start a selection, waiting its turn at its caller's rank; a wait is said
 * through `report` as it starts. Release it (once, idempotently) when the
 * selection is done; its peak then goes to the key's history. Inside a job
 * already (an `admit.ts` job), it is that one.
 */
export function holdSelection(caller: SelectionCaller, commit: string, target: string,
  options: { env?: NodeJS.ProcessEnv; signal?: AbortSignal; report?: (line: string) => void } = {}): Promise<JobAdmission> {
  const job = selectionJob(caller, commit, target, options.env);
  return admitJob(job.request, { env: job.env, ...(options.signal ? { signal: options.signal } : {}), ...(options.report ? { report: options.report } : {}) });
}

/** End a selection, and wait for its peak to be written. Ending it again does nothing. */
export async function closeSelection(hold: JobAdmission | undefined): Promise<void> {
  if (hold === undefined) return;
  hold.release();
  await hold.closed;
}
