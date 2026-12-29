import {gitArguments} from "../gate/git-arguments/main.ts";
// Summaries of what nts measured, as JSON: the benchmark results, and the
// conformance records per backend. The dashboard that runs nts's agents
// (signalbox) shows nts's progress from them, and agents read them too. nts
// decides this contract; its readers adapt to it.
//
//   node tooling/records/summary.ts benchmarks [--root <tree>]
//   node tooling/records/summary.ts conformance [--root <tree>]
//
// Each prints one JSON object on stdout and writes nothing anywhere. It reads
// the records of a tree (this one, unless --root names another) through the
// parsers their writers and checks use, and measures nothing. A record that
// does not parse is an error, never a partial summary.
//
// # The contracts: benchmarks version 5, conformance version 1
//
// Every summary is an object with, as the landing and full checks' status
// (`--json`) has,
//
//   version   the kind's contract version; incompatible changes take the next number
//   kind      "benchmarks" or "conformance"
//   at        when it was read, as an ISO time
//   read      { root, commit }: the tree it read, and that tree's HEAD (null
//             when the tree is not a git checkout's top)
//
// Numbers are numbers: times in nanoseconds, ratios as quotients (0.543, never
// "0.543×"), counts as integers. A backend is c, llvm or jvm, the names
// `--backend` and results/ give them. A count of outcomes names the kinds that
// occur: a kind no case has is absent, not 0.
//
// ## benchmarks
//
// Another rendering of what results/benchmarks/full.md shows, from the one
// model both render (tooling/bench/run-record.ts, `results`): the newest
// complete run under results/benchmarks/runs/, each backend held to the bar
// (docs/README.md, "The bar") and to its own best.
//
//   run       the run, or null when no complete run has been retained:
//             { id, file, startedAt, finishedAt, sourceCommit,
//               compiler: { commit, sha256 }, harness: { identity, contract },
//               machine: { identity, conditions },
//               comparators: { <comparator>: { version, commit } | null },
//               verdictPolicy: { version, authority } }
//             `conditions` is the run's own, verbatim: its producer decides
//             its shape, and older runs recorded other fields.
//   columns   each backend's column in the run: { c: "nts C", llvm: "nts LLVM", jvm: "nts JVM" }
//   counts    { <backend>: { <comparator>: { <verdict kind>: n } } }, full.md's
//             header counts; null with no run
//   rows      by case name, each
//             { name, kind,
//               sized: { case, function, input } (peak-RSS rows only),
//               executableSize: { cells: { <column>: { shippedBytes, strippedBytes, sharedLibraryBytes } | null },
//                 strippedVerdicts: { <backend>: { <comparator>: { kind, ratio, tolerance } } } } (size rows only),
//               growth: { <column>: GROWS | FLAT | UNESTABLISHED } (peak-RSS rows only),
//               cells: { <column>: { status, nanoseconds, spread, verified, reason, peakRss } },
//               backends: { <backend>: {
//                 versus: { <comparator>: { kind, ratio, tolerance } },
//                 references: { "C++": <ratio>, "Java": <ratio> },
//                 ownBest: { <comparator>: { currentRatio,
//                   best: { backend, comparator, ratio, backendValue,
//                     comparatorValue, backendSpread, comparatorSpread, compiler, run },
//                   relativeRatio, spreads: { currentBackend, currentComparator,
//                     priorBackend, priorComparator }, spreadProduct, tolerance,
//                   timingChange: { backendFactor, comparatorFactor, backendTolerance } (timed rows only),
//                   slowerThanBest } | null },
//                 slowerThanBest } },
//               llvmVersusC: { ratio, tolerance, trailing } | null }
//
// A row's kind is "throughput", "launch" (each time one process from launch to
// exit) or "peak-rss" (tooling/bench/README.md, "Peak-RSS rows"). A peak-RSS
// row ranks by bytes: each OK cell's peakRss is { bytes, spread }, the peak
// resident set of the same launches whose time it shows (null on other rows
// and without a time), and its ratios, own-best values (backendValue,
// comparatorValue) and spreads are of bytes where every other row's are of
// nanoseconds. Its growth says, per column, whether its time rose at every
// larger input of its case in this run; a comparison where either
// column does not grow is SUSPECT, with its ratio, and is never ranked.
//
// An executable-size row adds executableSize only on that kind: whole-file
// shippedBytes and strippedBytes, with sharedLibraryBytes disclosed separately,
// or null without a size. Primary ratios and own-best values rank shipped
// bytes; strippedVerdicts ranks stripped bytes independently. Both byte views
// have spread 1. The full run retains linkage, artifact and strip identities;
// full.md also shows strip-compatible own-best comparisons for the stripped view.
//
// The comparators are node, Bun JIT, Bun AOT and ScriptC; the columns are the
// run's standing ones, the three backends', the C++ and Java references' and
// the comparators'. A cell's status is OK, or why it has no time (REFUSED,
// ABORTED, NOT_PROVIDED, INVALID, ...) with the reason; nanoseconds and spread
// are null without a time, and verified is false for a historical time kept
// without its checksum or spread. A verdict's ratio is the backend's time over
// the comparator's. Its kind is WON, SHORT or LOSS against node and Bun JIT,
// won at 0.80 or below (tolerance null), and WON, TIE or LOSS against Bun AOT
// and ScriptC, a tie within `tolerance`; it is UNAVAILABLE when the backend has
// no time and NOT_COMPARABLE when the comparator has none, both with a null
// ratio. A reference ratio is the backend's time over C++'s or Java's, null
// unless both ran. Each ownBest entry compares a verified backend/comparator
// ratio to its best compatible prior ratio on this machine, workload and
// harness contract. relativeRatio is currentRatio / best.ratio. Its tolerance
// is max(1.05, spreadProduct), the product of the four named cell spreads.
// Timed comparisons require a matching comparator build. The timing factors
// each divide current by prior time. A timed pair is slowerThanBest if its
// ratio exceeds tolerance and its backendFactor exceeds backendTolerance
// (max(1.05, the product of its two backend spreads)). Missing comparisons
// are null. The backend's slowerThanBest requires at least one established
// comparison and every such pair to be slowerThanBest.
// llvmVersusC is LLVM's time over C's beside the
// larger of their spreads, and `trailing` the backend slower beyond it (c,
// llvm, or null for neither); null unless both ran.
//
// ## conformance
//
// The records each backend is held to, counted by outcome: what the gate's
// record steps check and the full check's recorders write; and the whole
// test262 suite, as the full check's census last measured it.
//
//   census    the reports of the newest full wide run with all census steps
//             passed and all reports retained. The run store is beside the
//             state file --full-check names, the full check's own by default.
//             Absent when no run qualifies:
//             { run, commit, at, verdict,
//               backends: { <backend>: { selected, cases, attempted, outcomes,
//                 inScope, excluded, negativesAccepted, notAttempted, refused,
//                 degraded, slices: { <slice>: { file, ...its report } } } },
//               unmeasured: { <directory>: <files> } }
//             a backend's totals are its directories' together; unmeasured
//             are the checkout's test262 directories no report covers
//             (test/intl402, ECMA-402), with their file counts
//
//   backends  { <backend>: { <record>: ... } }; a record a backend lacks is absent
//     test262        results/test262/<backend>/<slice>.tsv, the cases of each
//                    test262 directory that ran to a verdict:
//                    { cases, outcomes, runtime, frontend,
//                      slices: { <slice>: { file, under, commit, compiler, harness, cases, outcomes } } }
//                    runtime and frontend ({ cases, outcomes }) split the cases a
//                    backend runs from the parse, early and resolution negatives
//                    the frontend judges once, on C; both are absent without the
//                    test262 checkout
//     typescript     results/typescript/<backend>/cases.tsv, every TypeScript conformance case:
//                    { file, version, commit, compiler, harness, under, cases, outcomes, pending }
//     benchmarks     results/benchmarks/<backend>/outcomes.tsv, what each benchmark compiles to:
//                    { file, version, commit, compiler, harness, under,
//                      scopes: { <scope>: { cases, outcomes } }, pending }
//     benchmarkRuns  results/benchmarks/<backend>/runs.tsv, how each benchmark runs,
//                    the record bench-agree keeps (the JVM's):
//                    { file, version, commit, compiler, under, cases, outcomes, pending }
//     dex            results/dex/outcomes.tsv, whether d8 accepts the JVM's classes
//                    for each example and benchmark (jvm only): { file, cases, outcomes, pending }
//
// `commit` is the commit a record was written at, and `compiler` and `harness`
// are the fingerprints it names; a test262 record written before records named
// them has null. test262's outcomes are pass and fail: a case that was refused,
// or that the harness cannot run, is not recorded. The others' are the kinds
// their records hold: pass, refused, wrong, build-failure, runtime-abort, ...
// test262's `cases` and `outcomes` are its slices' together. `pending` counts
// the cases whose source exists and whose record has no row yet, which the
// full check records after landing (tooling/records/pending.ts); a test262
// record has none, since a full run is what adds a case to it.
//
// Not summarized: the suite pages (results/suite/*.md), which nts-suite
// renders as Markdown with no record behind them and which do not split by
// backend; the oracle counts (results/oracle-counts/), node's case counts per
// program rather than outcomes; and the outcomes fixtures (tests/outcomes/),
// whose backend each fixture names on a `// backend:` line that only
// tooling/conformance/outcomes-check.ts reads.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { DEX_RECORD, recordedOutcomes } from "../android/dex-record.ts";
import { compileRecordPath, parseBenchmarkRecord } from "../bench/outcomes.ts";
import { BENCH_AGREE_BACKENDS, parseRunRecord, runsRecord } from "../bench/run-outcomes.ts";
import { BACKENDS as BACKEND_COLUMNS, COLUMNS, COMPARATORS, mapRuns, results, withoutEvidence, type Backend as BackendColumn } from "../bench/run-record.ts";
import { negativePhaseOf } from "../census/project.ts";
import { parseTest262Record } from "../census/test262-record.ts";
import { parseTypeScriptRecord } from "../census/typescript-record.ts";
import { CENSUS_OUTCOMES, censusReportPath, parseCensusReport, type CensusReport } from "../census/census-report.ts";
import { layout, wideRunsPassing } from "../full-check/state.ts";
import {TEST262_SLICES} from './record-paths.ts';
import {typescriptFamily} from '../census/typescript-record-family.ts';
import {compileFamily} from '../bench/compile-record-family.ts';
import {runFamily} from '../bench/run-record-family.ts';
import {dexFamily} from '../android/dex-record-family.ts';
import {NO_RUN} from './recorder-core.ts';

