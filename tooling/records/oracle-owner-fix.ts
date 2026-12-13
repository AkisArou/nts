import { recordPath } from "../differential/oracle-record-paths.ts";
import { issuesNamed, revertedBy } from "../tasks/links.ts";

export type OracleOwnerFix = { fixture: string; foundOn: string; issue: number };
const TRAILER = "Records-oracle-owner-fix: ";

export function oracleOwnerFixTrailer({fixture, foundOn, issue}: OracleOwnerFix): string {
  return TRAILER + JSON.stringify([fixture, foundOn, issue]);
}

/** Read the requirements by shard path from Git's parsed trailer block. */
export function oracleOwnerFixes(trailers: string): Map<string, OracleOwnerFix> {
  const fixes = new Map<string, OracleOwnerFix>();
  for (const line of trailers.split("\n")) {
    if (!line.startsWith(TRAILER)) continue;
    const fields: unknown = JSON.parse(line.slice(TRAILER.length));
    if (!Array.isArray(fields) || fields.length !== 3) throw Error(`invalid ${line}`);
    const [fixture, foundOn, issue] = fields;
    if (typeof fixture !== "string" || !fixture.startsWith("tests/programs/") ||
        typeof foundOn !== "string" || !/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(foundOn) ||
        typeof issue !== "number" || !Number.isSafeInteger(issue) || issue < 1) throw Error(`invalid ${line}`);
    const path = recordPath(fixture);
    if (fixes.has(path)) throw Error(`duplicate ${TRAILER.trim()} ${fixture}`);
    fixes.set(path, {fixture, foundOn, issue});
  }
  return fixes;
}

type HistoryGit = {
  isAncestor(from: string, to: string): boolean;
  output(args: string[]): string;
};

type HistoryEntry = { commit: string; issues: number[]; targets: string[] };

function firstParentHistory(git: HistoryGit, from: string, to: string, resolveTarget: (target: string) => string[]): HistoryEntry[] {
  const fields = git.output(["log", "--first-parent", "--reverse", "--format=%H%x00%B", "-z", `${from}..${to}`]).split("\0");
  const line: HistoryEntry[] = [];
  for (let i = 0; i + 1 < fields.length; i += 2) {
    const message = fields[i + 1]!, references = revertedBy(message);
    line.push({commit: fields[i]!, issues: references.length ? [] : issuesNamed(message), targets: references.flatMap(resolveTarget)});
  }
  return line;
}

/** An active inverse suppresses its target. An inverse of that inverse restores it. */
function activeFixes(line: readonly HistoryEntry[]): Map<string, number[]> {
  const active = new Map<string, number[]>(), undone = new Set<string>();
  for (const {commit, issues, targets} of [...line].reverse()) {
    if (undone.has(commit)) continue;
    if (issues.length) active.set(commit, issues);
    for (const target of targets) undone.add(target);
  }
  return active;
}

/** A fix after withholding must be active in the measurement and at the publication base. */
export function oracleOwnerFixActive(git: HistoryGit, measured: string, base: string): (fix: OracleOwnerFix) => boolean {
  const history = new Map<string, Set<number>>();
  const abbreviations = new Map<string, string[]>();
  const resolveTarget = (target: string) => {
    if (target.length >= measured.length) return [target];
    let matches = abbreviations.get(target);
    if (!matches) {
      // If the abbreviation is ambiguous, each matching fix loses its evidence.
      matches = git.output(["rev-parse", `--disambiguate=${target}`]).trim().split("\n").filter(Boolean);
      abbreviations.set(target, matches);
    }
    return matches;
  };
  return ({foundOn, issue}) => {
    let issues = history.get(foundOn);
    if (!issues) {
      issues = new Set();
      if (git.isAncestor(foundOn, measured) && git.isAncestor(measured, base)) {
        const measurement = firstParentHistory(git, foundOn, measured, resolveTarget);
        const measuredFixes = activeFixes(measurement);
        const acceptedFixes = activeFixes([...measurement, ...firstParentHistory(git, measured, base, resolveTarget)]);
        for (const [commit, named] of measuredFixes) {
          if (acceptedFixes.has(commit)) for (const id of named) issues.add(id);
        }
      }
      history.set(foundOn, issues);
    }
    return issues.has(issue);
  };
}
