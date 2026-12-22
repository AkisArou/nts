// The landing queue the full check submits its reverts and records commits to:
// the landing check's own (tooling/landing/queue.ts). A revert goes in first,
// ahead of every change waiting; a records or benchmark commit takes its turn.
// Submitting starts the landing service when none is draining the queue. A
// revert the full check no longer stands behind is withdrawn. The queue's
// answers are read back, so a records commit it refused is seen and retried.
import { LANDING_HOME, Queue, submit, type AnswerOptions, type HoldExpectation, type State, type Submission, type WithdrawOptions } from "../landing/queue.ts";
import type { RevertRange } from "./git.ts";

export type SubmitOptions = {
  first?: boolean; once?: boolean; id?: string; unlessLive?: string; beforeEnqueue?: () => undefined;
  /** Scope a caller's lock to durable enqueue, before waking the landing service. */
  withEnqueue?: <T>(enqueue: () => T) => T;
};
type Observation = AnswerOptions & { wake?: boolean };
/** The landing owner's result, including publication already past withdrawal. */
export type Withdrawal = ReturnType<Queue['withdraw']>;
/** The landing check's answer to a commit: what came of it, when, its message, and main's tip once it landed. */
export type LandingAnswer = { state: State; at: string; message: string; tip?: string; commits?: string[]; hold?: HoldExpectation; withdrawnHold?: string };
type Submitted = Submission | null | void;
export type LandingQueue = {
  submit(commit: string, options: SubmitOptions): Submitted | Promise<Submitted>;
  withdraw(commit: string, options?: WithdrawOptions): Withdrawal;
  /** Observe an entry by ID, or use a SHA for records and legacy culprits. */
  answer(entry: string, options?: Observation): LandingAnswer | "waiting" | null;
  withPublicationLock?(write: () => boolean): boolean;
  /** A queued or running landing prevents new wide work, while held answers do not. */
  busy(): string | null;
  censusReverts?(): { tip: string; culprit: string; range?: RevertRange }[];
};

/**
 * The landing check's queue, as the full check submits to it: every entry is
 * the full check's. `root` (the shared checkout) and `home` (the landing
 * check's state) are this machine's unless a test names its own.
 */
export function landingQueue(where: { root?: string; home?: string } = {}): LandingQueue {
  return {
    submit: (commit, options) => {
      const placement = { first: options.first === true, by: "full-check" };
      if (!options.once) return submit(commit, { ...placement, ...where });
      const queue = new Queue(where.home ?? LANDING_HOME);
      const enqueue = () => queue.submitOnce(commit, { ...options, ...placement });
      const entry = options.withEnqueue ? options.withEnqueue(enqueue) : enqueue();
      return { entry, service: queue.reconcileService(where.root) };
    },
    withdraw: (commit, options) => new Queue(where.home ?? LANDING_HOME).withdraw(commit, options),
    withPublicationLock: write => new Queue(where.home ?? LANDING_HOME).withPublicationLock(write),
    answer: (commit, options) => {
      const queue = new Queue(where.home ?? LANDING_HOME), answer = answerOf(queue, commit, options);
      if (options?.wake !== false && answer === "waiting") queue.reconcileService(where.root);
      return answer;
    },
    censusReverts: () => {
      const queue = new Queue(where.home ?? LANDING_HOME), checking = queue.checking();
      const reverts = queue.results().flatMap(result =>
        result.state === "landed" && result.tip && result.censusRevert
          ? [{ tip: result.tip, culprit: result.censusRevert, range: result.censusRevertRange }] : []);
      const publication = checking?.inventoryPublication;
      // The full check tests ancestry against its measured commit. The queue's
      // atomic publication binding already names the new tip before the CAS.
      if (checking?.phase === "landing" && publication?.censusRevert)
        reverts.push({ tip: publication.tip, culprit: publication.censusRevert, range: publication.censusRevertRange });
      return reverts;
    },
    busy: () => {
      const queue = new Queue(where.home ?? LANDING_HOME);
      const checking = queue.checking();
      const first = checking ?? queue.waiting()[0];
      queue.reconcileService(where.root);
      return first ? `landing ${first.id} is ${checking ? "running" : "queued"}` : null;
    },
  };
}

/**
 * Where the queue has `commit`: "waiting" while it is queued, checked or
 * awaiting an automatic disk retry, its latest answer once it has one, and
 * null when it has no record of it.
 */
export function answerOf(queue: Queue, commit: string, options?: AnswerOptions): LandingAnswer | "waiting" | null {
  const result = queue.answerFor(commit, options);
  if (result === null || result === "waiting") return result;
  return { state: result.state, at: result.at, message: result.message, ...(result.tip ? { tip: result.tip } : {}),
    ...(result.commits && { commits: result.commits }),
    ...(result.state === "held" && result.answerNonce && !result.diskHold ? { hold: { id: result.id, answerNonce: result.answerNonce } } : {}),
    ...(result.withdrawnHold ? { withdrawnHold: result.withdrawnHold } : {}) };
}

/** When the landing check landed each commit it landed: its answer's time, for every commit of the change. */
export function landedTimes(home = LANDING_HOME): Map<string, string> {
  const times = new Map<string, string>();
  for (const result of new Queue(home).results()) {
    if (result.state === "landed") for (const commit of result.commits ?? (result.tip ? [result.tip] : [])) times.set(commit, result.at);
  }
  return times;
}

/** Submit, and say what happened in one line; a failure is reported, not thrown. */
export async function submitTo(queue: Pick<LandingQueue, "submit">, commit: string, options: SubmitOptions): Promise<{ submitted: boolean; line: string }> {
  let receipt: Submitted;
  try {
    receipt = await queue.submit(commit, options);
  } catch (error) {
    return { submitted: false, line: `the landing queue refused ${commit}: ${error instanceof Error ? error.message : String(error)}` };
  }
  // The controller saves the acceptance line in its publication state.
  // Startup diagnostics belong to the log and the queue's current receipt.
  if (receipt?.service?.state === "failed") console.warn(`landing service for ${receipt.entry?.id ?? commit}: ${receipt.service.message}`);
  const line = options.once && (receipt === null || receipt?.entry === null)
    ? `the landing queue already knows ${commit}`
    : `submitted ${commit}${options.first ? " first" : ""} to the landing queue`;
  return { submitted: true, line };
}
