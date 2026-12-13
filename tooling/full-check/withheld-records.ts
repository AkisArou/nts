import { RECORDS } from "../differential/oracle-record-paths.ts";
import { oracleSourceDigests } from "../differential/oracle-source-digests.ts";
import type { Delta, DeltaRow } from "../records/delta.ts";
import { oracleOwnerFixActive, type OracleOwnerFix } from "../records/oracle-owner-fix.ts";
import { issuesNamed } from "../tasks/links.ts";
import type { Git } from "./git.ts";
import type { RecordFailure, WithheldRecord } from "./state.ts";

/** Use the latest source change's issue if it names a single owner. */
function ownerOf(git: Git, commit: string, fixture: string): number | undefined {
  const message = git.output(["--literal-pathspecs", "log", "--first-parent", "-1", "--format=%B", commit, "--", fixture]);
  const issues = issuesNamed(message);
  return issues.length === 1 ? issues[0] : undefined;
}

export function withholdRecords(git: Git, culprit: string, main: string, at: string, scope: ReadonlyMap<string, RecordFailure[]>): WithheldRecord[] {
  const fixtures = [...scope.keys()].map(shard => shard.slice(RECORDS.length + 1, -".json".length));
  const digests = oracleSourceDigests(git.cwd, fixtures, {commit: culprit, env: git.env});
  return [...scope].map(([shard, failures], index) => {
    const fixture = fixtures[index]!, sources = digests.get(fixture);
    if (!sources) throw Error(`source identity unavailable for ${fixture}`);
    const issue = ownerOf(git, culprit, fixture);
    return {fixture, shard, sources, culprit, found_on: main, at, failures, ...(issue !== undefined ? {issue} : {})};
  });
}

export function withheldRecordProof(row: WithheldRecord): string {
  return row.failures.map(({step, backend, ceiling, evidence}) => {
    const target = step === backend ? step : `${step} on ${backend}`;
    return `${target}${ceiling ? ` (${ceiling.observed} partials, ceiling ${ceiling.limit})` : " (named fixture failure)"}, ${evidence}`;
  }).join("; ");
}

type EligibleRecord = { hold: WithheldRecord; row: DeltaRow; ownerFix?: OracleOwnerFix };

export function filterWithheldRecords(git: Git, main: string, measured: string, delta: Delta, held: readonly WithheldRecord[]):
  { delta: Delta; withheld: WithheldRecord[]; eligible: EligibleRecord[] } {
  const byShard = new Map(held.map(row => [row.shard, row]));
  const matched = delta.rows.filter(row => row.kind === "oracle-counts" && byShard.get(row.record)?.fixture === row.case);
  const changed = matched.filter(row => byShard.get(row.record)!.sources !== row.sources);
  const digests = oracleSourceDigests(git.cwd, changed.map(row => row.case), {commit: main, env: git.env});
  const fixActive = oracleOwnerFixActive(git, measured, main);
  const withheld: WithheldRecord[] = [], eligible: EligibleRecord[] = [];
  for (const candidate of matched) {
    const row = byShard.get(candidate.record)!;
    const changedSource = candidate.sources !== row.sources && candidate.sources === digests.get(candidate.case);
    if (changedSource) {
      eligible.push({hold: row, row: candidate});
      continue;
    }
    const ownerFix = row.issue === undefined ? undefined : {fixture: row.fixture, foundOn: row.found_on, issue: row.issue};
    if (ownerFix && fixActive(ownerFix)) eligible.push({hold: row, row: candidate, ownerFix});
    else withheld.push(row);
  }
  const heldPaths = new Set(withheld.map(row => row.shard));
  return { delta: {...delta, rows: delta.rows.filter(row => !heldPaths.has(row.record))}, withheld, eligible };
}

const contains = (git: Git, commit: string, row: DeltaRow) => {
  const blob = git.try(["cat-file", "blob", `${commit}:${row.record}`]);
  return blob.status === 0 && blob.stdout === row.after;
};

/** A successful landing of other rows is not evidence that this shard was published. */
export function landedWithheldRecords(git: Git, main: string, measured: string, delta: Delta, held: readonly WithheldRecord[],
  submitted: string, tip: string, commits: readonly string[]): WithheldRecord[] {
  if (!git.isAncestor(tip, main)) return [];
  const wrote = (commit: string, row: DeltaRow) => contains(git, commit, row) && !contains(git, `${commit}^1`, row);
  return filterWithheldRecords(git, main, measured, delta, held).eligible
    .filter(({row}) => wrote(submitted, row) && contains(git, main, row) && contains(git, tip, row) &&
      commits.some(commit => git.isAncestor(commit, tip) && wrote(commit, row)))
    .map(({hold}) => hold);
}
