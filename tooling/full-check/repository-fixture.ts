import { coverage, coverageHeader, type OwnBestCoverage } from "../bench/own-best-coverage.ts";
import {testEnvironment,fixtureEnvironment} from "../gate/test-environment.ts";
// A scratch repository with a local bare origin, and a stand-in gate that
// reads its verdicts from the commit it measures: a step FAILs at a commit
// whose tree has `RED/<step>` (or `RED/<step>.<anything>`), is HELD where it
// has `HELD/<step>`, and prints `LOG/<step>` into its log; and stand-ins for
// the records' recorder, main's own --apply, nts-bench, main's own
// run-record.ts publish and the units background work runs in. Tests only; no
// network, no systemd, no real gate.
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import {testScratch} from "../gate/test-scratch.ts";
import { basename, dirname, join } from "node:path";
import type { TestContext } from "node:test";
import { appliedLine, DELTA_FILE, parseDelta, serializeDelta } from "../records/delta.ts";
import type { Units, UnitSpec } from "./background.ts";
import { FULL_MD, RUNS, type Bench, type BenchAttempt, type Publisher } from "./bench.ts";
import { Git } from "./git.ts";
import { FULL_CHECK_RANK, readFailureIdentities, TOOLING_RAW_LOG, verdictOf, type Gate, type Measurement, type StepResult } from "./measure.ts";
import type { Priority } from "../gate/ranks.ts";
import type { LandingAnswer, LandingQueue, SubmitOptions } from "./queue.ts";
import type { Applier, Recorder } from "./records.ts";
import { layout, type Layout } from "./state.ts";
import { COUNT_BACKENDS, writeSnapshots } from "../records/native-counts.ts";
import { NATIVE_COUNTS, runCounts } from "./counts.ts";
import { OWN_BEST_REGRESSION } from '../bench/own-best-marker.ts';

export type Repository = {
  root: string;
  dir: string;
  origin: string;
  git: Git;
  layout: Layout;
  /** Write (or, with null, delete) files and commit them on main. */
  commit(files: Record<string, string | null>, subject: string): string;
};



export function repository(t: TestContext): Repository {
  const root = testScratch(t,"full-check"), env = fixtureEnvironment(t);
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const dir = join(root, "repo"), origin = join(root, "origin.git");
  mkdirSync(dir);
  const git = new Git(dir, env);
  git.run(["init", "-q", "-b", "main"]);
  new Git(root, env).run(["init", "-q", "--bare", origin]);
  git.run(["remote", "add", "origin", origin]);
  const commit = (files: Record<string, string | null>, subject: string) => {
    for (const [path, text] of Object.entries(files)) {
      if (text === null) git.run(["rm", "-q", "--", path]);
      else {
        mkdirSync(dirname(join(dir, path)), { recursive: true });
        writeFileSync(join(dir, path), text);
        git.run(["add", "--", path]);
      }
    }
    git.run(["commit", "-q", "--allow-empty", "-m", subject]);
    return git.run(["rev-parse", "HEAD"]);
  };
  return { root, dir, origin, git, layout: layout(join(root, "cache")), commit };
}

export type FakeGate = Gate & {
  forLayout: (layout: Pick<Layout, "tree" | "target">) => Gate;
  measured: { commit: string; steps: string[]; label: string; rank: Priority; tooling?: readonly string[]; countBase?: string; countController?: string }[];
};

/**
 * The stand-in gate. Like pinned.sh it checks the measured commit out in the
 * chosen tree and leaves both binaries and their dep-info in that tree's
 * Cargo target. `flaky` names steps that FAIL only the first time they
 * are measured. A commit's LOG/<step> is that step's log, and LOG/tooling-raw
 * the tooling runner's raw log; a failed step's identity is read from them as
 * the real gate's summary reader does. A green `native-counts` leaves the
 * snapshot of its commit the real step would (empty rows), for the controller
 * to accept.
 */
