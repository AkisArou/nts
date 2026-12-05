// A first-parent history for culprit-search replays (culprit.test.ts): which
// commits break which cases of which steps, which files each touches (so a
// revert applies only where no later commit touched the same files), which
// steps the owed rules say each change reaches, and which commit fixes
// another forward. Main advances through a schedule; a landed revert joins
// the history after the tip it was made on. Every verdict is computed from
// the history itself, never from the machine.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { aim, search, type Probe, type SearchResult } from "./culprit.ts";
import { readFailureIdentities } from "./measure.ts";

/** Read once at load: tests that observe the filesystem refuse live source reads later. */
const ALL_SH = readFileSync(new URL("../gate/all.sh", import.meta.url), "utf8");

/** The interop step's report lines as all.sh's own `printf` formats write them. */
export function interopFormats(): { failed: string; noVerdict: string; count: string; skipped: string } {
  const script = ALL_SH;
  const format = (pattern: RegExp) => {
    const found = [...script.matchAll(pattern)].map(match => match[1]!);
    assert.equal(found.length, 1, `all.sh has exactly one ${pattern}`);
    return found[0]!;
  };
  return {
    failed: format(/printf '(  %-16s FAILED)\\n' "\$project"/g),
    noVerdict: format(/printf '(  %-16s FAILED: [^'\\]*)\\n' "\$project"/g),
    count: format(/printf '(  %s interop project\(s\) FAILED)\\n' "\$failed"/g),
    skipped: format(/printf '(  %-16s skipped: %s)\\n' "\$project" "\$why"/g),
  };
}

/** printf's `%s` and `%-Ns`, one argument per conversion. */
function printf(format: string, ...values: (string | number)[]): string {
  return format.replace(/%(-?)(\d*)s/g, (_, left: string, width: string) => {
    const text = String(values.shift());
    return left && width ? text.padEnd(Number(width)) : text;
  });
}

/** An interop step log: each project's row as all.sh prints it, then the failed count. */
export function interopLog(projects: Record<string, "ok" | "failed" | "no-verdict" | "skipped">, detail = "      at Driver.main FAILED"): string {
  const formats = interopFormats();
  const lines: string[] = [];
  let failed = 0;
  for (const [project, outcome] of Object.entries(projects).sort(([a], [b]) => a.localeCompare(b))) {
    if (outcome === "ok") { lines.push(`  ${project.padEnd(16)} ok`); continue; }
    if (outcome === "skipped") {
      lines.push(printf(formats.skipped, project, `SKIP ${project}: not run -- no Windows reachable (tooling/windows/vm.md)`));
      continue;
    }
    failed++;
    lines.push(printf(outcome === "failed" ? formats.failed : formats.noVerdict, project));
    if (outcome === "failed") lines.push(detail);
  }
  if (failed) lines.push(printf(formats.count, failed));
  return lines.join("\n") + "\n";
}

export type FixtureCommit = {
  name: string;
  /** step -> the cases this commit turns red. */
  breaks?: Record<string, string[]>;
  /** The commits whose breakage this commit removes (a fix forward). */
  fixes?: string[];
  /** The commit this commit reverts. */
  reverts?: string;
  touches: string[];
  /** The steps the owed rules say this change reaches. */
  reaches: string[];
  /** Issues the commit's message names. */
  issues?: number[];
};

export const GOOD = "good";

export class History {
  readonly commits: FixtureCommit[] = [];
  private readonly byName = new Map<string, FixtureCommit>();
  private readonly schedule: FixtureCommit[];
  measured = 0;

  constructor(schedule: FixtureCommit[]) { this.schedule = [...schedule]; }

  /** Main's tip: the last commit of the history, or the last green commit before any. */
  tip(): string { return this.commits.at(-1)?.name ?? GOOD; }

  /** Lands the next scheduled commits up to and including `name`. */
  advanceTo(name: string): void {
    for (;;) {
      const next = this.schedule.shift();
      if (!next) throw Error(`${name} is not scheduled`);
      this.add(next);
      if (next.name === name) return;
    }
  }

  /** Lands the revert of `culprit` on the tip. */
  landRevert(culprit: string): string {
    const of = this.get(culprit), name = `revert-${culprit}`;
    this.add({ name, reverts: culprit, touches: of.touches, reaches: of.reaches });
    return name;
  }

  private add(commit: FixtureCommit): void {
    if (this.byName.has(commit.name)) throw Error(`${commit.name} twice`);
    this.commits.push(commit); this.byName.set(commit.name, commit);
  }

  get(name: string): FixtureCommit {
    const found = this.byName.get(name);
    if (!found) throw Error(`no commit ${name}`);
    return found;
  }

  index(name: string): number { return name === GOOD ? -1 : this.commits.indexOf(this.get(name)); }

