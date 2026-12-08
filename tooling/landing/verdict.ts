import {futureStateVersion} from '../gate/state-version.ts';
import {versionedRecord} from '../gate/state-file.ts';
import {STEP_CPU_MEASURE,GNU_CPU_MEASURE,validGnuTime} from '../gate/step-time.ts';
// Durable step evidence from the service's actual checked tip. Queue answers
// and log retention can change independently of this portable receipt.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { BLOCKERS_RAW_LOG, blockerFixtureEvidence } from "../conformance/blocker-evidence.ts";
import { validContract, type VerdictContract } from "../gate/verdict-contract.ts";
import { unrunPlatforms, type UnrunPlatform } from "../gate/verdict-policy.ts";
import { isListedLine } from "../records/pending.ts";
import type { Selection } from "./selection.ts";
import type { Ran, StepResult } from "./run.ts";
import {readRustRecordDecisions,type RustRecordDecisionAtRevision} from '../gate/rust-selector-decision.ts';

export type CheckedStep = {
  outcome: StepResult;
  coverage: "full" | "selected";
  notices: string[];
  platforms: UnrunPlatform[];
  blockerFixtures?: ReturnType<typeof blockerFixtureEvidence>;
};
export type LandingVerdict = {
  version: 1;
  commit: string;
  tree: string;
  submission: string;
  landing: string;
  base: string;
  at: string;
  run: string;
  profile: string;
  binaries: Record<string, string | null>;
  contract: VerdictContract;
  steps: CheckedStep[];
  deferred: Selection["deferred"];
  rustRecords?:RustRecordDecisionAtRevision[];
};

const objectId = (value: unknown): value is string => typeof value === "string" && /^[a-f0-9]{40}$/.test(value);
const successful = (step: StepResult): boolean => step.verdict === "PASS" || step.verdict === "SKIPPED" && step.accepted === true;
const binaryIdentities = (value: unknown): boolean => value !== null && typeof value === "object" && !Array.isArray(value) &&
  Object.values(value).every(hash => hash === null || typeof hash === "string" && /^[a-f0-9]{64}$/.test(hash));

export function verdictPath(home: string, commit: string): string {
  if (!objectId(commit)) throw Error("landing verdict needs a full commit ID");
  return join(home, "verdicts", commit + ".json");
}

export type VerdictStore = {
  read(path: string, encoding: "utf8"): string;
  record: typeof versionedRecord;
  timestamp(): string;
};
const liveVerdictStore: VerdictStore = {
  read: readFileSync, record: versionedRecord, timestamp: () => new Date().toISOString(),
};

/** An absent contract is the compatibility path for older candidate gates. */
export function writeLandingVerdict(home: string, input: {
  commit: string; tree: string; submission: string; landing: string; base: string;
  selected: { selection: Selection; interop: string | null; doctests: string | null;rustRecords?:readonly RustRecordDecisionAtRevision[]; tooling?: import('./selection.ts').ToolingScope };
  ran: Ran;
  toolingInventoryChanged?: boolean;
}, store = liveVerdictStore): LandingVerdict | undefined {
  const { ran, selected } = input;
  if (!ran.contract) return undefined;
  if (ran.state !== "green" || !validContract(ran.contract) || !ran.steps.every(successful)) {
    throw Error("only a canonical completed green landing can supply a verdict receipt");
  }
  if (![input.commit, input.tree, input.submission, input.base].every(objectId)) throw Error("landing verdict has an invalid Git identity");
  const names = new Set(ran.steps.map(step => step.name));
  if (names.size !== ran.steps.length || selected.selection.landing.some(step => !names.has(step.step))) {
    throw Error("landing verdict does not cover its selected steps");
  }
  const steps: CheckedStep[] = ran.steps.filter(outcome => !input.toolingInventoryChanged || outcome.name !== "tooling-types").map(outcome => {
    const selection = selected.selection.landing.find(step => step.step === outcome.name);
    if (!selection) throw Error("landing verdict has an unselected step: " + outcome.name);
    const logPath = outcome.log ?? join(ran.run, outcome.name + ".log");
    const log = store.read(logPath, "utf8");
    let blockerFixtures: CheckedStep["blockerFixtures"];
    if (outcome.name === "blockers" && outcome.verdict === "PASS") {
      try { blockerFixtures = blockerFixtureEvidence(store.read(join(dirname(logPath), BLOCKERS_RAW_LOG), "utf8")); }
      catch { /* Older runners need not have written fixture evidence. */ }
    }
    const narrowed = selection.form === "sample" ||
      outcome.name === "interop" && !!selected.interop ||
      outcome.name === "doctests" && !!selected.doctests ||
      outcome.name === "tooling" && !!selected.tooling && (selected.tooling.files !== null || selected.tooling.deferred.length > 0);
    return {
      outcome:{...outcome,...(outcome.cpu!==undefined?{cpu_measure:outcome.cpu_measure??GNU_CPU_MEASURE}:{})}, coverage: narrowed ? "selected" : "full",
      notices: [...new Set(log.split("\n").filter(isListedLine).map(line => line.trim()))],
      platforms: unrunPlatforms(outcome.name, log),
      ...(blockerFixtures ? { blockerFixtures } : {}),
    };
  });
  const receipt: LandingVerdict = {
    version: 1, commit: input.commit, tree: input.tree, submission: input.submission,
    landing: input.landing, base: input.base, at: store.timestamp(), run: ran.run,
    profile: "nts-dev", binaries: ran.binaries ?? {}, contract: ran.contract, steps, deferred: selected.selection.deferred,
    ...(selected.rustRecords?{rustRecords:readRustRecordDecisions(selected.rustRecords)}:{}),
  };
  store.record(verdictPath(home,input.commit),1,receipt,join(home,"verdicts"));
  return receipt;
}