export const KINDS = ["benchmarks", "conformance"] as const;
export type Kind = typeof KINDS[number];
export const VERSIONS = { benchmarks: 5, conformance: 1 } as const satisfies Record<Kind, number>;

/** Each backend by the name `--backend` and results/ give it, and its column in a benchmark run. */
const COLUMN = { c: "nts C", llvm: "nts LLVM", jvm: "nts JVM" } as const satisfies Record<string, BackendColumn>;
type Backend = keyof typeof COLUMN;
const BACKENDS = Object.keys(COLUMN) as Backend[];
// A backend the runs hold that this contract does not name is a new version of
// the contract, never a backend left out of every summary without a word.
assert.deepEqual(Object.values(COLUMN), [...BACKEND_COLUMNS], "the summary names every backend a benchmark run holds");
const backendOf = (column: BackendColumn): Backend => BACKENDS.find(backend => COLUMN[backend] === column)!;

/** The envelope every summary shares. */
function envelope<K extends Kind>(kind: K, root: string) {
  const asked = spawnSync("git", gitArguments(["rev-parse", "--show-toplevel", "HEAD"]), { cwd: root, encoding: "utf8" });
  const [top, head] = asked.status === 0 ? asked.stdout.trim().split("\n") : [];
  const commit = top && head && realpathSync(top) === realpathSync(root) ? head : null;
  return { version: VERSIONS[kind], kind, at: new Date().toISOString(), read: { root: resolve(root), commit } };
}

