// The one culprit search: from the last green commit to a red one on main's
// first-parent line, which commit turned the given steps red. The controller
// runs it for a core red (service.ts); the rules are culprit.ts's `search`.
// This module supplies the line itself: its candidates, the reverts already
// in it, and newest main for the fix-forward probe.
//
// As a command it asks the controller for a search, which it runs between
// its other work (service.ts `runBisect`) and answers in its state:
//
//   node tooling/full-check/bisect.ts --step <step>... --green <commit> --red <commit> [--revert]
//   node tooling/full-check/bisect.ts --withdraw <key>
//
// Asking again prints the request and, once the search ends, its result.
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { hostObservations } from "../gate/host-observations.ts";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { askBisect, layout, withdrawBisect } from "./state.ts";
import { searchAsync, type Main, type Probe, type ProbeRequest, type SearchInput, type SearchResult } from "./culprit.ts";
import { firstParents, Git, onFirstParent, revertsIn } from "./git.ts";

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

runAsCommand(import.meta.url, async () => {
  const { values: { step: steps = [], green, red, revert, withdraw } } = parseArgs({ options: {
    step: { type: "string", multiple: true }, green: { type: "string" }, red: { type: "string" }, revert: { type: "boolean" }, withdraw: { type: "string" } } });
  const file = layout().state;
  if (withdraw) {
    console.log(withdrawBisect(file, withdraw) ? `withdrew ${withdraw}` : `no request ${withdraw}`);
    return 0;
  }
  const git = new Git(resolve(dirname(fileURLToPath(import.meta.url)), "../..")), main = git.commit("refs/heads/main");
  const [good, bad] = [green && git.commit(green), red && git.commit(red)];
  if (!steps.length || !good || !bad || !main) throw Error("usage: bisect.ts --step <step>... --green <commit> --red <commit> [--revert] | --withdraw <key>");
  if (!git.isAncestor(good, bad) || !onFirstParent(git, bad, main)) throw Error(`${red} is not on main's first parents after ${green}`);
  const request = askBisect(file, { steps, green: good, red: bad, ...(revert ? { revert } : {}) }, new Date(hostObservations().wallNow()));
  const answer = !request.result ? "waiting for the full check" : request.revert && request.finding && !request.reverted
    ? `${request.result}; its revert waits for the full check` : [request.result, request.reverted].filter(Boolean).join("; ");
  console.log(`${request.key}: ${request.steps.join(", ")} from ${good.slice(0, 12)} to ${bad.slice(0, 12)}${request.revert ? ", reverting a culprit" : ""}: ${answer}`);
  return 0;
});
