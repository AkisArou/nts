// The full check's native-count step (docs/workflow.md, "After landing: the
// full check", native counts): every benchmark row counted on nts C and nts
// LLVM at the tree's commit, compared row by row with an accepted base
// snapshot (tooling/records/native-counts.ts) under count-bands.json's band.
//
//   node tooling/bench/native-counts.ts      the gate step: protocol and base come from the controller
//     [--base <store>/<revision> | --seed]    hand run with a comparison base or explicit seeding
//     [--output <dir>]                       default: the gate run's native-counts/
//     [--bench <nts-bench>] [--base-bench <verified nts-bench>] [--jobs N]
//     [case ...]                             count only these rows: compared, never accepted
//
// Exit 0 green: every comparable count is inside its band or dropped past it,
// and the would-be accepted snapshot of this commit is in <output>/snapshot/.
// Exit 1 red: a count rose past its band, or a row whose base had a count ran
// and produced none. Held (an instrument result, never a verdict against the
// commit): no base was supplied, the base is not the revision it names, the
// count binary was not built from this commit, or the instrument could not
// count a row the base has. The full check accepts <output>/snapshot/ as the
// commit's snapshot only once its whole core run is green.
// Exit 77 (skipped): no explicit flag and no protocol declaration from the controller.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { scopedSpawn } from "../gate/case-spawn.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { admitJob, type JobAdmission } from "../gate/job-admission.ts";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { ToolingInstrumentError } from "../gate/step-result.ts";
import { LEGACY_NATIVE_COUNTS_SKIP, NATIVE_COUNT_PROTOCOL } from "../gate/verdict-policy.ts";
import { durableRecord } from "../gate/durable-record.ts";
import { hostObservations, type HostObservations } from "../gate/host-observations.ts";
import { COUNT_BACKENDS, COUNT_COLUMNS, SNAPSHOT_BENCH, UNSTEADY_LIMIT, absorbedCountApprovals, checkCountAcceptances, compareCounts, emptyCountComparison, movedRows, readCountAcceptances, readSnapshots, sameCountIdentity, verdictOf, writeSnapshots,
  type CountAcceptance, type CountApprovalScope, type CountBackend, type CountComparison, type CountIdentity, type CountObservation, type CountSnapshot, type CountVerdict } from "../records/native-counts.ts";
import { benchmarkCases, benchmarkIdentities } from "./case-inputs.ts";
import { runCells } from "./run-cells.ts";
import { COUNT_REPLAY_REQUEST, fixedRepetitions } from "./count-driver.ts";
import { KNOWN_UNSTEADY } from "./known-unsteady.ts";
import { sourceDigest, sourcePathDifferences } from "./source-identity.ts";
import { countDriverIdentity, hostTools } from "./count-driver-identity.ts";
import { COUNT_DRIVER_ENTRY, countProbeLauncher, requireCountCheckout } from "./count-probe-launcher.ts";
import { prepareRecountBase, recountRows, refreshedBase } from "./recount-base.ts";
import { COUNT_DRIVER, RECOUNT_ARM, RECOUNT_DRIVER, RECOUNT_RECEIPTS } from "./recount-driver.ts";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
export const COUNT_BANDS = fileInput(new URL("../../results/benchmarks/count-bands.json", import.meta.url));
/** The variable the full check names a run's base in: a snapshot directory, or `seed`. */
export const COUNT_BASE = "NTS_COUNT_BASE";
/** One row's whole count run, past which it is a runaway the instrument reports. */
export const ROW_WALL_S = 40 * 60;
const hold = (reason: string): never => { throw new ToolingInstrumentError("tooling-setup", `native counts held: ${reason}`); };

const git = (root: string, ...args: string[]) =>
  execFileSync("git", gitArguments(args), { cwd: root, encoding: "utf8" }).trim();

/** A reason as a line: its first non-empty line, at most 300 characters; the row's log keeps the rest. */
export const brief = (reason: string) => {
  const line = reason.split("\n").map(one => one.trim()).find(Boolean) ?? "no reason given";
  return line.length > 300 ? `${line.slice(0, 297)}...` : line;
};

