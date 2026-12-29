// One receipt for a core whose steps ran on several machines, in the landing's
// format (landing/verdict.ts). The full check takes its commit next, reuses the
// steps it names and runs every other step here (docs/workflow.md, "After
// landing: the full check").
//
//   node tooling/full-check/core-parts.ts <commit> here=<run> <machine>=<run>...
//
// Each run is a gate run folder already copied under this machine's
// ~/.cache/nts-full-check/runs, with the verdict-contract.json measured before
// it. `here` is this machine's own run: every other part must have built the
// same compiler under the same verdict contract.
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { stripVTControlCharacters } from "node:util";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { isToolingTest } from "../gate/tooling-discovery.ts";
import { validContract, type VerdictContract } from "../gate/verdict-contract.ts";
import { treeOf } from "../landing/git.ts";
import type { StepResult } from "../landing/run.ts";
import { verdictPath, writeLandingVerdict, type LandingVerdict } from "../landing/verdict.ts";
import { NATIVE_COUNTS } from "./counts.ts";
import { Git } from "./git.ts";
import { layout as defaultLayout, type Layout } from "./layout.ts";
import { readSummary, TOOLING_RAW_LOG } from "./measure.ts";

/** Whose evidence a step is. The receipt keeps it on the step's outcome. */
export type PartOrigin = { machine: string; run: string; summary_sha256: string };
type PartStep = StepResult & { measured: PartOrigin[] };
type Part = { origin: PartOrigin; contract: VerdictContract; compiler: string; passed: Map<string, StepResult>; red: string[]; failed: LandingVerdict["deferred"]; files: string[] };

export const HERE = "here";
/** The core's own run supplies the release binaries and the count snapshot that verified's counts are accepted from. */
const ALWAYS_HERE: ReadonlySet<string> = new Set(["build", NATIVE_COUNTS]);

/** The files a tooling step ran, from its own report, or none when the report is not whole. */
export function toolingFilesRun(text: string): string[] {
  let total = 0;
  const files: string[] = [];
  for (const line of stripVTControlCharacters(text).split(/\r?\n/)) {
    total += Number(/^tooling files: ([0-9]+) in /.exec(line)?.[1] ?? 0);
    const row = /^tooling file +[0-9.]+ s from +[0-9.]+ s  (\S+)$/.exec(line);
    if (row) files.push(row[1]!);
  }
  return files.length === total ? files : [];
}

function readPart(machine: string, run: string, commit: string, runs: string): Part {
  const refuse = (why: string): never => { throw Error(`the part of ${machine}: ${why}`); };
  if (dirname(run) !== runs) refuse(`${run} is not a run folder in ${runs}; copy it there first`);
  const text = readFileSync(join(run, "summary.json"), "utf8");
  const summary = JSON.parse(text) as { steps?: StepResult[]; environment?: { canonical?: boolean }; identities?: { commit?: string; dirty?: number; nts?: { sha256?: string } } };
  const { commit: measured, dirty, nts } = summary.identities ?? {};
  if (measured !== commit) refuse(`its commit is ${measured ?? "unknown"}, not ${commit}`);
  if (dirty !== 0) refuse(`its tree had ${dirty ?? "an unknown number of"} changed file(s)`);
  if (summary.environment?.canonical !== true) refuse("it ran with overrides, not in the canonical environment");
  const contract: unknown = JSON.parse(readFileSync(join(run, "verdict-contract.json"), "utf8"));
  if (!validContract(contract)) return refuse("its verdict contract is invalid");
  const compiler = nts?.sha256;
  if (!compiler) return refuse("its summary names no compiler");
  const rows = summary.steps ?? [];
  const read = readSummary(run, commit, rows.map(row => row.name));
  if (read.reason) refuse(read.reason);
  const report = join(run, TOOLING_RAW_LOG), passed = rows.filter(row => read.steps[row.name] === "PASS" && !ALWAYS_HERE.has(row.name));
  return { origin: { machine, run, summary_sha256: createHash("sha256").update(text).digest("hex") }, contract, compiler,
    passed: new Map(passed.map(row => [row.name, { ...row, log: join(run, row.name + ".log") }])),
    red: rows.filter(row => read.steps[row.name] === "FAIL").map(row => row.name),
    failed: rows.filter(row => read.steps[row.name] !== "PASS").map(row => ({ step: row.name,
      why: `${read.steps[row.name] === "FAIL" ? "red" : "held"} on ${machine} (${read.reasons[row.name]}); log ${join(run, row.name + ".log")}` })),
    files: passed.some(row => row.name === "tooling") && existsSync(report) ? toolingFilesRun(readFileSync(report, "utf8")) : [] };
}

