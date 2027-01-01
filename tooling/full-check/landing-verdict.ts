import {GNU_CPU_MEASURE,cpuByMeasure,zeroGnuTime,type GnuTime} from '../gate/step-time.ts';
// Combine the exact commit's landing evidence with its newly measured work.
// The caller supplies the candidate's current contract under its tree lock.
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { BLOCKERS_RAW_LOG, blockerFixtureLog, coversBlockerFixtures } from "../conformance/blocker-evidence.ts";
import { readLandingVerdict, verdictPath, type VerdictStore } from "../landing/verdict.ts";
import type { VerdictContract } from "../gate/verdict-contract.ts";
import type { Git } from "./git.ts";
import { measuredComparisonComplete, measuredDirectory, measuresRecords } from "../records/measured.ts";
import { listedRecord } from "../records/pending.ts";
import type { Layout } from "./layout.ts";
import type { RunRecord } from "./state.ts";
import { verdictOf, type Measurement } from "./measure.ts";

type Step = { name: string; verdict: string; reason?: string; accepted?: boolean; cpu?: number;cpu_measure?:string;gnu_time?:GnuTime;wall?: number; log?: string; origin?: Record<string, unknown> };
type Summary = {
  schema?: number; environment?: Record<string, unknown>; identities?: Record<string, unknown>;
  steps?: Step[]; wall_s?: number; [key: string]: unknown;
};

function summaryOf(run: string): Summary {
  try { return JSON.parse(readFileSync(join(run, "summary.json"), "utf8")); }
  catch { return {}; }
}

function totalCpu(steps: readonly Step[]): number | null {
  let total = 0;
  for (const step of steps) {
    if (typeof step.cpu === "number" && Number.isFinite(step.cpu) && step.cpu >= 0) total += step.cpu;
    else if (step.verdict !== "SKIPPED") return null;
  }
  return total;
}

function preparationCpu(run: string): number | null {
  try {
    const [wall, user, system] = readFileSync(join(run, "prepare.cpu"), "utf8").trim().split("\n").at(-1)!.split(" ").map(Number);
    return [wall, user, system].every(value => Number.isFinite(value) && value! >= 0) ? user! + system! : null;
  } catch { return null; }
}