/** One row's structured count lines (nts-bench --counts) as an observation per backend. */
export function rowObservations(text: string, row: string, digest: string, explainMismatch?: () => string): Map<CountBackend, CountObservation> {
  const lines = text.split("\n").filter(Boolean).map(line => JSON.parse(line) as Record<string, unknown>);
  const header = lines.find(line => line.status === "header");
  assert.ok(header, `${row}: the count run wrote no header`);
  if (header.source_digest !== digest) hold(`${row}: nts-bench was built from sources other than this commit's (digest ${String(header.source_digest).slice(0, 12)}, expected ${digest.slice(0, 12)}). Build it at the measured commit.${explainMismatch ? " " + explainMismatch() : ""}`);
  const result = lines.find(line => line.row === row && line.status !== "header");
  const all = (observation: CountObservation) => new Map(COUNT_BACKENDS.map(backend => [backend, observation]));
  if (!result) return all({ kind: "missing", reason: "the count run ended without this row's result" });
  if (result.status === "launch") return all({ kind: "launch" });
  if (result.status === "failed") {
    assert.ok(result.stage === "row" || result.stage === "instrument", `${row}: unknown failure stage ${String(result.stage)}`);
    return all({ kind: "failed", stage: result.stage, reason: brief(String(result.reason)) });
  }
  assert.equal(result.status, "counted", `${row}: unknown row status ${String(result.status)}`);
  const cells = result.cells as Record<string, { instructions?: unknown; reps?: unknown; absent?: unknown; unsettled?: { warmup?: unknown } } | undefined>;
  return new Map(COUNT_BACKENDS.map((backend): [CountBackend, CountObservation] => {
    const cell = cells?.[COUNT_COLUMNS[backend]];
    assert.ok(cell, `${row}: no ${COUNT_COLUMNS[backend]} cell`);
    if (typeof cell.absent === "string") return [backend, { kind: "absent", reason: brief(cell.absent) }];
    // A count the driver marked unsettled is never a base or head.
    if (cell.unsettled !== undefined)
      return [backend, { kind: "absent", reason: `unsettled at warmup ${String(cell.unsettled.warmup)}: an unsettled count is never a base or head` }];
    const { instructions, reps } = cell;
    assert.ok(Number.isSafeInteger(instructions) && (instructions as number) > 0 && Number.isSafeInteger(reps) && (reps as number) > 0, `${row}: malformed ${COUNT_COLUMNS[backend]} count`);
    return [backend, { kind: "counted", instructions: instructions as number, reps: reps as number }];
  }));
}

/** An explicit flag takes precedence. The controller's base requires its protocol declaration. */
export function chosenBase(flag: string | undefined, env: NodeJS.ProcessEnv): string | undefined {
  if (flag === undefined) {
    const protocol = env.NTS_COUNT_PROTOCOL;
    if (protocol === undefined) return undefined;
    if (protocol !== NATIVE_COUNT_PROTOCOL) return hold(`unsupported NTS_COUNT_PROTOCOL ${JSON.stringify(protocol)} (expected ${NATIVE_COUNT_PROTOCOL})`);
  }
  const chosen = flag ?? env[COUNT_BASE];
  if (!chosen) return hold(`no base supplied (${COUNT_BASE}): the full check names each run's base, or seeds one explicitly`);
  return chosen === "seed" ? "seed" : resolve(chosen);
}

/** The base snapshot, refused unless it is the revision it names and every row was measured on that revision's history. */
export function readBase(directory: string, root: string, expected?: string) {
  let read: ReturnType<typeof readSnapshots>;
  try { read = readSnapshots(directory); }
  catch (error) { return hold(`the base ${directory} cannot be read: ${error instanceof Error ? error.message : String(error)}; the full check measures a lost base again, never a neighbour`); }
  if (expected !== undefined && read.fingerprint !== expected)
    hold(`comparison base ${directory} has snapshot digest ${read.fingerprint}, expected ${expected}`);
  const commits = new Set([...read.snapshots.values()].flatMap(one => one.rows.map(row => row.value.commit)));
  for (const commit of commits) {
    try { execFileSync("git", gitArguments(["merge-base", "--is-ancestor", commit, read.revision]), { cwd: root, stdio: "pipe" }); }
    catch { hold(`the base at ${read.revision.slice(0, 12)} holds a row measured at ${commit.slice(0, 12)}, which is not in its history`); }
  }
  const streaks = Object.fromEntries(COUNT_BACKENDS.map(backend => [backend, read.verdict?.backends.find(one => one.backend === backend)?.streaks ?? {}])) as Record<CountBackend, Record<string, number>>;
  return { ...read, walls: read.verdict?.walls ?? {}, streaks };
}