/** The parts of a contract that differ, by name. */
function apart(a: VerdictContract, b: VerdictContract): string {
  const flat = (contract: VerdictContract) => new Map(Object.entries(contract.environment).flatMap(([key, value]) =>
    value && typeof value === "object" && !Array.isArray(value)
      ? Object.entries(value).map(([name, inner]) => [`${key}.${name}`, JSON.stringify(inner)] as const) : [[key, JSON.stringify(value)] as const]));
  const left = flat(a), right = flat(b);
  return [...new Set([...left.keys(), ...right.keys()])].filter(key => left.get(key) !== right.get(key)).sort().join(", ");
}

/**
 * Write the receipt of `commit` from its parts' own summaries and logs. A step
 * counts when a part passed it and no part failed it. `tooling` counts when the
 * files the parts passed are exactly the commit's; any other set leaves the
 * whole step to run here. What was red or held on a machine stays in the
 * receipt's `deferred`, with its log, though a green run here follows.
 * Anything wrong with a part refuses the receipt.
 */
export function writePartsReceipt(layout: Layout, git: Git, commit: string, runs: ReadonlyMap<string, string>): LandingVerdict {
  const own = runs.get(HERE);
  if (!own) throw Error("no part of this machine: name its run as here=<run>");
  const parts = [...runs].map(([machine, run]) => readPart(machine, run, commit, layout.runs));
  const here = parts.find(part => part.origin.machine === HERE)!;
  for (const part of parts) {
    const { machine } = part.origin;
    if (part.contract.identity !== here.contract.identity) throw Error(`the part of ${machine}: its verdict contract differs from this machine's in ${apart(part.contract, here.contract)}`);
    if (part.compiler !== here.compiler) throw Error(`the part of ${machine}: its compiler is ${part.compiler}, this machine's is ${here.compiler}`);
  }
  const red = new Set(parts.flatMap(part => part.red)), steps = new Map<string, PartStep>();
  for (const part of parts) for (const [name, row] of part.passed) {
    if (red.has(name)) continue;
    const seen = steps.get(name);
    if (!seen) steps.set(name, { ...row, measured: [part.origin] });
    else if (name === "tooling") Object.assign(seen, { cpu: (seen.cpu ?? NaN) + (row.cpu ?? NaN), measured: [...seen.measured, part.origin] });
  }
  const files = [...new Set(parts.flatMap(part => part.files))].filter(isToolingTest).sort();
  const all = git.run(["ls-tree", "-r", "--name-only", commit, "--", "tooling"]).split("\n").filter(isToolingTest).sort();
  const whole = files.length === all.length && files.every((file, at) => file === all[at]);
  return writeLandingVerdict(layout.home, {
    commit, tree: treeOf({ root: git.cwd, env: git.env }, commit), submission: commit, base: git.firstParent(commit) ?? commit,
    landing: `core parts of ${parts.map(part => part.origin.machine).join(", ")}`,
    selected: {
      selection: { landing: [...steps.keys()].map(step => ({ step, cost: { cpu: 0, measured: true, source: "part" }, seconds: 0 })), deferred: parts.flatMap(part => part.failed),
        estimate: { seconds: 0, build: 0, work: 0, longest: 0, longestStep: null }, budget: { slots: 0, frontends: 0, seconds: 0 }, fits: true },
      ...(whole ? {} : { tooling: { files, deferred: [] } }),
    },
    ran: { state: "green", message: "green", run: own, contract: here.contract, binaries: { nts: here.compiler }, pending: [], refresh: [], wall_s: 0, steps: [...steps.values()] },
  })!;
}

runAsCommand(import.meta.url, () => {
  const [name, ...rest] = process.argv.slice(2), layout = defaultLayout();
  const runs = new Map(rest.map(arg => [arg.slice(0, arg.indexOf("=")), resolve(arg.slice(arg.indexOf("=") + 1))]));
  if (!name || !rest.length || runs.size !== rest.length || rest.some(arg => !/^[a-z0-9-]+=./.test(arg))) throw Error("usage: core-parts.ts <commit> here=<run> <machine>=<run>...");
  const git = new Git(resolve(dirname(fileURLToPath(import.meta.url)), "../.."));
  const commit = git.commit(name);
  if (!commit) throw Error(`no commit ${name}`);
  const receipt = writePartsReceipt(layout, git, commit, runs);
  for (const { outcome, coverage } of receipt.steps)
    console.log(`${outcome.name}\t${coverage === "full" ? "counts" : "runs here: not every file passed"}\t${(outcome as PartStep).measured.map(origin => `${origin.machine} ${basename(origin.run)}`).join(", ")}`);
  for (const { step, why } of receipt.deferred) console.log(`${step}\truns here\t${why}`);
  console.log(`${verdictPath(layout.home, commit)}: ${receipt.steps.length} step(s); every other step runs here when the full check takes ${commit.slice(0, 12)}`);
});
