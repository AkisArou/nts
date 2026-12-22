// A culprit's revert, made on the newest main, and what asks for it to be
// landed again with a fix: its task's issue, reopened with a comment that
// names the red steps, their logs and the revert, or, for a commit that names
// no issue, the task line the coordinator makes an issue of. A culprit whose
// revert does not apply on main is fixed forward instead: the comment says
// so, once, and the full check awaits that fix on the steps it broke. The revert is
// inverse of the culprit computed in the object store (git.ts), with
// git's own first line, so the next search and the landing check read it as a
// revert of that commit.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { recordPath, SCOPED_RECORD, scopedProgramRecordRevert } from "../differential/oracle-record-paths.ts";
import { issuesNamed } from "../tasks/links.ts";
import { composeReverts, LANDING_SPAN, recordedRevertSpan, type Git, type RevertRange } from "./git.ts";
import type { Part, RecordFailure } from "./state.ts";
import { probeStepRun, type MainProbe, type Probe } from "./culprit.ts";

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
  records?: RecordRevert;
};

type RecordRevert = { rows: Map<string, RecordFailure[]> } | { hold: string };
type RevertProof = { red: Probe; green: Probe };
type RecordStep = { fixtures: string[]; failure: RecordFailure; room?: number };
const PROGRAM_STEPS = new Set(["examples", "rc", "llvm", "llvm-rc", "jvm"]);

function programRecord(fixture: unknown): string | undefined {
  if (typeof fixture !== "string" || !fixture.startsWith("tests/programs/")) return;
  try { return recordPath(fixture); } catch { return undefined; }
}

function stepLog(run: string, step: string): string {
  try { return run ? readFileSync(join(run, `${step}.log`), "utf8") : ""; } catch { return ""; }
}

/** Historical example probes printed a counted, contiguous section of partial fixtures. */
function legacyPartialExamples(text: string): Set<string> | undefined {
  const headings = [...text.matchAll(/^  (\d+) compared only part of their cases:\n((?:    [^\n]*\n)*)/gm)];
  if (!headings.length && /^  \^ lower the partial ceiling in tooling\/gate\/all\.sh to 0$/m.test(text)) return new Set();
  if (headings.length !== 1) return;
  const [, count, body] = headings[0]!;
  const rows = body!.trimEnd().split("\n").map(line => /^    (\S(?:.*?\S)?) {2}\S/.exec(line)?.[1]);
  if (!rows.every(name => name !== undefined) || new Set(rows).size !== Number(count) || rows.length !== Number(count)) return;
  return new Set(rows);
}

function stepRecords(step: string, proof: RevertProof, failures: readonly string[] | undefined): RecordStep | { reason: string } {
  const redRun = probeStepRun(proof.red, step), greenRun = probeStepRun(proof.green, step);
  const evidence = redRun ? join(redRun, `${step}.log`) : "no culprit probe log";
  const hold = (reason: string) => ({ reason: `${reason} (${evidence})` });
  if (!PROGRAM_STEPS.has(step)) return hold("no fixture oracle mapping for this step");
  const failure = {step, evidence, backend: step === "examples" || step === "rc" ? "c" : step === "llvm-rc" ? "llvm" : step};
  // Named rows (including partial coverage losses) were narrowed by the culprit proof.
  // Historical ceiling failures had no frame: recover their identities from both logs.
  if (failures?.length) return {fixtures: failures.map(row => (JSON.parse(row) as string[])[1] ?? ""), failure};
  const red = stepLog(redRun, step);
  if (!red) return hold("culprit proof log unavailable");
  const ceiling = /^  \^ (\d+) example\(s\) compared only part of their cases, ceiling is (\d+)$/m;
  if (/^  \^ .*example\(s\) compared only part of their cases, ceiling is/m.test(red)) {
    const green = stepLog(greenRun, step);
    const excess = ceiling.exec(red), after = legacyPartialExamples(red), before = legacyPartialExamples(green);
    const limit = Number(excess?.[2]);
    if (!excess || !after || after.size !== Number(excess[1]) || after.size <= limit)
      return hold("culprit partial ceiling report unreadable");
    if (!before || ceiling.test(green) || before.size > limit)
      return hold(`parent partial report unreadable or above the ceiling (${greenRun ? join(greenRun, `${step}.log`) : "no parent probe log"})`);
    if ([...before].some(name => !after.has(name))) return hold("a parent partial changed disposition");
    if (/^  \^ (?:fell from|not agreeing, and not allowed by name:|unrecorded unavailable source bindings:)/m.test(red))
      return hold("the partial ceiling is accompanied by another failure");
    return {fixtures: [...after].filter(name => !before.has(name)).map(name => `tests/programs/${name}`),
      failure: {...failure, ceiling: {observed: after.size, limit}}, room: limit - before.size};
  }
  return hold("no complete fixture failure report");
}