type Measured = { path: string; observations: Map<CountBackend, CountObservation>; wall_s: number };
type BenchInputs = { root: string; commit: string; driver?: string; launcher?: ReturnType<typeof countProbeLauncher>; buildOutput?: string };
const NATIVE_SUFFIX = { c: "nts", llvm: "ntsllvm" } as const;

/** Only comparable base cells request replay. Case directories are immediate
 * children of benchmarks/cases, so their basenames identify the executables. */
export function countReplayRequests(identities: ReadonlyMap<string, CountIdentity>, snapshots?: ReadonlyMap<CountBackend, CountSnapshot>): Map<string, string> {
  const requests = new Map<string, Partial<Record<string, number>>>();
  for (const backend of COUNT_BACKENDS) {
    for (const { path, value } of snapshots?.get(backend)?.rows ?? []) {
      if (!sameCountIdentity(value, identities.get(path))) continue;
      const executable = `${basename(path)}.${NATIVE_SUFFIX[backend]}`;
      const request = requests.get(path) ?? {};
      assert.ok(!Object.hasOwn(request, executable), `native counts: duplicate replay for ${path} (${COUNT_COLUMNS[backend]})`);
      request[executable] = fixedRepetitions(value.reps, `${path} (${COUNT_COLUMNS[backend]}) repetitions`);
      requests.set(path, request);
    }
  }
  return new Map([...requests].map(([path, request]) => [path, JSON.stringify(request)]));
}

/** A historical comparison has no authority to refresh the accepted base. */
export function requireProbeDriver(snapshots: ReadonlyMap<CountBackend, CountSnapshot>, identities: ReadonlyMap<string, CountIdentity>, driver: string): void {
  for (const [backend, snapshot] of snapshots) {
    const mismatch = snapshot.rows.find(({ path, value }) => identities.has(path) && value.driver !== driver);
    if (mismatch) hold(`probe driver ${driver} differs from accepted base driver ${mismatch.value.driver} for ${COUNT_COLUMNS[backend]} ${mismatch.path}`);
  }
}

/** Count one row in a build directory of its own, so rows run at once. */
export async function countRow(bench: string, path: string, output: string, digest: string, env: NodeJS.ProcessEnv, clock: () => number,
  replay: string | undefined, pass: string, inputs: BenchInputs): Promise<Measured> {
  const name = basename(path), build = join(inputs.buildOutput ?? output, "build", name), rows = join(output, "rows");
  mkdirSync(rows, { recursive: true });
  const counts = join(rows, `${name}${pass}.jsonl`), log = join(rows, `${name}${pass}.log`), started = clock();
  const redirect = inputs.launcher?.row();
  const status = await new Promise<{ code: number | null; signal: NodeJS.Signals | null; output: string }>((done, fail) => {
    const child = scopedSpawn(bench, ["--root", inputs.root, "--count", ...(inputs.driver ? ["--count-driver", inputs.driver] : []),
      "--out", build, "--counts", counts, name],
    { cwd: inputs.root, env: { ...env, ...redirect?.env, NTS_BENCH_LANES: COUNT_BACKENDS.join(","), [COUNT_REPLAY_REQUEST]: replay },
      stdio: ["ignore", "pipe", "pipe"], timeout: ROW_WALL_S * 1000 });
    let text = "";
    child.stdout.on("data", part => { text += part; }); child.stderr.on("data", part => { text += part; });
    child.once("error", fail); child.once("close", (code, signal) => done({ code, signal, output: text }));
  });
  durableRecord(log, { code: status.code, signal: status.signal, output: status.output.split("\n") });
  const wall_s = (clock() - started) / 1000;
  try { if (existsSync(join(build, "phases", `${name}.phases.json`))) renameSync(join(build, "phases", `${name}.phases.json`), join(rows, `${name}${pass}.phases.json`)); }
  finally { rmSync(build, { recursive: true, force: true }); }
  if (!existsSync(counts)) {
    const why = status.signal ? `stopped by ${status.signal}` : `exited ${status.code} before writing a result`;
    return { path, wall_s, observations: new Map(COUNT_BACKENDS.map(backend => [backend, { kind: "missing", reason: `nts-bench ${why}; see ${log}` }])) };
  }
  const observations = rowObservations(readFileSync(counts, "utf8"), name, digest, () => {
    try {
      const { checkoutOnly, commitOnly } = sourcePathDifferences(inputs.root, inputs.commit, "nts-bench", env);
      return `Source paths only in the current checkout: ${JSON.stringify(checkoutOnly)}. Source paths only in the commit: ${JSON.stringify(commitOnly)}.`;
    } catch (error) {
      return `Could not compare current checkout and commit source paths: ${String(error)}`;
    }
  });
  if (redirect) {
    const binaries = redirect.redirected();
    for (const [backend, observation] of observations)
      if (observation.kind === "counted" && !binaries.includes(`${name}.${NATIVE_SUFFIX[backend]}`))
        hold(`${path} (${COUNT_COLUMNS[backend]}) reported a count without a controller driver redirect; see ${log}`);
  }
  // A run that ended badly after writing its row: the row stands only if nts-bench says it failed it.
  if (status.code !== 0 && [...observations.values()].some(one => one.kind === "counted"))
    for (const backend of COUNT_BACKENDS) observations.set(backend, { kind: "missing", reason: `nts-bench exited ${status.code ?? status.signal} after counting; see ${log}` });
  return { path, wall_s, observations };
}

