import { readFileSync } from "node:fs";
import { versionedRecord } from "../gate/state-file.ts";
import { countLines, type CountResult } from "./count.ts";
import { readCount, writeCount, type CountRecord } from "./state.ts";
import type { Layout } from "./layout.ts";

const SIX_HOURS_MS = 6 * 60 * 60_000;

type Maintenance = {
  first: string;
  since: string;
  completed: string | null;
  phase: "waiting" | "running" | "finished" | "failed";
  reason: string;
  waited_ms?: number;
};

function readReceipt<T>(file: string): T | null {
  try { return JSON.parse(readFileSync(file, "utf8")) as T; }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw error;
  }
}

const message = (error: unknown) => error instanceof Error ? error.message : String(error);
const duration = (ms: number) => `${Math.max(0, Math.floor(ms / 60_000))} min`;

type LightCount = Pick<Layout, "count" | "lightCount" | "countMaintenance" | "countSweep">;

/** Publishes the verdict for this hour even while maintenance holds a place in the line. */
export function runLightCount(layout: LightCount, now: () => Date, survey: (at: Date) => CountResult, log: (line: string) => void): CountRecord {
  const at = now();
  const first = readCount(layout.lightCount)?.first_at ?? at.toISOString();
  let recorded: CountRecord;
  let lines: string[];
  try {
    const result = survey(at);
    const upkeep = readReceipt<Maintenance>(layout.countMaintenance);
    const full = readCount(layout.count), sweep = readReceipt<{ at: string }>(layout.countSweep);
    const wait = upkeep?.phase === "waiting"
      ? `waiting in the machine line for ${duration(+at - Date.parse(upkeep.since))}: ${upkeep.reason}`
      : upkeep ? `${upkeep.phase} since ${upkeep.since}: ${upkeep.reason}${upkeep.waited_ms === undefined ? "" : `; waited ${duration(upkeep.waited_ms)} in the machine line`}`
        : "no attempt reported";
    const last = `last full count ${full?.at ?? "never"}; last sweep ${sweep?.at ?? "never"}`;
    const elapsed = +at - Date.parse(upkeep?.completed ?? upkeep?.first ?? first);
    if (elapsed > SIX_HOURS_MS) {
      result.red.push(`maintenance: no completed pass for ${duration(elapsed)}; ${wait}; ${last}`);
      result.verdict = "FAIL";
    } else {
      (result.notices ??= []).push(`maintenance: ${wait}; ${last}`);
    }
    recorded = { at: at.toISOString(), first_at: first, verdict: result.verdict, lines: [...result.red, ...result.notes, ...(result.notices ?? [])] };
    lines = countLines(result);
  } catch (error) {
    const reason = message(error);
    recorded = { at: at.toISOString(), first_at: first, verdict: "SKIP", lines: [reason] };
    lines = [`count: SKIP -- ${reason}`];
  }
  writeCount(layout.lightCount, recorded);
  for (const line of lines) log(line);
  return recorded;
}

type Admission = { release(): void; closed: Promise<void> };

/** Only this process writes maintenance progress, including the line's latest named blocker. */
export async function runCountMaintenance(file: string, now: () => Date, log: (line: string) => void,
  admit: (report: (line: string) => void) => Promise<Admission>, work: () => void | Promise<void>): Promise<void> {
  const prior = readReceipt<Maintenance>(file), at = now().toISOString();
  let state: Maintenance = { first: prior?.first ?? at, completed: prior?.completed ?? null,
    since: at, phase: "waiting", reason: "awaiting admission observation" };
  const save = (update: Partial<Maintenance>) => {
    state = { ...state, ...update };
    versionedRecord(file, 1, { version: 1, ...state });
  };
  save({});
  try {
    const job = await admit(line => {
      log(line);
      if (state.phase === "waiting" && /^memory: .* (?:waits|still waits after \d+ s) \(full-check\):/.test(line)) save({ reason: line });
    });
    try {
      const admitted = now();
      save({ phase: "running", since: admitted.toISOString(), waited_ms: +admitted - Date.parse(at), reason: "admitted at full-check rank" });
      await work();
    } finally { try { job.release(); } finally { await job.closed; } }
    const completed = now().toISOString();
    save({ phase: "finished", since: completed, completed, reason: "all maintenance owners completed" });
    log("maintenance: PASS");
  } catch (error) {
    save({ phase: "failed", since: now().toISOString(), reason: message(error) });
    log(`maintenance: INSTRUMENT -- ${message(error)}`);
    throw error;
  }
}