/** Resolve every failed step at the proof pair before using any part of the scope. */
export function selectRecordRevert(git: Git, finding: Pick<Finding, "part" | "culprit" | "steps" | "failures">,
  proof: RevertProof): RecordRevert | undefined {
  const { part, culprit, steps } = finding;
  if (part !== "core" || !/^Records-measured-at: [0-9a-f]{40,64}$/m.test(git.run(["log", "-1", "--format=%B", culprit]))) return;
  const candidates = new Map<string, {path: string; claims: RecordStep[]}>(), unmapped: string[] = [];
  for (const step of steps) {
    const fixtures = stepRecords(step, proof, finding.failures?.[step]);
    if ("reason" in fixtures) {
      unmapped.push(`${step}: ${fixtures.reason}`);
      continue;
    }
    if (!fixtures.fixtures.length) unmapped.push(`${step}: no newly failing fixtures (${fixtures.failure.evidence})`);
    for (const fixture of new Set(fixtures.fixtures)) {
      const path = programRecord(fixture);
      if (!path) unmapped.push(`${step}: ${fixture || "unnamed fixture"} has no program oracle shard (${fixtures.failure.evidence})`);
      else candidates.set(fixture, {path, claims: [...candidates.get(fixture)?.claims ?? [], fixtures]});
    }
  }
  if (unmapped.length || !candidates.size) return { hold: unmapped.join("; ") || "no failed fixture rows" };
  const changed = new Set(git.output(["diff", "--name-only", "--no-renames", "-z", "--diff-filter=AM", `${culprit}^1`, culprit]).split("\0"));
  const missing = [...candidates.values()].filter(({path}) => !changed.has(path)).map(({path, claims}) =>
    `the culprit did not add or modify ${path} (${claims.map(({failure}) => failure.evidence).join(", ")})`);
  if (missing.length) return { hold: missing.join("; ") };

  const rows = new Map<string, RecordFailure[]>();
  for (const fixture of [...candidates.keys()].sort()) {
    const {path, claims} = candidates.get(fixture)!;
    // A named failure already requires withholding its shard and spends no
    // room in another backend's partial count.
    if (claims.some(({room}) => room === undefined || room === 0)) {
      rows.set(path, claims.filter(({room}) => room === undefined || room === 0).map(({failure}) => failure));
    } else for (const claim of claims) claim.room = claim.room! - 1;
  }
  return rows.size ? { rows } : { hold: "the proof selected no breaching fixture row" };
}

/** The original scope is also the scope of every retry and clean-line replay. */
export function scopedRevertPaths(message: string): string[] | undefined {
  return scopedProgramRecordRevert(message)?.paths;
}

function recordRevertLines(records: RecordRevert | undefined): string[] {
  if (!records) return [];
  if ("hold" in records) return [`Records revert held: ${records.hold}.`];
  return [
    "Records revert applies the parent versions of these program oracle shards:",
    ...[...records.rows].map(([path, failures]) => `  ${path} (${failures.map(({step}) => step).join(", ")})`),
  ];
}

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

export function revertMessage(finding: Finding, base = finding.main.through, commits: readonly string[] = [finding.culprit], range?: RevertRange): string {
  const runs = finding.probes.length ? `\nProbes: ${finding.probes.join(", ")}.` : "";
  return [
    commits.length > 1 ? `Revert landing span starting at "${finding.subject}"` : `Revert "${finding.subject}"`,
    "",
    ...commits.map(commit => `This reverts commit ${commit}.`),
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
    ...recordRevertLines(finding.records),
    "",
    `Full-check-step: ${finding.steps.join(" ")}`,
    `Full-check-run: ${finding.run}`,
    ...(range && commits.length > 1 ? [`${LANDING_SPAN}${range.parent} ${range.tip}`] : []),
    ...(finding.records && "rows" in finding.records ? [...finding.records.rows.keys()].sort().map(path => SCOPED_RECORD + path) : []),
    "",
  ].join("\n");
}

