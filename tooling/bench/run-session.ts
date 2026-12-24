import {gitArguments} from "../gate/git-arguments/main.ts";
/** Official nts-bench bridge to the shared immutable record authority. */
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { vmToolFlags } from "../jvm/vm-flags.ts";
import { createHash, randomUUID } from "node:crypto";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import {dataDirectory} from "../gate/reader-inputs/main.ts";
import { fileURLToPath } from "node:url";
import { hostname, cpus } from "node:os";
import {
  SESSION_COLUMNS,
  consoleHeader,
  consoleRow,
  POLICY,
  parseRun,
  publishRun,
  renderRuns,
  sealRun,
  sittingDirectory,
  writeSitting,
  type Json,
  type Comparator,
  type RunRecord,
  type RowKind,
} from "./run-record.ts";
import { LAUNCH_KIND } from "./launch-cell.ts";
import { PEAK_RSS_KIND } from "./peak-rss-cell.ts";
import { EXECUTABLE_SIZE_KIND } from "./executable-size-cell.ts";
import { fromNts, type Metadata } from "./run-producers.ts";
import { pinnedComparators, sha256 } from "./comparator-pins.ts";
import { comparatorRecipes } from "./comparator-workspace.ts";
import { groupRows, readBenchmarkGroups } from "./groups.ts";
import { readJournal } from "./run-journal.ts";
import { requireCoveredDepInfo, requireSourceDigest } from "./source-identity.ts";
/**
 * The throughput rows' harness contract: every timed and counted path runs the
 * workload through the harness's one window loop (README, Counting mode).
 */
export const THROUGHPUT_CONTRACT = "one-window-loop-v1";
/**
 * Launch, peak-RSS and executable-size rows measure through their own launch
 * path, not the window loop, so the loop's contract change leaves their
 * contract, and their own-best history, as it was.
 */