  /** first-parents(from..to), oldest first. */
  firstParents(from: string, to: string): string[] {
    return this.commits.slice(this.index(from) + 1, this.index(to) + 1).map(c => c.name);
  }

  /** culprit -> its first revert, among `candidates`. */
  revertsIn(candidates: readonly string[]): Map<string, string> {
    const found = new Map<string, string>();
    for (const name of candidates) {
      const reverted = this.get(name).reverts;
      if (reverted && candidates.includes(reverted) && !found.has(reverted)) found.set(reverted, name);
    }
    return found;
  }

  /**
   * Whether the reverts of `culprits` compose on `base` as composeReverts
   * (git.ts) makes them, newest first: one applies when every later commit up
   * to `base` that touched its files is reverted before it or reverts it.
   * Returns the first that does not apply, or null.
   */
  compose(culprits: readonly string[], base: string): string | null {
    const done = new Set<string>();
    for (const culprit of [...culprits].sort((a, b) => this.index(b) - this.index(a))) {
      const files = new Set(this.get(culprit).touches);
      const blocking = this.commits.slice(this.index(culprit) + 1, this.index(base) + 1)
        .some(c => c.reverts !== culprit && !done.has(c.name) && c.touches.some(file => files.has(file)));
      if (blocking) return culprit;
      done.add(culprit);
    }
    return null;
  }

  /** Whether `commit`'s own change reaches any of `steps` by the owed rules. */
  reaches(commit: string, steps: readonly string[]): boolean {
    return this.get(commit).reaches.some(step => steps.includes(step));
  }

  /** The cases red at `base` with `out` reverted on top, per step. */
  failures(base: string, out: readonly string[], steps: readonly string[]): Record<string, string[]> {
    const upTo = this.commits.slice(0, this.index(base) + 1);
    const gone = new Set([...out, ...upTo.flatMap(c => [...(c.reverts ? [c.reverts] : []), ...(c.fixes ?? [])])]);
    const result: Record<string, string[]> = {};
    for (const c of upTo) {
      if (gone.has(c.name)) continue;
      for (const [step, cases] of Object.entries(c.breaks ?? {})) {
        if (steps.includes(step)) result[step] = [...new Set([...(result[step] ?? []), ...cases])].sort();
      }
    }
    return result;
  }

  /** A measurement of `base` with `out` reverted on top: every probe counts. */
  measure(base: string, out: readonly string[], steps: readonly string[]): Probe {
    this.measured++;
    const failures = this.failures(base, out, steps), failed = steps.filter(step => failures[step]);
    return { base, reverts: [...out], steps: [...steps], verdict: failed.length ? "red" : "green", failed, failures, run: `run-${this.measured}` };
  }
}

export function assertFramedSearch(step: string, red: string, same: string, changed: string, incomplete: string, rows: string[][]) {
  const read = (log: string) => readFailureIdentities("fixture", [step], file => {
    assert.equal(file, join("fixture", `${step}.log`));
    return log;
  });
  const original = read(red);
  assert.deepEqual(original, {[step]: rows.map(row => JSON.stringify(row)).sort()});
  for (const [mode, log] of [["same", same], ["changed", changed], ["incomplete", incomplete]] as const) {
    const commits = Array.from({length: 10}, (_, i) => ({
      name: `c${i}`, touches: [`file-${i}`], reaches: [step], breaks: i === 2 ? original : {},
    }));
    const history = new History(commits);
    history.advanceTo("c7");
    const candidates = history.firstParents(GOOD, "c7");
    history.advanceTo("c9");
    const result = search({
      good: GOOD, candidates, steps: [step], failures: original,
      pending: [], reverted: new Map(),
    }, (base, out, steps) => {
      const p = history.measure(base, out, steps);
      return p.failed.length ? {...p, failures: read(base === "c9" ? log : red)} : p;
    }, {
      commit: () => history.tip(),
      reaches: () => true,
      reach: (_good, commits) => commits.map(() => null),
      range: (good, tip) => ({candidates: history.firstParents(good, tip), reverted: new Map()}),
    });
    if (mode !== "changed") {
      assert.equal(result.kind, "culprit");
      assert.equal(result.commit, "c2");
      assert.deepEqual(result.failures, original);
      assert.deepEqual(result.range, mode === "same" ? {tip: "c9", candidates: 10} : {tip: "c7", candidates: 8});
      if (mode === "incomplete") assert.match(result.note ?? "", /no failure identity/);
    } else {
      assert.equal(result.kind, "held");
      assert.match(result.reason, /newest main changed the failure identity/);
    }
  }
}

const compiler = ["ts", "ir"];
/**
 * The shape of 11-26/27 (#872): A breaks a ts case, and B, C and D each
 * edit a file the one before them touched, so each revert stops applying at
 * the next commit unless that one is reverted first; D is innocent and its
 * own revert applies on main. E breaks an ir case in a file of its own, Fn a
 * second ts case while A still stands, and Fx fixes A forward, naming A's
 * issue. c1, c5 and c8 reach neither step. Core runs at each `runs` tip.
 */