export function fakeGate(repo: Repository, options: { all?: string[]; wide?: string[]; flaky?: string[] } = {}): FakeGate {
  const all = options.all ?? ["build", "tests", "typescript-c", "integrity"];
  const wide = options.wide ?? ["integrity"];
  const flaky = new Set(options.flaky ?? []);
  const measured: FakeGate["measured"] = [];
  const files = (commit: string, under: string) => repo.git.run(["ls-tree", "-r", "--name-only", commit, "--", `${under}/`]).split("\n").filter(Boolean);
  let runs = 0;
  const gate = ({ tree, target }: Pick<Layout, "tree" | "target">): Gate => ({
    steps: () => ({ all, wide }),
    run(commit, steps, label, _lastGreen, options): Measurement {
      measured.push({ commit, steps: [...steps], label, rank: options?.rank ?? FULL_CHECK_RANK, ...(options?.tooling ? { tooling: [...options.tooling] } : {}),
        ...(options?.countBase ? { countBase: options.countBase } : {}),
        ...(options?.countController ? { countController: options.countController } : {}) });
      if (repo.git.ok(["-C", tree, "rev-parse", "--git-dir"])) new Git(tree, repo.git.env).run(["checkout", "--detach", "-q", "--force", commit]);
      else repo.git.run(["worktree", "add", "--detach", "-q", tree, commit]);
      const release = join(target, "release");
      mkdirSync(release, { recursive: true });
      writeFileSync(join(release, "nts"), `compiler at ${commit}\n`);
      writeFileSync(join(release, "nts-bench"), `nts-bench at ${commit}\n`);
      for (const binary of ["nts", "nts-bench"]) {
        const file = join(release, binary);
        writeFileSync(file + ".d", `${file}: ${join(tree, "Cargo.lock")}\n`);
      }
      const run = join(repo.layout.runs, `${label}-${commit.slice(0, 12)}-${++runs}`);
      mkdirSync(run, { recursive: true });
      const red = files(commit, "RED"), heldAt = files(commit, "HELD");
      const results: Record<string, StepResult> = {}, reasons: Record<string, string> = {};
      for (const step of steps) {
        const failing = red.some(path => path === `RED/${step}` || path.startsWith(`RED/${step}.`)) || flaky.delete(step);
        results[step] = heldAt.includes(`HELD/${step}`) ? "HELD" : failing ? "FAIL" : "PASS";
        if (results[step] !== "PASS") reasons[step] = results[step] === "HELD" ? "INSTRUMENT: held" : "exit 1";
        const log = repo.git.try(["show", `${commit}:LOG/${step}`]);
        writeFileSync(join(run, `${step}.log`), log.status === 0 ? log.stdout : `${step}\n`);
      }
      if (results[NATIVE_COUNTS] === "PASS") {
        const verdict = { version: 1 as const, revision: commit, base: options?.countBase === "seed" ? null : basename(options?.countBase ?? "") || null, verdict: "pass" as const, backends: [], walls: {} };
        writeSnapshots(join(runCounts(run), "snapshot"), COUNT_BACKENDS.map(backend => ({ metadata: { version: 1 as const, backend, revision: commit }, rows: [] })), verdict);
      }
      const raw = repo.git.try(["show", `${commit}:LOG/tooling-raw`]);
      if (steps.includes("tooling") && raw.status === 0) writeFileSync(join(run, TOOLING_RAW_LOG), raw.stdout);
      const failures = readFailureIdentities(run, steps.filter(step => results[step] === "FAIL"));
      return { commit, run, steps: results, reasons, verdict: verdictOf(results), ...(Object.keys(failures).length ? { failures } : {}) };
    },
  });
  return { ...gate(repo.layout), measured, forLayout: gate };
}

/**
 * A stand-in nts-bench: like the real one it keeps one run record and the
 * rendered page as a results-only commit on the tree's HEAD. Its record names
 * the rows slower than their own best (`slower`), which the stand-in renderer
 * marks on the page (renderStandIn); `refuse` gives the reasons the
 * measurement lock does not admit the first attempts for, one each;
 * `noRecord` runs and keeps nothing.
 */
