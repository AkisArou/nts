// A culprit's revert, made on the newest main, and what asks for it to be
// landed again with a fix: its task's issue, reopened with a comment that
// names the red steps, their logs and the revert, or, for a commit that names
// no issue, the task line the coordinator makes an issue of. A culprit whose
// revert does not apply on main is fixed forward instead: the comment says
// so, once, and the full check awaits that fix on the steps it broke. The revert is
// `git revert` of the culprit computed in the object store (git.ts), with
// git's own first line, so the next search and the landing check read it as a
// revert of that commit.
import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { composeReverts, type Git } from "./git.ts";
import type { Part } from "./state.ts";
import type { MainProbe } from "./culprit.ts";

export type Finding = {
  part: Part;
  culprit: string;
  subject: string;
  steps: string[];
  /** The red run at the actual searched tip, and the commit it measured. */
  run: string;
  tip: string;
  /** The part's last green commit. */
  good: string;
  /** How many commits the search had to choose from, and the runs it measured. */
  candidates: number;
  /** Search-owned explanation of a deliberately unextended range. */
  note?: string;
  probes: string[];
  /** The as-is observation that established the historical search's pin. */
  main: MainProbe;
  /** A later as-is probe of the failures proved at the culprit. */
  checked?: { commit: string; run: string };
  /** The failures the proof found red, per step. */
  failures?: Record<string, string[]>;
  /** Main moved past the pin: the proof, and why each landing since leaves it standing. */
  moved?: Moved;
};

/** A receipt: the commit measured, and the run that measured it ("" when the search assembled it from earlier runs). */
type Receipt = { commit: string; run: string };

export type Moved = {
  pin: string;
  /** The tip the landings were judged through. */
  check: string;
  /** Red at the culprit and green at its first parent. */
  pair: { red: Receipt; green: Receipt };
  /** The steps the proof found red. */
  steps: string[];
  /** The one probe of the failed steps landings since the pin may reach, and what it found. */
  recheck?: { steps: string[]; run: string; outcome: string };
  /**
   * Each first-parent commit since the pin: the failed steps it may reach,
   * and the steps the owed rules say it reaches (null: unknown, which reaches
   * every step). Absent when the tip does not descend from the pin.
   */
  commits?: { commit: string; reached: string[]; owed: string[] | null }[];
};

const short = (sha: string) => sha.slice(0, 12);

/** Why a proof made at its pin still holds on a main that moved on: one line each, runs set by `path`. */
function movedLines(m: Moved, base: string, path = (run: string) => run): string[] {
  const ran = ({ commit, run }: Receipt) => `${short(commit)} (${run ? `probe ${path(run)}` : "this search's earlier probes"})`;
  return [
    `Main moved past the pin ${short(m.pin)} to ${short(m.check)} during the search. The proof stands: red at ${ran(m.pair.red)}, green at its parent ${ran(m.pair.green)}.`,
    ...(m.recheck ? [`The failed steps those landings may reach, ${m.recheck.steps.join(", ")}, were checked again at ${short(m.check)} (${m.recheck.run ? `probe ${path(m.recheck.run)}` : "no run"}): ${m.recheck.outcome}.`] : []),
    ...m.commits ? m.commits.map(({ commit, reached, owed }) => !reached.length
      ? `${short(commit)} reaches none of ${m.steps.join(", ")}: the owed rules reach ${owed?.join(", ") || "no step"}.`
      : `${short(commit)} ${owed ? "reaches" : "has an unknown reach, so it may reach"} ${reached.join(", ")}: decided by the recheck${m.recheck?.run ? ` (probe ${path(m.recheck.run)})` : ""}.`)
      : [`${short(m.check)} does not descend from the pin, so every failed step was checked again.`],
    ...(base !== m.check ? [`Main moved on to ${short(base)} after ${short(m.check)}: the next full check run judges those commits.`] : []),
  ];
}

export function revertMessage(finding: Finding, base = finding.main.through): string {
  const runs = finding.probes.length ? `\nProbes: ${finding.probes.join(", ")}.` : "";
  return [
    `Revert "${finding.subject}"`,
    "",
    `This reverts commit ${finding.culprit}.`,
    "",
    `The full check's ${finding.part} run was red at ${short(finding.tip)} in`,
    `${finding.steps.join(", ")} (run ${finding.run}). Among the ${finding.candidates}`,
    `commit(s) since the last green ${finding.part} run at ${short(finding.good)}, the culprit`,
    `search found ${short(finding.culprit)} to be the first red one.${runs}`,
    ...(finding.note ? [finding.note] : []),
    `Newest main remained red at ${short(finding.main.commit)} (probe ${finding.main.run}),`,
    `valid through ${short(finding.main.through)} by the owed rules.`,
    ...(finding.checked ? [`The culprit's failures repeated at ${short(finding.checked.commit)} (probe ${finding.checked.run}).`] : []),
    ...(finding.moved ? movedLines(finding.moved, base) : []),
    ...(base !== finding.main.through ? [`Revert composed on main at ${short(base)}.`] : []),
    "",
    `Full-check-step: ${finding.steps.join(" ")}`,
    `Full-check-run: ${finding.run}`,
    "",
  ].join("\n");
}