/** The newest complete run, as full.md shows it. */
export function benchmarkSummary(root: string) {
  const model = results(mapRuns(root, withoutEvidence)), run = model?.run ?? null;
  return {
    ...envelope("benchmarks", root),
    run: run && {
      id: run.id,
      file: `results/benchmarks/runs/${run.id}.json`,
      startedAt: run.startedAt,
      finishedAt: run.finishedAt,
      sourceCommit: run.sourceCommit,
      compiler: run.compiler,
      harness: { identity: run.harness.identity, contract: run.harness.contract },
      machine: run.machine,
      comparators: Object.fromEntries(COMPARATORS.map(name => {
        const build = run.comparators[name];
        return [name, build && { version: build.version, commit: build.commit }];
      })),
      verdictPolicy: run.verdictPolicy,
    },
    columns: COLUMN,
    counts: model && Object.fromEntries(BACKENDS.map(backend => [backend, model.counts[COLUMN[backend]]])),
    rows: (model?.rows ?? []).map(({ row, backends, llvmVersusC }) => ({
      name: row.name,
      kind: row.kind ?? "throughput",
      ...(row.kind === "executable-size" ? { executableSize: {
        cells: Object.fromEntries(COLUMNS.map(column => {
          const size = row.cells[column]!.executableSize;
          return [column, size ? { shippedBytes: size.shipped.bytes, strippedBytes: size.stripped.bytes, sharedLibraryBytes: size.sharedLibraryBytes } : null];
        })),
        strippedVerdicts: Object.fromEntries(BACKENDS.map(backend => [backend, row.strippedVerdicts![COLUMN[backend]]])),
      } } : {}),
      ...(row.sized ? { sized: row.sized, growth: Object.fromEntries(COLUMNS.map(column => [column, row.growth![column]])) } : {}),
      cells: Object.fromEntries(COLUMNS.map(column => {
        const { status, nanoseconds, spread, verified, reason, peakRss } = row.cells[column]!;
        return [column, { status, nanoseconds, spread, verified, reason, peakRss: peakRss ?? null }];
      })),
      backends: Object.fromEntries(BACKENDS.map(backend => {
        const { versus, references, ownBest, slowerThanBest } = backends[COLUMN[backend]];
        return [backend, {
          versus,
          references,
          ownBest,
          slowerThanBest,
        }];
      })),
      llvmVersusC: llvmVersusC && {
        ratio: llvmVersusC.ratio,
        tolerance: llvmVersusC.tolerance,
        trailing: llvmVersusC.trailing && backendOf(llvmVersusC.trailing),
      },
    })),
  };
}

