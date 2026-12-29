// The one culprit search: from the last green commit to a red one on main's
// first-parent line, which commit turned the given steps red. The controller
// runs it for a core red (service.ts); the rules are culprit.ts's `search`.
// This module supplies the line itself: its candidates, the reverts already
// in it, and newest main for the fix-forward probe.
import { searchAsync, type Main, type Probe, type ProbeRequest, type SearchInput, type SearchResult } from "./culprit.ts";
import { firstParents, revertsIn, type Git } from "./git.ts";

/** What a search asks of the line beyond its commits: what each commit reaches, by the landing's table. */
export type BisectLine = Pick<Main, "reaches" | "reach"> & {
  git: Git;
  /** Each revert found on the line, as the search reads it: the probes take its culprit out. */
  reverted?: (culprit: string, revert: string) => void;
};

/** A search's input: the candidates and their reverts come from the line between `good` and `red`. */
export type BisectInput = Omit<SearchInput, "candidates" | "reverted"> & { red: string };

/**
 * Search the first-parent line after `good` through `red` for the commit
 * that turned `steps` red, measuring with `measure`. The result is a culprit
 * proved red against its green parent, flaky, fixed forward, a range, or held
 * with its reason, each with the probes that decided it.
 */
export async function bisect({ red, ...input }: BisectInput, measure: (...request: ProbeRequest) => Promise<Probe>, line: BisectLine): Promise<SearchResult> {
  const revertsOn = (candidates: readonly string[]) => {
    const reverts = revertsIn(line.git, candidates);
    for (const [culprit, revert] of reverts) line.reverted?.(culprit, revert);
    return reverts;
  };
  const candidates = firstParents(line.git, input.good, red);
  return searchAsync({ ...input, candidates, reverted: revertsOn(candidates) }, measure, {
    commit: () => {
      const main = line.git.commit("refs/heads/main");
      if (!main) throw Error("no main for fix-forward probe");
      return main;
    },
    reaches: line.reaches,
    range: (good, tip) => {
      const candidates = firstParents(line.git, good, tip);
      return { candidates, reverted: revertsOn(candidates) };
    },
    reach: line.reach,
  });
}