/** The line the coordinator makes an issue of, for a culprit whose commit names none. */
export function taskLine(finding: Finding, revert: string | null, why?: string): string {
  const done = revert ? `its revert ${short(revert)} is queued first` : `its revert does not apply on main (${why ?? "no revert"}): fix it forward`;
  return `- Land ${short(finding.culprit)} ("${finding.subject}") again with a fix: it turned ${finding.steps.join(", ")} red in the full check's ${finding.part} run (${finding.run}); ${done}.`;
}

/** What the full check says on the culprit's issue: the red steps, their logs, the search and the revert. */
export function issueComment(finding: Finding, revert: string | null, why?: string, base = finding.main.through): string {
  const logs = finding.steps.map(step => `\`${join(finding.run, `${step}.log`)}\``).join(", ");
  const probes = finding.probes.length ? `, measured in ${finding.probes.map(run => `\`${run}\``).join(", ")}` : "";
  return [
    `The full check found that ${short(finding.culprit)} ("${finding.subject}") turned ${finding.steps.join(", ")} red in its ${finding.part} run at ${short(finding.tip)}.`,
    "",
    `- The logs: ${logs}.`,
    `- The culprit search chose it among the ${finding.candidates} commit(s) since the last green ${finding.part} run at ${short(finding.good)}${probes}.`,
    ...(finding.note ? [`- ${finding.note}`] : []),
    `- Newest main was still red at ${short(finding.main.commit)} (probe \`${finding.main.run}\`), valid through ${short(finding.main.through)} by the owed rules.`,
    ...(finding.checked ? [`- The culprit's failures repeated at ${short(finding.checked.commit)} (probe \`${finding.checked.run}\`).`] : []),
    ...(finding.moved ? movedLines(finding.moved, base, run => `\`${run}\``).map(line => `- ${line}`) : []),
    ...(base !== finding.main.through ? [`- Revert applicability was checked on main at ${short(base)}.`] : []),
    ...(revert ? [`- Its revert, ${short(revert)}, is queued first in the landing check.`] : [
      `- Its revert does not apply on main (${why ?? "no revert"}), so it is not reverted: fix it forward.`,
      `- Until a commit naming this issue lands after ${short(base)}, the full check awaits that fix on ${finding.steps.join(", ")}: it searches none of their failures around this commit, and tells this issue nothing more.`,
    ]),
    "",
    revert ? "The task is open again: land it again with a fix." : "The task is open again: fix it forward.",
    "",
  ].join("\n");
}

/** A queued revert that no longer applies on main: what was withdrawn, and the fix forward the full check now awaits. */
export type StandDown = { part: Part; culprit: string; subject: string; steps: string[]; revert: string; main: string; why: string };

/** What the full check says on the culprit's issue when its queued revert stops applying on main. */
export function standDownComment(d: StandDown): string {
  return [
    `The full check's revert ${short(d.revert)} of ${short(d.culprit)} ("${d.subject}"), which turned ${d.steps.join(", ")} red in its ${d.part} run, no longer applies on main ${short(d.main)} (${d.why}): it is withdrawn.`,
    "",
    `- Fix it forward. Until a commit naming this issue lands after ${short(d.main)}, the full check awaits that fix on ${d.steps.join(", ")}: it searches none of their failures around this commit, and tells this issue nothing more.`,
    "",
    "The task is open again: fix it forward.",
    "",
  ].join("\n");
}

/** The line the coordinator makes an issue of, when the culprit whose revert stopped applying names none. */
export function standDownLine(d: StandDown): string {
  return `- Fix ${short(d.culprit)} ("${d.subject}") forward: it turned ${d.steps.join(", ")} red in the full check's ${d.part} run, and its revert ${short(d.revert)} no longer applies on main ${short(d.main)} (${d.why}), so it is withdrawn.`;
}

/** gh in the repository at `root`: its arguments, and what to read on stdin. */
export type Gh = (args: readonly string[], input?: string) => { status: number; stderr: string };

export function ghIn(root: string, env: NodeJS.ProcessEnv = process.env): Gh {
  return (args, input) => {
    const r = spawnSync("gh", args, { cwd: root, env, encoding: "utf8", input });
    return { status: r.error ? -1 : r.status ?? 1, stderr: (r.error?.message ?? r.stderr ?? "").trim() };
  };
}

/**
 * Comment on issue `n`, then reopen it. The comment goes first, on its own:
 * a task landed in slices leaves its issue open, and is told all the same.
 */
export function reopenIssue(gh: Gh, n: number, comment: string): { ok: boolean; line: string } {
  const commented = gh(["issue", "comment", String(n), "--body-file", "-"], comment);
  if (commented.status !== 0) return { ok: false, line: `issue #${n} was not told: ${commented.stderr || `gh exited ${commented.status}`}` };
  const reopened = gh(["issue", "reopen", String(n)]);
  if (reopened.status !== 0) return { ok: false, line: `issue #${n} was told, but not reopened: ${reopened.stderr || `gh exited ${reopened.status}`}` };
  return { ok: true, line: `issue #${n} is open again, with the red steps, their logs and the revert` };
}

export type Reverted = { commit: string } | { conflict: string };

/** The revert of the culprit on top of `main`, or why it cannot be made there. */
export function makeRevert(git: Git, main: string, finding: Finding): Reverted {
  return composeReverts(git, main, [finding.culprit], () => revertMessage(finding, main));
}