/** Where a green run leaves the snapshot it would have accepted: `<output>/snapshot/<revision>/`. */
export const candidateStore = (output: string) => join(output, "snapshot");

/** The band of each backend's column, from count-bands.json (count_noise.rs reads the same record). */
export function readBands(text = readFileSync(fileURLToPath(COUNT_BANDS), "utf8")): Record<CountBackend, number> {
  const record = JSON.parse(text) as { columns?: { name: string; band_basis_points: number }[] };
  return Object.fromEntries(COUNT_BACKENDS.map(backend => {
    const column = record.columns?.find(one => one.name === COUNT_COLUMNS[backend]);
    assert.ok(column && Number.isSafeInteger(column.band_basis_points), `count-bands.json has no band for ${COUNT_COLUMNS[backend]}`);
    return [backend, column.band_basis_points];
  })) as Record<CountBackend, number>;
}

/** What a comparison prints, by kind, one line a row. */
export function comparisonLines(one: CountComparison): string[] {
  const kinds: [keyof CountComparison, string][] = [["rose", "ROSE past its band"], ["lost", "LOST its count"], ["stuck", "STUCK UNSTEADY"], ["held", "held"], ["unsteady", "UNSTEADY, not compared"], ["dropped", "dropped past its band, recorded"],
    ["acceptedRises", "approved rise, recorded"], ["droppedAcceptances", "dropped approval"], ["absorbedAcceptances", "absorbed approval"], ["inertAcceptances", "inert approval"],
    ["pending", "pending, recorded"], ["invalidated", "invalidated, recorded fresh"], ["gone", "gone"], ["unmeasured", "unmeasured"]];
  return kinds.flatMap(([kind, word]) => (one[kind] as { path: string; text: string }[]).map(line => `${COUNT_COLUMNS[one.backend]} ${word}: ${line.path}: ${line.text}`));
}

function reportComparisons(output: string, revision: string, base: string | null, comparisons: CountComparison[], walls: CountVerdict["walls"]): CountVerdict {
  const verdict: CountVerdict = { version: 1, revision, base, verdict: verdictOf(comparisons),
    backends: comparisons.map(({ snapshot: _, ...rest }) => rest), walls };
  for (const one of comparisons) for (const line of comparisonLines(one)) console.log(line);
  for (const one of comparisons) console.log(`${COUNT_COLUMNS[one.backend]}: ${one.kept} kept, ${one.dropped.length} dropped, ${one.pending.length} pending, ${one.invalidated.length} invalidated, `
    + `${one.acceptedRises.length} approved rise(s), ${one.droppedAcceptances.length} dropped approval(s), ${one.absorbedAcceptances.length} absorbed approval(s), ${one.inertAcceptances.length} inert approval(s), `
    + `${one.rose.length} rose, ${one.lost.length} lost, ${one.held.length} held, ${one.unsteady.length} unsteady, ${one.stuck.length} unsteady past ${UNSTEADY_LIMIT} mains, ${one.unmeasured.length} unmeasured, ${one.gone.length} gone`);
  durableRecord(join(output, "verdict.json"), verdict);
  if (verdict.verdict === "fail") console.log(`native counts RED at ${revision.slice(0, 12)} against ${base?.slice(0, 12) ?? "no base"}`);
  return verdict;
}

function observed(backend: CountBackend, rows: ReadonlyMap<string, Measured>) {
  return new Map([...rows].map(([path, row]) => [path, row.observations.get(backend)!]));
}

type Recount = {
  base: ReturnType<typeof readBase>; identities: ReadonlyMap<string, CountIdentity>;
  directory: string; driver: string; paths: string[]; cache: boolean;
};