function checkedReceipt(value: unknown): value is LandingVerdict {
  if (!value || typeof value !== "object") return false;
  const receipt = value as LandingVerdict;
  try{if(receipt.rustRecords!==undefined)readRustRecordDecisions(receipt.rustRecords);}catch{return false;}
  return receipt.version === 1 && objectId(receipt.commit) && objectId(receipt.tree) &&
    objectId(receipt.submission) && objectId(receipt.base) && typeof receipt.landing === "string" &&
    typeof receipt.run === "string" && typeof receipt.at === "string" &&
    typeof receipt.profile === "string" && binaryIdentities(receipt.binaries) && validContract(receipt.contract) &&
    receipt.contract.environment.test_profiles.includes(receipt.profile) &&
    Array.isArray(receipt.steps) && Array.isArray(receipt.deferred) &&
    new Set(receipt.steps.map(step => step?.outcome?.name)).size === receipt.steps.length &&
    receipt.steps.every(step => step && ["full", "selected"].includes(step.coverage) &&
      step.outcome && typeof step.outcome.name === "string" && /^[a-z][a-z0-9-]*$/.test(step.outcome.name) && successful(step.outcome) &&
      (step.outcome.binaries === undefined || binaryIdentities(step.outcome.binaries)) &&
      (step.outcome.cpu_measure===undefined||[STEP_CPU_MEASURE,GNU_CPU_MEASURE].includes(step.outcome.cpu_measure))&&
      (step.outcome.gnu_time===undefined||validGnuTime(step.outcome.gnu_time))&&
      Array.isArray(step.notices) && step.notices.every(line => typeof line === "string" && isListedLine(line)) &&
      Array.isArray(step.platforms) && step.platforms.every(platform => platform &&
        typeof platform.platform === "string" && typeof platform.line === "string" && typeof platform.accepted === "boolean"));
}

export type ReusedVerdict = { receipt?: LandingVerdict; reused: CheckedStep[]; execute: string[]; reason?: string };

/** Failure to establish identity executes the caller's whole requested plan. */
export function readLandingVerdict(home: string, commit: string, tree: string, contract: VerdictContract, requested: readonly string[], store: Pick<VerdictStore,"read"> = liveVerdictStore): ReusedVerdict {
  const fallback = (reason: string): ReusedVerdict => ({ reused: [], execute: [...requested], reason });
  let receipt: unknown;
  try { receipt = JSON.parse(store.read(verdictPath(home, commit), "utf8")); }
  catch (error) { return fallback("no readable landing verdict: " + (error as Error).message); }
  const newer=futureStateVersion(receipt,1,verdictPath(home,commit));if(newer)return fallback(newer.message);
  if (!checkedReceipt(receipt)) return fallback("landing verdict has an invalid receipt or outcome");
  if (receipt.commit !== commit || receipt.tree !== tree) return fallback("landing verdict Git identity differs");
  if (!validContract(contract) || receipt.contract.identity !== contract.identity) return fallback("landing verdict environment contract differs");
  const reused = receipt.steps.filter(step => requested.includes(step.outcome.name) && step.coverage === "full" && step.platforms.every(platform => platform.accepted));
  const covered = new Set(reused.map(step => step.outcome.name));
  return { receipt, reused, execute: requested.filter(step => !covered.has(step)) };
}