/** The persisted inverse identifies both the source changes and the issue recipients. */
export function revertIssueScope(git: Git, culprit: string, saved?: string): { commits: readonly string[]; issues: number[] } {
  const span = saved === undefined ? undefined : recordedRevertSpan(saved);
  const commits = span?.commits ?? [culprit];
  const issues = [...new Set(commits.flatMap(commit => issuesNamed(git.run(["log", "-1", "--format=%B", commit]))))];
  return { commits, issues };
}

export function landingSpanLabel(commits: readonly string[]): string | undefined {
  return commits.length > 1 ? `the landing span ${commits.map(commit => `\`${short(commit)}\``).join(", ")}` : undefined;
}

/** The line the coordinator makes an issue of when the finding has no reachable task. */
export function taskLine(finding: Finding, revert: string | null, why?: string, commits: readonly string[] = [finding.culprit]): string {
  const span = landingSpanLabel(commits);
  const done = revert ? `its revert ${short(revert)} is queued first${span ? `, covering ${span}` : ""}` : `its revert does not apply on main (${why ?? "no revert"}): fix it forward`;
  return `- Land ${short(finding.culprit)} ("${finding.subject}") again with a fix: it turned ${finding.steps.join(", ")} red in the full check's ${finding.part} run (${finding.run}); ${done}.`;
}

/** What the full check says on the culprit's issue: the red steps, their logs, the search and the revert. */
export function issueComment(finding: Finding, revert: string | null, why?: string, base = finding.main.through,
  commits: readonly string[] = [finding.culprit]): string {
  const logs = finding.steps.map(step => `\`${join(finding.run, `${step}.log`)}\``).join(", ");
  const probes = finding.probes.length ? `, measured in ${finding.probes.map(run => `\`${run}\``).join(", ")}` : "";
  const span = landingSpanLabel(commits);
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
    ...(span ? [`- The revert covers ${span}.`] : []),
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
export function standDownComment(d: StandDown, span?: string): string {
  return [
    `The full check's revert ${short(d.revert)} of ${short(d.culprit)} ("${d.subject}"), which turned ${d.steps.join(", ")} red in its ${d.part} run, no longer applies on main ${short(d.main)} (${d.why}): it is withdrawn.`,
    "",
    ...(span ? [`- The withdrawn revert would have covered ${span}.`,
      `- Fix the failure forward. The full check awaits a fix for the original culprit on ${d.steps.join(", ")}.`] : [
      `- Fix it forward. Until a commit naming this issue lands after ${short(d.main)}, the full check awaits that fix on ${d.steps.join(", ")}: it searches none of their failures around this commit, and tells this issue nothing more.`]),
    "",
    "The task is open again: fix it forward.",
    "",
  ].join("\n");
}

/** The line the coordinator makes an issue of, when the culprit whose revert stopped applying names none. */
export function standDownLine(d: StandDown, span?: string): string {
  return `- Fix ${short(d.culprit)} ("${d.subject}") forward: it turned ${d.steps.join(", ")} red in the full check's ${d.part} run, and its revert ${short(d.revert)}${span ? ` covering ${span}` : ""} no longer applies on main ${short(d.main)} (${d.why}), so it is withdrawn.`;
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

export type Reverted = { commit: string; span?: readonly string[] } | { conflict: string };

/** The revert of the culprit on top of `main`, or why it cannot be made there. */
export function makeRevert(git: Git, main: string, finding: Finding,
  landedSpan?: (culprit: string) => readonly string[] | undefined): Reverted {
  const records = finding.records;
  if (records && "hold" in records) return { conflict: `records revert held: ${records.hold} (proof ${finding.run})` };
  const paths = records && "rows" in records ? [...records.rows.keys()] : undefined;
  const { culprit } = finding;
  const message = (_culprit: string, commits: readonly string[], range: RevertRange) => revertMessage(finding, main, commits, range);
  const made = composeReverts(git, main, [culprit], message, () => paths);
  if ("commit" in made) return { commit: made.commit };
  if (paths) return { conflict: `${made.conflict} (proof ${finding.run})` };
  if (!made.mergeConflict) return made;
  const span = landedSpan?.(culprit);
  if (!span || span.length < 2 || span[0] !== culprit) return made;
  const parent = git.firstParent(culprit);
  if (!parent) return made;
  const expanded = composeReverts(git, main, [culprit], message, undefined, new Map([[culprit, { parent, tip: span.at(-1)!, commits: span }]]));
  return "commit" in expanded ? { commit: expanded.commit, span } : expanded;
}