const checkoutGit=(tree:string)=>new Git(tree,testEnvironment());
export function stubBench(options: { slower?: string[]; coverage?: OwnBestCoverage | null; stray?: boolean; refuse?: string[]; noRecord?: boolean } = {}, gitOf=checkoutGit): Bench & { calls: string[] } {
  const calls: string[] = [], refusals = [...options.refuse ?? []];
  const bench = (tree: string, run: string): BenchAttempt => {
    calls.push(tree);
    const refusal = refusals.shift();
    if (refusal !== undefined) {
      writeFileSync(join(run, "bench.log"), `${refusal}\n`);
      return { admitted: false, reason: refusal };
    }
    writeFileSync(join(run, "bench.log"), "nts-bench\n");
    if (options.noRecord) return { admitted: true, status: 1 };
    const git = gitOf(tree);
    const id = `2026-11-07-${git.run(["rev-parse", "--short=12", "HEAD"])}-${calls.length}`;
    mkdirSync(join(tree, RUNS), { recursive: true });
    writeFileSync(join(tree, RUNS, `${id}.json`), `${JSON.stringify({ id, slower: options.slower ?? [], coverage: options.coverage === undefined ? { "nts C": coverage(1, 1), "nts LLVM": coverage(1, 1), "nts JVM": coverage(1, 1) } : options.coverage })}\n`);
    renderStandIn(tree);
    const paths = [`${RUNS}/${id}.json`, FULL_MD];
    if (options.stray) { writeFileSync(join(tree, "stray.txt"), "x\n"); paths.push("stray.txt"); }
    git.run(["add", "--", ...paths]);
    git.run(["commit", "-q", "-m", `results: retain benchmark run ${id}`, "--", ...paths]);
    return { admitted: true, status: 0 };
  };
  return Object.assign(bench, { calls });
}

/** The stand-in renderer: full.md from the tree's run records, the newest one's slower rows marked as the real page marks them. */
export function renderStandIn(tree: string): void {
  const runs = existsSync(join(tree, RUNS)) ? readdirSync(join(tree, RUNS)).filter(name => name.endsWith(".json")).sort() : [];
  const newest = runs.length ? JSON.parse(readFileSync(join(tree, RUNS, runs.at(-1)!), "utf8")) as { slower?: string[]; coverage?: OwnBestCoverage | null } : {};
  mkdirSync(dirname(join(tree, FULL_MD)), { recursive: true });
  writeFileSync(join(tree, FULL_MD), ["# Benchmark results", "", `${runs.length} run(s)`, "", ...(newest.coverage ? [coverageHeader(newest.coverage), ""] : []), "| Case | nts C | nts C own best ratios |", "|---|---|---|",
    "|fast|1 ns|not established|", ...(newest.slower ?? []).map(name => `|${name}|2 ns|${OWN_BEST_REGRESSION}|`), ""].join("\n"));
}

/**
 * A stand-in for main's own run-record.ts publish: the record into the tree's
 * runs, the page rendered again from them, and the two committed as a
 * results-only commit on the tree's HEAD, main; nothing when main has them
 * already. Its log ends as the real one's does, with the record's path.
 */
export const publishEveryRun = ((tree:string, record:string, log:string, gitOf=checkoutGit) => {
  const git = gitOf(tree), path = `${RUNS}/${basename(record)}`;
  mkdirSync(join(tree, RUNS), { recursive: true });
  writeFileSync(join(tree, path), readFileSync(record));
  renderStandIn(tree);
  git.run(["add", "--", path, FULL_MD]);
  if (git.run(["diff", "--cached", "--name-only"])) git.run(["commit", "-q", "-m", `results: retain benchmark run ${basename(record, ".json")}`, "--", path, FULL_MD]);
  writeFileSync(log, `${join(tree, path)}\n`);
  return { status: 0, output: `${join(tree, path)}\n` };
}) satisfies Publisher;

export type StubQueue = {
  submitted: { commit: string; first: boolean }[]; withdrawn: string[];
  /** The landing check's answers, by commit, as a test gives them; a submitted commit with none waits. */
  answers: Map<string, LandingAnswer>;
  submit(commit: string, options?: SubmitOptions): void | null;
  withdraw(commit: string): "withdrawn" | "unknown";
  answer(commit: string, options?: Parameters<LandingQueue["answer"]>[1]): LandingAnswer | "waiting" | null;
  busy(): string | null;
};