/** Reuse only cells of this accepted snapshot recounted at this driver. */
export function cachedRecount(plan: Recount) {
  const { directory, base, driver, cache } = plan;
  const store = join(directory, "recounts", base.fingerprint, driver);
  const path = join(store, base.revision);
  const cached = cache && existsSync(path) ? readSnapshots(path).snapshots : undefined;
  return { store, cached };
}

export async function recountBase(plan: Recount, cached: ReturnType<typeof cachedRecount>, lanes: number,
  measure: (path: string) => Promise<Measured>): Promise<ReadonlyMap<CountBackend, CountSnapshot>> {
  const { base, identities } = plan;
  const needed = recountRows(base.snapshots, identities);
  const previous = new Map(COUNT_BACKENDS.map(backend => [backend, new Map(cached.cached?.get(backend)?.rows.map(row => [row.path, row.value]))]));
  const savedCell = (path: string, backend: CountBackend, reps: number) => {
    const saved = previous.get(backend)!.get(path);
    return saved && sameCountIdentity(saved, identities.get(path)) && saved.commit === base.revision && saved.reps === reps ? saved : undefined;
  };
  const missing = plan.paths.filter(path => [...(needed.get(path) ?? [])].some(([backend, before]) => !savedCell(path, backend, before.reps)));
  console.log(`native counts: verified ${base.revision.slice(0, 12)} under driver ${plan.driver.slice(0, 12)}, ${missing.length} row(s) to recount`);
  const measured = new Map((await runCells(missing.map(path => ({ path, backend: "native-counts" })), lanes,
    cell => measure(cell.path))).map(row => [row.path, row]));
  const updated = COUNT_BACKENDS.map(backend => {
    const counts = observed(backend, measured);
    for (const [path, cells] of needed) {
      const before = cells.get(backend), saved = before && savedCell(path, backend, before.reps);
      if (saved) counts.set(path, { kind: "counted", ...saved });
    }
    return refreshedBase(base.snapshots.get(backend)!, identities, counts, (path, reason) =>
      hold(`cannot recount verified ${base.revision.slice(0, 12)} under the new driver: ${COUNT_COLUMNS[backend]} ${path}: ${reason}`));
  });
  if (plan.cache && missing.length) {
    const rows = updated.map(snapshot => {
      const byPath = previous.get(snapshot.metadata.backend)!;
      for (const row of snapshot.rows) if (needed.get(row.path)?.has(snapshot.metadata.backend)) byPath.set(row.path, row.value);
      return { metadata: snapshot.metadata, rows: [...byPath].map(([path, value]) => ({ path, value })) };
    });
    writeSnapshots(cached.store, rows, { version: 1, revision: base.revision, base: null, verdict: "pass", backends: [], walls: {} });
  }
  return new Map(updated.map(snapshot => [snapshot.metadata.backend, snapshot]));
}

/** A dropped approval is a red finding even if the driver cannot replay the base. */
export function checkProbeBase(revision: string, base: Pick<ReturnType<typeof readBase>, "revision" | "verdict" | "snapshots">,
  identities: ReadonlyMap<string, CountIdentity>, driver: string, acceptances: readonly CountAcceptance[], approvalScope?: CountApprovalScope): CountComparison[] {
  const approvals = COUNT_BACKENDS.map(backend => ({
    ...emptyCountComparison(backend, revision),
    ...checkCountAcceptances(backend, acceptances, absorbedCountApprovals(backend, base), identities, undefined, approvalScope).verdict,
  }));
  if (verdictOf(approvals) === "fail") return approvals;
  requireProbeDriver(base.snapshots, identities, driver);
  return [];
}