export const LAUNCHED_ROW_CONTRACTS = {
  [LAUNCH_KIND]: "opaque-bit-input-v1",
  [PEAK_RSS_KIND]: "opaque-bit-input-v1",
  [EXECUTABLE_SIZE_KIND]: "opaque-bit-input-v1",
} as const satisfies Record<RowKind, string>;
const SOURCE=fileURLToPath(new URL("../..",import.meta.url));
const CASES=relative(SOURCE,fileURLToPath(dataDirectory(new URL("../../benchmarks/cases/",import.meta.url))));
const COMMON=relative(SOURCE,fileURLToPath(dataDirectory(new URL("../../benchmarks/common/",import.meta.url))));
function command(program: string, args: string[], root: string): string {
  const r = spawnSync(program, args, { cwd: root, encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  return r.stdout.trim();
}
export function conditions(): Json {
  return {
    time: new Date().toISOString(),
    load: readFileSync("/proc/loadavg", "utf8").trim(),
    memoryAvailableBytes:
      Number(/^MemAvailable:\s+(\d+)/m.exec(readFileSync("/proc/meminfo", "utf8"))![1]) * 1024,
    cpu5: readFileSync("/proc/stat", "utf8")
      .split("\n")
      .find((l) => l.startsWith("cpu5 "))!,
  };
}
function cleanSources(root: string): void {
  const paths = command("git", gitArguments(["diff", "HEAD", "--name-only"]), root).split("\n").filter(Boolean);
  assert.ok(
    paths.every((p) => p.startsWith("results/")),
    "benchmark source tree is dirty: " + paths.filter((p) => !p.startsWith("results/")).join(", "),
  );
}
/** The commit a count's settle points are of (count-settle.ts), or why it has none. */
export type CountedAt = { commit: string } | { commit: null; why: string };
/**
 * Where a count ran: HEAD, when the checkout outside results/ holds exactly
 * HEAD's files (tracked and untracked) and nts-bench was built from HEAD's
 * sources; otherwise none, and why. A count runs on any tree, but only a
 * point counted at a commit can be recorded as that commit's.
 */
export function countedAt(root: string, sourceDigest: string): CountedAt {
  assert.match(sourceDigest, /^[a-f0-9]{64}$/, "nts-bench names no source digest; rebuild it");
  const commit = command("git", gitArguments(["rev-parse", "HEAD"]), root);
  const changed = [
    ...command("git", gitArguments(["diff", "HEAD", "--name-only"]), root).split("\n"),
    ...command("git", gitArguments(["ls-files", "--others", "--exclude-standard"]), root).split("\n"),
  ].filter((path) => path && !path.startsWith("results/"));
  if (changed.length)
    return { commit: null, why: `the checkout differs from ${commit.slice(0, 12)} at ${changed.slice(0, 5).join(", ")}${changed.length > 5 ? ` and ${changed.length - 5} more` : ""}` };
  try { requireSourceDigest(root, commit, "nts-bench", sourceDigest, "nts-bench"); }
  catch (error) { return { commit: null, why: error instanceof Error ? error.message : String(error) }; }
  return { commit };
}
export function begin(root: string, binary: string, sourceDigest: string): Metadata {
  cleanSources(root);
  const pins = pinnedComparators(root),
    recipes = comparatorRecipes(),
    commit = command("git", gitArguments(["rev-parse", "HEAD"]), root),
    startedAt = new Date().toISOString();
  assert.match(sourceDigest, /^[a-f0-9]{64}$/, "nts-bench names no source digest; rebuild it");
  // nts-bench is the compiler this run records: exactly HEAD's sources under its roots.
  requireCoveredDepInfo(binary, "nts-bench", root, commit);
  requireSourceDigest(root, commit, "nts-bench", sourceDigest, "nts-bench");
  const compilerCommit = commit;
  const inventory = readdirSync(join(root, CASES), { withFileTypes: true })
    .filter((e) => e.isDirectory())
    .map((e) => e.name)
    .sort();
  const files = [
    new URL("../../benchmarks/common/bench.mjs",import.meta.url),
    new URL("../../benchmarks/common/main.cpp",import.meta.url),
    new URL("../../benchmarks/common/harness.h",import.meta.url),
    new URL("../../benchmarks/common/Bench.java",import.meta.url),
    new URL("../../benchmarks/common/BenchPromise.java",import.meta.url),
    new URL("./src/main.rs",import.meta.url),
    new URL("./host-columns.ts",import.meta.url),
    new URL("./comparator-workspace.ts",import.meta.url),
    new URL("./typed-timer.ts",import.meta.url),
    new URL("./launch.c",import.meta.url),
    new URL("./launcher.ts",import.meta.url),
    new URL("./launch-cell.ts",import.meta.url),
    new URL("./launch-marker.ts",import.meta.url),
    new URL("./peak-rss-cell.ts",import.meta.url),
    new URL("./executable-size-cell.ts",import.meta.url),
    new URL("./executable-size.ts",import.meta.url),
    new URL("./layouts-elf.ts",import.meta.url),
  ].map(input=>relative(SOURCE,fileURLToPath(input))).map((path) => ({ path, sha256: sha256(join(root, path)) }));
  const identity = createHash("sha256").update(JSON.stringify(files)).digest("hex");
  const bridge = spawnSync(
    "git",
    gitArguments(["grep", "-n", "-F", "@scriptc/node", "--", CASES, COMMON]),
    { cwd: root, encoding: "utf8" },
  );
  assert.equal(
    bridge.status,
    1,
    "explicit ScriptC Node bridge or failed bridge audit: " + bridge.stdout + bridge.stderr,
  );
  return {
    schemaVersion: 1,
    id: startedAt.slice(0, 10) + "-" + commit.slice(0, 12) + "-" + randomUUID().replaceAll("-", ""),
    startedAt,
    finishedAt: null,
    complete: false,
    inventory,
    columns: [...SESSION_COLUMNS],
    sourceCommit: commit,
    compiler: { commit: compilerCommit, sha256: sha256(binary) },
    harness: { identity, contract: THROUGHPUT_CONTRACT, kindContracts: LAUNCHED_ROW_CONTRACTS, files },
    machine: {
      identity: createHash("sha256")
        .update(JSON.stringify({ host: hostname(), cpus: cpus().map((c) => c.model), cpu: 4 }))
        .digest("hex"),
      conditions: {
        start: conditions(),
        cpu: process.env.NTS_BENCH_CPUS ?? null,
        sibling: 5,
        coreDumps: "all comparator children disable core dumps",
      },
    },
    // Each pinned build with the recipe host-columns.ts runs it under.
    comparators: Object.fromEntries(Object.entries(pins.builds).map(([comparator, build]) =>
      [comparator, build && { ...build, recipe: recipes[comparator as Comparator] }])) as RunRecord["comparators"],
    verdictPolicy: POLICY,
    provenance: {
      kind: "official nts-bench",
      pins: pins.declaration,
      toolchain: {
        clang: command("clang", ["--version"], root),
        java: spawnSync("java", [...vmToolFlags("java"), "-version"], { encoding: "utf8" }).stderr,
      },
    },
  };
}
export function finish(root: string, input: string, directory?: string): string {
  const sealed = seal(root, JSON.parse(readFileSync(input, "utf8")));
  const record = directory === undefined ? sealed : sealRun({ ...sealed, purpose: "sitting", id: sealed.id + "-sitting" });
  const published = directory === undefined ? publishRun(root, record) : writeSitting(root, record, directory);
  const failures = record.rows.flatMap((row) =>
    Object.entries(row.cells)
      .filter(([_, c]) => c.status === "INVALID" || c.status === "BUILD_FAILED")
      .map(([column, c]) => row.name + "/" + column + ": " + c.reason),
  );
  if (failures.length)
    throw new Error(
      "Benchmark observations retained at " + published + "; failed: " + failures.join("; "),
    );
  return directory === undefined ? published : "Benchmark sitting retained at " + published;
}

/** Seal the durable prefix after the session's unit has stopped. */
export function finishBudget(root: string, journal: string, budgetMs: number): { record: string; unreached: string[] } {
  const { raw, unreached } = readJournal(journal);
  const retained = join(root, "results/benchmarks/runs", raw.metadata.id + ".json");
  // The budget can expire during normal publication. Keep an already sealed
  // record's exact identity, rather than re-stamping its observations.
  const session = { kind: "time-budget", budgetMs, unreached };
  const record = existsSync(retained) ? parseRun(JSON.parse(readFileSync(retained, "utf8"))) : seal(root, { ...raw, session });
  // Publication belongs to the controller on the newest main. A budget must
  // not depend on finishing a results commit interrupted in the measured tree.
  const path = join(dirname(journal), record.id + ".json");
  writeFileSync(path, JSON.stringify(record, null, 2) + "\n", { flag: "wx" });
  return { record: path, unreached };
}

function seal(root: string, raw: any): RunRecord {
  cleanSources(root);
  assert.ok(
    raw.metadata,
    "raw run has no captured metadata; import it explicitly as a historical observation",
  );
  const metadata: Metadata = {
    ...raw.metadata,
    finishedAt: new Date().toISOString(),
    complete:
      raw.session === undefined &&
      raw.requested.length === 0 &&
      raw.lanes === null &&
      raw.cases.length === raw.metadata.inventory.length,
    ...(raw.session ? { provenance: { ...raw.metadata.provenance, session: raw.session } } : {}),
    machine: {
      ...raw.metadata.machine,
      conditions: { ...raw.metadata.machine.conditions, end: conditions() },
    },
  };
  const hosts = Object.fromEntries(
    raw.measured.map((m: { shown: string; hosts?: { cells: unknown } }) => [
      m.shown,
      m.hosts?.cells ?? {},
    ]),
  );
  return fromNts(metadata, raw, {}, hosts);
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [mode, root, ...args] = process.argv.slice(2);
  assert.ok(root, "run-session.ts <begin|finish|render|conditions|group> <root>");
  if (mode === "group") {
    const rows = groupRows(readBenchmarkGroups(root), args[0] ?? "");
    if (!rows) throw new Error(`unknown benchmark group \`${args[0]}\``);
    console.log(JSON.stringify(rows));
  } else if (mode === "header") console.log(consoleHeader());
  else if (mode === "row") {
    const raw = JSON.parse(readFileSync(args[0], "utf8"));
    const hosts = Object.fromEntries(
      raw.measured.map((m: { shown: string; hosts?: { cells: unknown } }) => [
        m.shown,
        m.hosts?.cells ?? {},
      ]),
    );
    const run = fromNts({ ...raw.metadata, complete: false }, raw, {}, hosts);
    console.log(consoleRow(run.rows[0]));
  } else if (mode === "begin") console.log(JSON.stringify(begin(root, args[0], args[1])));
  else if (mode === "counted-at") {
    const [digest, ...extra] = args;
    if (typeof digest !== "string" || extra.length) throw new Error("counted-at requires exactly nts-bench's source digest");
    console.log(JSON.stringify(countedAt(root, digest)));
  }
  else if (mode === "finish") {
    assert.ok(args.length === 1 || args.length === 2, "finish needs raw JSON and optional sitting directory");
    console.log(finish(root, args[0], args[1]));
  }
  else if (mode === "sitting-directory") {
    const [directory, ...extra] = args;
    if (typeof directory !== "string" || !directory.length || extra.length)
      throw new Error("sitting-directory requires exactly one non-empty path");
    console.log(sittingDirectory(root, directory));
  }
  else if (mode === "conditions") console.log(JSON.stringify(conditions()));
  else if (mode === "render") {
    if (args[0]) {
      const saved = JSON.parse(readFileSync(args[0], "utf8"));
      parseRun(
        saved.schemaVersion
          ? saved
          : JSON.parse(
              readFileSync(
                join(root, "results/benchmarks/runs", saved.metadata.id + ".json"),
                "utf8",
              ),
            ),
      );
    }
    // Rendering cannot re-stamp or republish old observations as a new run.
    console.log(renderRuns(root));
  } else throw new Error("unknown run-session command: " + mode);
}