/** A landing queue that records what it was given and what was withdrawn from it, and answers as a test says. */
export function stubQueue(): StubQueue {
  const submitted: { commit: string; first: boolean }[] = [], withdrawn: string[] = [], answers = new Map<string, LandingAnswer>();
  const entries = new Map<string, string>();
  return {
    submitted, withdrawn, answers,
    busy: () => submitted.some(entry => !withdrawn.includes(entry.commit) && !answers.has(entry.commit)) ? "a fixture landing is queued" : null,
    submit(commit, options) {
      const enqueue = () => {
        if (options?.id ? entries.has(options.id) : options?.once && submitted.some(entry => entry.commit === commit)) return null;
        options?.beforeEnqueue?.();
        if (options?.id) entries.set(options.id, commit);
        submitted.push({ commit, first: options?.first === true });
        return undefined;
      };
      return options?.withEnqueue ? options.withEnqueue(enqueue) : enqueue();
    },
    withdraw(asked) {
      const commit = entries.get(asked) ?? asked;
      if (!submitted.some(entry => entry.commit === commit) || withdrawn.includes(commit)) return "unknown";
      withdrawn.push(commit); return "withdrawn";
    },
    answer(asked, options) {
      const commit = entries.get(asked) ?? asked;
      if (options?.excluding && entries.get(options.excluding) === commit &&
          ![...entries].some(([id, sha]) => id !== options.excluding && sha === commit)) return null;
      const answer = answers.get(commit);
      if (answer) return options?.liveOnly && answer.state !== "held" ? null : answer;
      return submitted.some(entry => entry.commit === commit) && !withdrawn.includes(commit) ? "waiting" : null;
    },
  };
}

/**
 * One of the full check's trees at a commit, the gate's by default, as
 * prepareTree leaves one: made a worktree of the repository the first time,
 * else checked out and cleaned, with no inputs to link here.
 */
export function checkoutIn(repo: Repository, dir = repo.layout.tree): (commit: string) => void {
  return commit => {
    if (!existsSync(join(dir, ".git"))) { repo.git.run(["worktree", "add", "--detach", "-q", dir, commit]); return; }
    const tree = new Git(dir, repo.git.env);
    tree.run(["checkout", "--detach", "-q", "--force", commit]);
    tree.run(["clean", "-fdq"]);
  };
}

export type StubUnits = Units & {
  /** Every spec a start was given, refused ones included. */
  specs: UnitSpec[];
  /** The running unit ends, having done `work`, what its command would. */
  finish(name: string, work: (spec: UnitSpec) => void): void;
  /** The running unit is gone, having done nothing: stopped by hand, killed, or the machine restarted. */
  stop(name: string): void;
};

/**
 * Stand-in units (background.ts's Units): a unit started runs until the test
 * ends it, and a second start of a name that runs is refused, as systemd
 * refuses it. Share one between harnesses that stand for one machine: the
 * units outlive a controller.
 */
export function stubUnits(): StubUnits {
  const running = new Map<string, UnitSpec>(), specs: UnitSpec[] = [];
  const unit = (name: string) => {
    const spec = running.get(name);
    if (!spec) throw new Error(`${name} is not running`);
    return spec;
  };
  return {
    specs,
    start(spec) {
      specs.push(spec);
      if (running.has(spec.name)) return `Unit ${spec.name}.service was already loaded or has a fragment file.`;
      running.set(spec.name, spec);
      return null;
    },
    running: name => running.has(name),
    finish(name, work) { work(unit(name)); running.delete(name); },
    stop(name) { unit(name); running.delete(name); },
  };
}

/**
 * A stand-in for main's own record-pending.ts --apply in which every row of
 * the delta applies, as its whole file (record-pending.test.ts holds the real
 * one to its rule); its log ends as the real one's does.
 */
export const applyEveryRow: Applier = (tree, delta, log) => {
  const rows = parseDelta(readFileSync(delta, "utf8")).rows;
  for (const row of rows) {
    mkdirSync(dirname(join(tree, row.record)), { recursive: true });
    writeFileSync(join(tree, row.record), row.after);
  }
  const output = `${appliedLine({ applied: rows.length, already: 0, skipped: 0 })}\n`;
  writeFileSync(log, output);
  return { status: 0, output };
};

/** A recorder that writes these record files, and their delta where the full check's call leaves it; `then` runs after. */
export function recording(files: Record<string, string>, then: Recorder = () => ({ status: 0, output: "" })): Recorder {
  return (tree, pin, run, part, commit) => {
    const rows = Object.entries(files).map(([record, after]) => {
      mkdirSync(dirname(join(tree, record)), { recursive: true });
      writeFileSync(join(tree, record), after);
      return { kind: "outcomes", record, case: dirname(record), key: dirname(record), before: null, after, sources: "0".repeat(64) };
    });
    writeFileSync(join(run, DELTA_FILE), serializeDelta({ version: 1, commit: null, headers: {}, rows }));
    return then(tree, pin, run, part, commit);
  };
}

export function assertMessage(git: Git, commit: string, ...patterns: RegExp[]): void {
  const message = git.run(["log", "-1", "--format=%B", commit]);
  for (const pattern of patterns) assert.match(message, pattern);
}