/** How many cases had each outcome, the kinds in alphabetical order. */
function tally(kinds: readonly string[]): Record<string, number> {
  const count: Record<string, number> = {};
  for (const kind of [...kinds].sort()) count[kind] = (count[kind] ?? 0) + 1;
  return count;
}

function test262(root: string, backend: Backend, judge: Judge | undefined) {
  const directory = `results/test262/${backend}`;
  if (!existsSync(join(root, directory))) return undefined;
  const slices = readdirSync(join(root, directory)).filter(name => name.endsWith(".tsv")).sort().map(name => {
    const file = `${directory}/${name}`, { header, rows } = parseTest262Record(readFileSync(join(root, file), "utf8"));
    assert.equal(header.backend, backend, `${file} records the ${header.backend} backend`);
    return { slice: name.slice(0, -".tsv".length), file, header, rows };
  });
  const rows = slices.flatMap(({ rows }) => rows);
  const outcomes = rows.map(row => row.outcome);
  return {
    cases: outcomes.length,
    outcomes: tally(outcomes),
    ...(judge && judgedBy(judge, rows)),
    slices: Object.fromEntries(slices.map(({ slice, file, header, rows }) => [slice, {
      file, under: header.under, commit: header.commit, compiler: header.compiler, harness: header.harness,
      cases: rows.length, outcomes: tally(rows.map(row => row.outcome)),
    }])),
  };
}

const TEST262 = "third_party/test262";

/**
 * Who judges a test262 case. One whose front matter names a negative phase
 * other than runtime is judged by the frontend before any backend runs, so the
 * census runs it on C alone (tooling/census/project.ts, populationOf); every
 * other case is one a backend runs.
 */
type Judge = (path: string) => "runtime" | "frontend";

/**
 * Each case's judge, read from its front matter once per summary, since every
 * backend's records name the same cases; undefined without the test262
 * checkout, where the records keep their totals alone.
 */
function test262Judge(root: string): Judge | undefined {
  if (!existsSync(join(root, TEST262))) return undefined;
  const judged = new Map<string, "runtime" | "frontend">();
  return path => {
    let judge = judged.get(path);
    if (judge === undefined) {
      const file = join(root, TEST262, path);
      assert.ok(existsSync(file), `a test262 record names ${path}, which the checkout at ${TEST262} does not have`);
      const phase = negativePhaseOf(readFileSync(file, "utf8"));
      judged.set(path, (judge = phase === undefined || phase === "runtime" ? "runtime" : "frontend"));
    }
    return judge;
  };
}

function judgedBy(judge: Judge, rows: readonly { path: string; outcome: string }[]) {
  const outcomes = { runtime: [] as string[], frontend: [] as string[] };
  for (const row of rows) outcomes[judge(row.path)].push(row.outcome);
  return {
    runtime: { cases: outcomes.runtime.length, outcomes: tally(outcomes.runtime) },
    frontend: { cases: outcomes.frontend.length, outcomes: tally(outcomes.frontend) },
  };
}