/** `host` supplies the step's clock and width: a test's own observations, else the live host's. */
export async function runNativeCounts(args = process.argv.slice(2), env: NodeJS.ProcessEnv = process.env, host?: HostObservations): Promise<number> {
  let baseFlag: string | undefined, output: string | undefined, bench: string | undefined, jobs: number | undefined, probe: string | undefined;
  let expectedSnapshot: string | undefined, baseBench: string | undefined;
  const selected: string[] = [];
  while (args.length) {
    const flag = args.shift();
    if (flag === "--base") { baseFlag = args.shift(); assert.ok(baseFlag, "--base needs a snapshot directory"); }
    else if (flag === "--seed") baseFlag = "seed";
    else if (flag === "--output") { output = args.shift(); assert.ok(output, "--output needs a directory"); }
    else if (flag === "--bench") { bench = args.shift(); assert.ok(bench, "--bench needs a binary"); }
    else if (flag === "--base-bench") { baseBench = args.shift(); assert.ok(baseBench, "--base-bench needs a binary"); }
    else if (flag === "--probe") { probe = args.shift(); assert.match(probe ?? "", /^[0-9a-f]{40}$/, "--probe needs the measured commit at cwd"); }
    else if (flag === "--snapshot-digest") { expectedSnapshot = args.shift(); assert.match(expectedSnapshot ?? "", /^[0-9a-f]{64}$/, "--snapshot-digest needs the expected SHA-256"); }
    else if (flag === "--jobs") { jobs = Number(args.shift()); assert.ok(Number.isSafeInteger(jobs) && jobs >= 1, "--jobs takes a whole number of at least 1"); }
    else if (flag && !flag.startsWith("-")) {
      const path = `benchmarks/cases/${flag}`;
      assert.ok(!selected.includes(path), `native counts: duplicate benchmark case ${path}`);
      selected.push(path);
    }
    else assert.fail(`usage: native-counts.ts [--base <store>/<revision> | --seed] [--probe <commit>] [--output <dir>] [--bench <nts-bench>] [--base-bench <nts-bench>] [--jobs N] [case ...]; not ${flag}`);
  }
  const chosen = chosenBase(baseFlag, env);
  if (chosen === undefined) {
    if (probe) hold("a probe needs the controller's comparison base");
    console.log(LEGACY_NATIVE_COUNTS_SKIP);
    return 77;
  }
  if (probe && chosen === "seed") hold("a probe needs a comparison base");
  const observations = host ?? hostObservations(env);
  const root = probe ? process.cwd() : ROOT;
  output = resolve(output ?? (env.NTS_GATE_RUN_DIR ? join(env.NTS_GATE_RUN_DIR, "native-counts") : hold("no --output, and no gate run directory")));
  bench = resolve(bench ?? (env.NTS_BIN ? join(dirname(env.NTS_BIN), "nts-bench") : join(root, "target/release/nts-bench")));
  if (!existsSync(bench)) hold(`no count binary at ${bench}`);
  if (baseBench && !existsSync(baseBench)) hold(`no verified count binary at ${baseBench}`);
  const commit = probe ?? git(root, "rev-parse", "HEAD");
  if (probe) requireCountCheckout(root, commit);
  const controller = probe ? git(ROOT, "rev-parse", "HEAD") : undefined;
  const controllerBlob = controller ? git(ROOT, "rev-parse", `${controller}:${COUNT_DRIVER_ENTRY}`) : undefined;
  if (controllerBlob && git(ROOT, "hash-object", COUNT_DRIVER) !== controllerBlob) hold(`controller count driver differs from ${controller}:${COUNT_DRIVER_ENTRY}`);
  const base = chosen === "seed" ? null : readBase(chosen, root, expectedSnapshot);
  // The policy module and its data belong to the controller in a probe.
  const acceptances = readCountAcceptances();
  const bands = readBands(), tools = hostTools(env), driver = countDriverIdentity(root, commit, tools, controllerBlob), digest = sourceDigest(root, commit, "nts-bench");
  rmSync(output, { recursive: true, force: true }); mkdirSync(output, { recursive: true });
  const scratchBase = env.TMPDIR ?? join(homedir(), ".cache/nts/benchmark-records"); mkdirSync(scratchBase, { recursive: true });
  const scratch = mkdtempSync(join(scratchBase, "native-counts-"));
  let reservation: JobAdmission | undefined;
  let launcher: ReturnType<typeof countProbeLauncher> | undefined;
  let recordProvenance: (() => void) | undefined;
  try {
    const all = benchmarkCases(root);
    for (const path of selected) assert.ok(all.includes(path), `unknown benchmark case: ${path}`);
    // A declaration for a case that no longer exists would hide nothing and
    // mean nothing: it goes with its case (known-unsteady.ts).
    if (!probe) for (const [path, { issue }] of KNOWN_UNSTEADY) assert.ok(all.includes(path), `known-unsteady.ts declares ${path} (#${issue}), which is not a benchmark case`);
    const paths = selected.length ? all.filter(path => selected.includes(path)) : all;
    const cases = new Set(all);
    const approvalScope = { cases, ownerCases: probe && acceptances.length ? new Set(benchmarkCases(ROOT, { allowEmpty: true })) : cases };
    const sources = await benchmarkIdentities(root, paths, scratch);
    const identities = new Map(paths.map(path => [path, { source: sources.get(path)!, driver }]));
    let inputs: BenchInputs = { root, commit };
    if (probe && base) {
      const preflight = checkProbeBase(commit, base, identities, driver, acceptances, approvalScope);
      if (preflight.length) {
        reportComparisons(output, commit, base.revision, preflight, {});
        return 1;
      }
      const candidateBlob = git(root, "rev-parse", `${commit}:${COUNT_DRIVER_ENTRY}`);
      if (execFileSync(bench, ["--help"], { cwd: root, env, encoding: "utf8" }).includes("--count-driver <file>"))
        inputs = { root, commit, driver: COUNT_DRIVER };
      else {
        // The gate's run temporary also reclaims the launcher if the step is killed.
        launcher = countProbeLauncher(root, candidateBlob, COUNT_DRIVER, env, scratch);
        inputs = { root, commit, launcher };
      }
      recordProvenance = () => durableRecord(join(output!, "provenance.json"), {
        version: 1, commit, controller, base: base.revision, snapshot: base.fingerprint, digest,
        driver: { identity: driver, candidate: candidateBlob, controller: controllerBlob, redirected: Boolean(launcher),
          ...(launcher ? { launcher: launcher.sha256, redirects: launcher.redirects() } : {}) },
        cases: Object.fromEntries(identities),
      });
    }
    // The longest rows first, by their wall in the base's run: a long row
    // started last is the run's whole tail.
    const walls = base?.walls ?? {};
    const order = [...paths].sort((a, b) => (walls[b] ?? Infinity) - (walls[a] ?? Infinity) || (a < b ? -1 : 1));
    const changes = !probe && base ? recountRows(base.snapshots, identities) : undefined;
    const plan: Recount | undefined = base && changes?.size ? {
      base, identities, directory: chosen, driver, paths: order.filter(path => changes.has(path)),
      cache: !selected.length && !baseFlag,
    } : undefined;
    // Both arms of a transition do the same work size. The old count itself
    // never participates, even when its repetition count is replayed.
    const replaySnapshots = plan && new Map([...plan.base.snapshots].map(([backend, snapshot]) => [backend, {
      ...snapshot, rows: snapshot.rows.map(row => changes?.get(row.path)?.has(backend)
        ? { path: row.path, value: { ...row.value, driver } } : row),
    }]));
    const replay = countReplayRequests(identities, replaySnapshots ?? base?.snapshots);
    const width = jobs ?? (env.NTS_GATE_JOBS ? Number(env.NTS_GATE_JOBS) : Math.min(8, observations.availableWidth()));
    assert.ok(Number.isSafeInteger(width) && width >= 1, `the step's workers are a whole number of at least 1, not ${env.NTS_GATE_JOBS}`);
    const lanes = Math.max(1, Math.min(width, order.length));
    console.log(`native counts at ${commit.slice(0, 12)} against ${base ? `base ${base.revision.slice(0, 12)}` : "no base (seeding)"}: ${paths.length} rows, ${lanes} at once; bands ${JSON.stringify(bands)} bp; driver ${driver.slice(0, 12)} (${tools.clang}; ${tools.perf})`);
    reservation = await admitJob({ key: "native-counts", what: `native counts at ${commit.slice(0, 12)}, ${lanes} rows at once` }, { report: line => console.error(line) });
    const receipts = join(scratch, "recount-receipts");
    if (plan) mkdirSync(receipts);
    const clock = () => observations.now();
    const measured = await runCells(order.map(path => ({ path, backend: "native-counts" })), lanes, cell => {
      const capture = changes?.has(cell.path);
      return countRow(bench!, cell.path, output!, digest, capture ? { ...env, [RECOUNT_RECEIPTS]: receipts, [RECOUNT_ARM]: "candidate" } : env,
        clock, replay.get(cell.path), "", capture ? { ...inputs, driver: RECOUNT_DRIVER } : inputs);
    },
      { ended: (_, row) => console.log(`counted ${row.path} in ${row.wall_s.toFixed(0)} s: ${[...row.observations].map(([backend, one]) => `${backend} ${one.kind}`).join(", ")}`) });
    const byPath = new Map(measured.map(row => [row.path, row]));
    const startedRecount = clock();
    let snapshots: ReadonlyMap<CountBackend, CountSnapshot> | undefined = base?.snapshots;
    if (plan) {
      let prepared: ReturnType<typeof prepareRecountBase> | undefined, baseDigest: string | undefined;
      snapshots = await recountBase(plan, cachedRecount(plan), lanes, async path => {
        if (!prepared) {
          try {
            prepared = prepareRecountBase(root, plan.base.revision, scratch, baseBench ? resolve(baseBench) : join(chosen, SNAPSHOT_BENCH), env);
          } catch (error) {
            return hold(`cannot prepare verified ${plan.base.revision.slice(0, 12)} for a recount: ${brief(String(error))}`);
          }
          baseDigest = sourceDigest(prepared.root, plan.base.revision, "nts-bench");
          if (!execFileSync(prepared.bench, ["--help"], { cwd: prepared.root, env, encoding: "utf8" }).includes("--count-driver <file>"))
            launcher = countProbeLauncher(prepared.root, git(prepared.root, "rev-parse", `${plan.base.revision}:${COUNT_DRIVER_ENTRY}`), RECOUNT_DRIVER, env, scratch);
        }
        // The native runtime embeds assertion source paths. Give both arms
        // the same build path so that path alone cannot change the image.
        return countRow(prepared.bench, path, join(output!, "recount"), baseDigest!, { ...env, [RECOUNT_RECEIPTS]: receipts, [RECOUNT_ARM]: "base" },
          clock, replay.get(path), "", { root: prepared.root, commit: plan.base.revision, driver: launcher ? undefined : RECOUNT_DRIVER, launcher, buildOutput: output! });
      });
      if (prepared) requireCountCheckout(prepared.root, plan.base.revision);
      const reused = readdirSync(receipts).filter(file => file.endsWith(".reused")).length;
      console.log(`native counts: verified comparison base ready in ${((clock() - startedRecount) / 60000).toFixed(2)} min; reused ${reused} identical executable count(s)`);
    }
    // A selection compares its own rows alone, and is never a snapshot.
    const baseOf = (backend: CountBackend) => {
      const snapshot = snapshots?.get(backend);
      return snapshot && selected.length ? { ...snapshot, rows: snapshot.rows.filter(row => paths.includes(row.path)) } : snapshot ?? null;
    };
    // A count that moved past its band is counted again: a move decides only when it reproduces.
    const moved = [...new Set(COUNT_BACKENDS.flatMap(backend => movedRows({ base: baseOf(backend), identities, observations: observed(backend, byPath), band: bands[backend] })))].sort();
    if (moved.length) console.log(`counting again ${moved.length} row(s) that moved past their band: ${moved.join(", ")}`);
    const repeated = new Map((await runCells(moved.map(path => ({ path, backend: "native-counts" })), Math.max(1, Math.min(lanes, moved.length)),
      cell => countRow(bench!, cell.path, output!, digest, env, () => observations.now(), replay.get(cell.path), ".repeat", inputs))).map(row => [row.path, row]));
    if (probe) requireCountCheckout(root, commit);
    assert.equal(sourceDigest(root, commit, "nts-bench"), digest, "the count sources changed during the run");
    const comparisons = COUNT_BACKENDS.map(backend => compareCounts({ backend, base: baseOf(backend), revision: commit, identities,
      observations: observed(backend, byPath), repeats: observed(backend, repeated), streaks: base?.streaks[backend] ?? {}, known: KNOWN_UNSTEADY, band: bands[backend],
      acceptances, absorbed: absorbedCountApprovals(backend, base), approvalScope }));
    const verdict = reportComparisons(output, commit, base?.revision ?? null, comparisons,
      Object.fromEntries(measured.map(row => [row.path, Math.round(row.wall_s)])));
    if (verdict.verdict === "pass" && selected.length) {
      console.log(`native counts green at ${commit.slice(0, 12)} over ${paths.length} selected row(s); a selection writes no snapshot`);
      return 0;
    }
    if (verdict.verdict === "pass") {
      const written = writeSnapshots(candidateStore(output), comparisons.map(one => one.snapshot), verdict, probe ? undefined : bench);
      console.log(`native counts green at ${commit.slice(0, 12)}; its snapshot ${written} is accepted once the core run is green`);
      return 0;
    }
    if (verdict.verdict === "held") return hold(`${comparisons.reduce((n, one) => n + one.held.length, 0)} comparable count(s) the instrument could not take; see the held lines above`);
    return 1;
  } finally {
    reservation?.release();
    try { await reservation?.closed; } finally {
      try { recordProvenance?.(); }
      finally {
        try { launcher?.close(); } finally { rmSync(scratch, { recursive: true, force: true }); }
      }
    }
  }
}

runAsCommand(import.meta.url, async () => { process.exitCode = await runNativeCounts(); });