export function measureWithLanding(options: {
  home: string; commit: string; tree: string; contract: VerdictContract; requested: readonly string[];
  evidenceRun: string; blockers?: readonly string[]; lastGreen?: RunRecord; log: (line: string) => void;
  measure: (steps: readonly string[], lastGreen?: RunRecord) => Measurement;
  verdictStore?: Pick<VerdictStore, "read">;
}): Measurement {
  const plan = readLandingVerdict(options.home, options.commit, options.tree, options.contract, options.requested, options.verdictStore);
  if (!plan.receipt) {
    options.log("core landing reuse: " + plan.reason);
    return options.measure(options.requested, options.lastGreen);
  }
  const blockers = plan.reused.find(step => step.outcome.name === "blockers" && step.outcome.verdict === "PASS")?.blockerFixtures;
  const namedBlockers = options.blockers?.length ? options.blockers : undefined;
  const blockerEvidence = namedBlockers && coversBlockerFixtures(blockers, namedBlockers) ? blockers : undefined;
  // Outcome receipts transfer evidence. The core's build obligation also
  // supplies current release artifacts for its consumers and the records pin.
  const attempt = (outcome: Step) => outcome.log ? dirname(outcome.log) : plan.receipt!.run;
  plan.reused = plan.reused.filter(({ outcome, notices }) => outcome.name !== "build" &&
    (outcome.name !== "blockers" || !namedBlockers || blockerEvidence) &&
    (!measuresRecords(outcome.name) || new Set(notices.map(listedRecord)).values().every(record =>
      record !== undefined && measuredComparisonComplete(attempt(outcome), outcome.name, record))));
  plan.execute = options.requested.filter(name => !plan.reused.some(step => step.outcome.name === name));
  options.log(`core landing reuse: ${plan.reused.length} checked step(s) from ${plan.receipt.landing}; executing ${plan.execute.join(" ") || "none"}`);
  if (!plan.reused.length) return options.measure(options.requested, options.lastGreen);
  const fresh = plan.execute.length ? options.measure(plan.execute, options.lastGreen) : undefined;
  if (fresh?.verdict === "interrupted") return fresh;
  const reusedNames = plan.reused.map(step => step.outcome.name);
  const steps: Measurement["steps"] = { ...fresh?.steps };
  // Keep the failed gate's report intact. A report failure can leave too
  // little disk space to write a combined summary and the reused logs.
  if (fresh?.reason) {
    for (const name of reusedNames) steps[name] = "PASS";
    return { ...fresh, steps, reused: reusedNames };
  }
  const run = fresh?.run ?? options.evidenceRun;
  mkdirSync(run, { recursive: true });
  if (blockerEvidence) writeFileSync(join(run, BLOCKERS_RAW_LOG), blockerFixtureLog(blockerEvidence));
  const summary: Summary = fresh ? summaryOf(run) : { wall_s: 0 };
  const reasons: Measurement["reasons"] = { ...fresh?.reasons };
  const rows = new Map((summary.steps ?? []).map(step => [step.name, step]));
  for (const reused of plan.reused) {
    const name = reused.outcome.name, log = join(run, name + ".log");
    const candidates = measuredDirectory(attempt(reused.outcome), name);
    if (measuresRecords(name) && existsSync(candidates)) {
      cpSync(candidates, measuredDirectory(run, name), { recursive: true });
    }
    writeFileSync(log, [...reused.notices, ...reused.platforms.map(platform => platform.line)].join("\n") + "\n");
    steps[name] = "PASS";
    rows.set(name, { ...reused.outcome,cpu_measure:reused.outcome.cpu_measure??GNU_CPU_MEASURE,gnu_time:zeroGnuTime(),cpu: 0, wall: 0, log,
      origin: { kind: "landing", commit: plan.receipt.commit, landing: plan.receipt.landing, run: plan.receipt.run,
        profile: plan.receipt.profile, contract: plan.receipt.contract.identity, cpu: reused.outcome.cpu,cpu_measure:reused.outcome.cpu_measure??GNU_CPU_MEASURE,gnu_time:reused.outcome.gnu_time,wall: reused.outcome.wall } });
  }
  for (const name of plan.execute) {
    if (!steps[name]) { steps[name] = "HELD"; reasons[name] = "fresh measurement omitted the requested step"; }
    if (!rows.has(name)) rows.set(name, { name, verdict: steps[name] === "HELD" ? "NOT RUN" : steps[name], reason: reasons[name] });
  }
  const verdict = verdictOf(steps);
  const preparation = fresh ? preparationCpu(run) : 0;
  const measuredCpu = totalCpu([...rows.values()]);
  const measuredBy=cpuByMeasure([...rows.values()]);
  if(measuredBy&&preparation!==null)measuredBy[GNU_CPU_MEASURE]=(measuredBy[GNU_CPU_MEASURE]??0)+preparation;
  const creditedBy=cpuByMeasure(plan.reused.map(step=>step.outcome));
  const basis=(totals:Record<string,number>|null)=>totals===null?null:Object.keys(totals).filter(key=>totals[key]!>0).sort().join('+')||GNU_CPU_MEASURE;
  const execution = {
    steps: plan.execute,
    preparation_cpu_s: preparation,
    preparation_cpu_measure:GNU_CPU_MEASURE,
    cpu_measure:basis(measuredBy),cpu_s_by_measure:measuredBy,
    credited_cpu_measure:basis(creditedBy),credited_cpu_s_by_measure:creditedBy,
    gnu_cpu_s:preparation===null?null:[...rows.values()].reduce((sum,row)=>{
      if(row.cpu===undefined&&row.verdict==='SKIPPED')return sum;
      const legacy=row.gnu_time?.cpu??((row.cpu_measure??GNU_CPU_MEASURE)===GNU_CPU_MEASURE?row.cpu:undefined);
      return sum+(legacy??NaN);
    },preparation),
    cpu_s: preparation === null || measuredCpu === null ? null : preparation + measuredCpu,
    credited_cpu_s: totalCpu(plan.reused.map(step => step.outcome)),
    receipt: plan.receipt.landing,
    contract: options.contract.identity,
  };
  const combined = {
    ...summary, schema: 1,
    identities: { ...summary.identities, commit: options.commit },
    environment: { ...summary.environment, canonical: fresh ? summary.environment?.canonical === true : true, contract: options.contract },
    verdict, requested: [...options.requested], executed: plan.execute, execution,
    steps: options.requested.map(name => rows.get(name)),
  };
  writeFileSync(join(run, "summary.json"), JSON.stringify(combined, null, 2) + "\n");
  writeFileSync(join(run, "landing-verdict.json"), JSON.stringify(plan.receipt, null, 2) + "\n");
  return { commit: options.commit, run, steps, reasons, verdict, reused: reusedNames };
}

/** Where core-parts.ts leaves the receipt of a core measured in parts on several machines. */
export const partsReceipt = (layout: Pick<Layout, "home">, commit: string): string => verdictPath(layout.home, commit);

/** The folder whose receipt a core of `commit` reuses: its parts' own when there is one, else the landing's. */
export const receiptHome = (layout: Pick<Layout, "home">, commit: string, landing: string): string =>
  existsSync(partsReceipt(layout, commit)) ? layout.home : landing;

/** The newest commit on main, beyond verified, that a parts' receipt covers. */
export function partsOwed(layout: Pick<Layout, "home">, git: Git, main: string, verified: string | null): string | undefined {
  const folder = dirname(partsReceipt(layout, main));
  if (!verified || !existsSync(folder)) return undefined;
  return readdirSync(folder).filter(name => /^[a-f0-9]{40}\.json$/.test(name)).map(name => name.slice(0, 40))
    .filter(commit => commit !== verified && git.commit(commit) !== null && git.isAncestor(verified, commit) && git.isAncestor(commit, main))
    .reduce<string | undefined>((newest, commit) => newest && git.isAncestor(commit, newest) ? newest : commit, undefined);
}