/** How many cases each record file has no row for yet, by the full check's own notion of pending. */
type Pending = ReadonlyMap<string, number>;
function pendingByRecord(root: string): Pending {
  const pending = new Map<string, number>();
  for (const family of [typescriptFamily,compileFamily,runFamily,dexFamily])
    for (const one of family.pending(root, NO_RUN)) pending.set(one.record, (pending.get(one.record) ?? 0) + 1);
  return pending;
}

function typescript(root: string, backend: Backend, pending: Pending) {
  const file = `results/typescript/${backend}/cases.tsv`;
  if (!existsSync(join(root, file))) return undefined;
  const { metadata, cases } = parseTypeScriptRecord(readFileSync(join(root, file), "utf8"));
  assert.equal(metadata.backend, backend, `${file} records the ${metadata.backend} backend`);
  const { version, commit, compiler, harness, under } = metadata;
  return {
    file, version, commit, compiler, harness, under,
    cases: cases.size, outcomes: tally([...cases.values()].map(one => one.kind)), pending: pending.get(file) ?? 0,
  };
}

function benchmarks(root: string, backend: Backend, pending: Pending) {
  const file = compileRecordPath(backend);
  if (!existsSync(join(root, file))) return undefined;
  const { metadata, rows } = parseBenchmarkRecord(readFileSync(join(root, file), "utf8"));
  assert.equal(metadata.backend, backend, `${file} records the ${metadata.backend} backend`);
  const { version, commit, compiler, harness, under } = metadata;
  return {
    file, version, commit, compiler, harness, under,
    scopes: Object.fromEntries(metadata.scopes.map(scope => {
      const outcomes = rows.filter(row => row.scope === scope).map(row => row.outcome.kind);
      return [scope, { cases: outcomes.length, outcomes: tally(outcomes) }];
    })),
    pending: pending.get(file) ?? 0,
  };
}

function benchmarkRuns(root: string, backend: Backend, pending: Pending) {
  const file = (BENCH_AGREE_BACKENDS as readonly string[]).includes(backend) ? runsRecord(backend) : null;
  if (file === null || !existsSync(join(root, file))) return undefined;
  const { metadata, rows } = parseRunRecord(readFileSync(join(root, file), "utf8"));
  assert.equal(metadata.backend, backend, `${file} records the ${metadata.backend} backend`);
  const { version, commit, compiler, under } = metadata;
  return {
    file, version, commit, compiler, under,
    cases: rows.size, outcomes: tally([...rows.values()].map(run => run.kind)), pending: pending.get(file) ?? 0,
  };
}

function dex(root: string, backend: Backend, pending: Pending) {
  if (backend !== "jvm" || !existsSync(join(root, DEX_RECORD))) return undefined;
  const rows = recordedOutcomes(readFileSync(join(root, DEX_RECORD), "utf8"));
  return { file: DEX_RECORD, cases: rows.length, outcomes: tally(rows.map(row => row.outcome.kind)), pending: pending.get(DEX_RECORD) ?? 0 };
}

/** Count by count, the sum of several tallies: a key one lacks counts nothing there. */
function summed(tallies: readonly Readonly<Record<string, number>>[]): Record<string, number> {
  const total: Record<string, number> = {};
  for (const counts of tallies) for (const [key, n] of Object.entries(counts)) total[key] = (total[key] ?? 0) + n;
  return Object.fromEntries(Object.entries(total).sort(([a, m], [b, n]) => n - m || a.localeCompare(b)));
}

/** How many test262 files a directory holds, as the inventory counts them: every `.js` but a `_FIXTURE.js` module dependency. */
function test262Files(directory: string): number {
  return readdirSync(directory, { withFileTypes: true, recursive: true })
    .filter(entry => entry.isFile() && entry.name.endsWith(".js") && !entry.name.endsWith("_FIXTURE.js")).length;
}

const CENSUS_STEPS = BACKENDS.map(backend => `test262-census-${backend}`);
const CENSUS_SLICES = BACKENDS.flatMap(backend =>
  Object.entries(TEST262_SLICES).map(([slice, under]) => ({ backend, slice, under })));

function censusReports(run: string) {
  return CENSUS_SLICES.map(({ backend, slice, under }) => {
    const file = censusReportPath(run, backend, slice);
    const report = parseCensusReport(readFileSync(file, "utf8"), file);
    assert.deepEqual([report.backend, report.under], [backend, under], `${file} reports ${report.under} on ${report.backend}`);
    return { backend, slice, file, report };
  });
}