export function elevenTwentySix(): { history: History; runs: string[] } {
  return {
    history: new History([
      { name: "c1", touches: ["docs/a.md"], reaches: [] },
      { name: "A", breaks: { ts: ["ts: case-a"] }, touches: ["f1.rs"], reaches: compiler, issues: [872] },
      { name: "B", touches: ["f1.rs", "f2.rs"], reaches: compiler, issues: [872] },
      { name: "C", touches: ["f2.rs", "f3.rs"], reaches: compiler, issues: [872] },
      { name: "c5", touches: ["tooling/x.ts"], reaches: [] },
      { name: "D", touches: ["f3.rs"], reaches: compiler, issues: [900] },
      { name: "E", breaks: { ir: ["ir: case-e"] }, touches: ["ir.rs"], reaches: compiler, issues: [901] },
      { name: "c8", touches: ["tooling/y.ts"], reaches: [] },
      { name: "Fn", breaks: { ts: ["ts: case-f"] }, touches: ["fn.rs"], reaches: ["ts"], issues: [902] },
      { name: "Fx", fixes: ["A"], touches: ["f1.rs"], reaches: compiler, issues: [872] },
      { name: "c11", touches: ["docs/b.md"], reaches: [] },
      { name: "c12", touches: ["docs/c.md"], reaches: [] },
      { name: "c13", touches: ["docs/d.md"], reaches: [] },
    ]),
    runs: ["C", "D", "E", "Fn", "Fx", "c11", "c12", "c13"],
  };
}

/**
 * A culprit the owed rules miss: X reaches ts only through a reader the rules
 * do not declare, so the reach filter drops it.
 */
export function undeclaredReader(): { history: History; runs: string[] } {
  return {
    history: new History([
      { name: "k1", touches: ["compiler/a.rs"], reaches: ["ts"] },
      { name: "u2", touches: ["docs/c.md"], reaches: [] },
      { name: "X", breaks: { ts: ["ts: case-x"] }, touches: ["tooling/data.json"], reaches: [], issues: [903] },
      { name: "u4", touches: ["docs/d.md"], reaches: [] },
      { name: "k5", touches: ["compiler/b.rs"], reaches: ["ts"] },
      { name: "u6", touches: ["docs/e.md"], reaches: [] },
    ]),
    runs: ["u6"],
  };
}

/** Every step a core run in these histories has. */
export const STEPS = ["ts", "ir"];

/**
 * The shape of 12-05 (#1413): two different interop failures in one range. P
 * breaks ts-from-java and Q fixes it forward; T then breaks java-from-ts,
 * the only failure at the red tip c9. Main has moved on to c11 when the
 * search starts. Each probe's interop log is written as all.sh writes it and
 * read back with `read`; `subjects` are the steps a search is aimed on.
 */
export function twoInteropFailures(read: (log: string) => string[] | undefined, subjects: ReadonlySet<string>,
  logAt: (base: string, log: string) => string = (_base, log) => log): SearchResult {
  const names = ["c0", "P", "c2", "c3", "c4", "c5", "Q", "T", "c8", "c9", "c10", "c11"];
  const history = new History(names.map(name => ({
    name, touches: [`${name}.rs`], reaches: ["interop"],
    ...(name === "P" ? { breaks: { interop: ["ts-from-java"] } } : name === "T" ? { breaks: { interop: ["java-from-ts"] } } : {}),
    ...(name === "Q" ? { fixes: ["P"] } : {}),
  })));
  const observed = (base: string, out: readonly string[], steps: readonly string[]): Probe => {
    const p = history.measure(base, out, steps);
    if (!p.failed.length) return p;
    const log = logAt(base, interopLog(Object.fromEntries((p.failures!.interop ?? []).map(project => [project, "failed" as const]))));
    const identity = read(log);
    return { ...p, failures: identity?.length ? { interop: identity } : {} };
  };
  history.advanceTo("c9");
  const candidates = history.firstParents(GOOD, "c9");
  const red = observed("c9", [], ["interop"]);
  assert.equal(red.verdict, "red");
  history.advanceTo("c11");
  const aimed = aim(red.failed, red.failures, [], subjects);
  return search({
    good: GOOD, candidates, steps: aimed.steps, failures: red.failures ?? {}, pending: [], reverted: new Map(),
    ...(Object.keys(aimed.targets).length ? { targets: aimed.targets } : {}),
  }, (base, out, steps) => observed(base, out, steps), {
    commit: () => history.tip(),
    reaches: () => true,
    reach: (_good, commits) => commits.map(() => null),
    range: (good, tip) => ({ candidates: history.firstParents(good, tip), reverted: new Map() }),
  });
}