/** The whole test262 suite from one full wide run whose census steps passed. */
function census(root: string, fullCheck: string) {
  const hasReports = (run: string) =>
    CENSUS_SLICES.every(({ backend, slice }) => existsSync(censusReportPath(run, backend, slice)));
  for (const source of wideRunsPassing(fullCheck, CENSUS_STEPS, hasReports)) {
    let reports;
    try { reports = censusReports(source.run); }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") continue; // Retired while reading.
      throw error;
    }
    return { ...source, ...censusTotals(root, reports) };
  }
  return undefined;
}

function censusTotals(root: string, reports: ReturnType<typeof censusReports>) {
  const totals = (of: readonly CensusReport[]) => ({
    selected: of.reduce((n, r) => n + r.selected, 0), cases: of.reduce((n, r) => n + r.cases, 0), attempted: of.reduce((n, r) => n + r.attempted, 0),
    outcomes: Object.fromEntries(CENSUS_OUTCOMES.map(o => [o, of.reduce((n, r) => n + r.outcomes[o], 0)])),
    inScope: { cases: of.reduce((n, r) => n + r.inScope.cases, 0), pass: of.reduce((n, r) => n + r.inScope.pass, 0) },
    excluded: of.reduce((n, r) => n + r.excluded, 0), negativesAccepted: of.reduce((n, r) => n + r.negativesAccepted, 0),
    notAttempted: summed(of.map(r => r.notAttempted)), refused: summed(of.map(r => r.refused)), degraded: of.some(r => r.degraded),
  });
  const measured = new Set(reports.map(({ report }) => report.under)), tests = join(root, TEST262, "test");
  const unmeasured = !existsSync(tests) ? {} : Object.fromEntries(readdirSync(tests, { withFileTypes: true })
    .filter(entry => entry.isDirectory() && !measured.has(`test/${entry.name}`)).map(entry => entry.name).sort()
    .map(name => [`test/${name}`, test262Files(join(tests, name))]));
  return {
    backends: Object.fromEntries(BACKENDS.map(backend => {
      const own = reports.filter(one => one.backend === backend);
      return [backend, { ...totals(own.map(one => one.report)), slices: Object.fromEntries(own.map(({ slice, file, report }) => [slice, { file, ...report }])) }];
    })),
    unmeasured,
  };
}

/**
 * Every backend's records, counted by outcome, and the whole suite as the
 * full check's census last measured it when `fullCheck` names its state
 * file (tooling/full-check/state.ts): the command reads the full check's own,
 * and a caller that names none reads only the tree.
 */
export function conformanceSummary(root: string, { fullCheck }: { fullCheck?: string } = {}) {
  const pending = pendingByRecord(root), judge = test262Judge(root);
  const whole = fullCheck === undefined ? undefined : census(root, fullCheck);
  return {
    ...envelope("conformance", root),
    ...(whole && { census: whole }),
    backends: Object.fromEntries(BACKENDS.map(backend => {
      const records = {
        test262: test262(root, backend, judge),
        typescript: typescript(root, backend, pending),
        benchmarks: benchmarks(root, backend, pending),
        benchmarkRuns: benchmarkRuns(root, backend, pending),
        dex: dex(root, backend, pending),
      };
      return [backend, Object.fromEntries(Object.entries(records).filter(([, record]) => record !== undefined))];
    })),
  };
}

export function summary(kind: Kind, root: string, options: { fullCheck?: string } = {}) {
  return kind === "benchmarks" ? benchmarkSummary(root) : conformanceSummary(root, options);
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const [kind, ...rest] = process.argv.slice(2), options = new Map<string, string | undefined>();
  let unknown = false;
  for (let k = 0; k < rest.length; k += 2) {
    if (!["--root", "--full-check"].includes(rest[k]!) || options.has(rest[k]!)) unknown = true;
    options.set(rest[k]!, rest[k + 1]);
  }
  const root = options.has("--root") ? options.get("--root") : fileURLToPath(new URL("../..", import.meta.url));
  // The state path locates the full check's run store.
  const fullCheck = options.has("--full-check") ? options.get("--full-check") : layout().state;
  if (!(KINDS as readonly (string | undefined)[]).includes(kind) || !root || !fullCheck || unknown) {
    console.error(`usage: node tooling/records/summary.ts ${KINDS.join("|")} [--root <tree>] [--full-check <state.json>]`);
    process.exitCode = 2;
  } else {
    try { process.stdout.write(JSON.stringify(summary(kind as Kind, resolve(root), { fullCheck: resolve(fullCheck) }), null, 2) + "\n"); }
    catch (error) { console.error(error instanceof Error ? error.message : String(error)); process.exitCode = 1; }
  }
}
