import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { assertStateVersion, FutureStateVersionError } from "../gate/state-version.ts";
import { LANDING_HOME } from "./layout.ts";
import type { Result } from "./queue.ts";

export function readQueueJson<T>(path: string): T | null {
  try {
    const value: unknown = JSON.parse(readFileSync(path, "utf8"));
    assertStateVersion(value, 1, path);
    return value as T;
  } catch (error) {
    if (error instanceof FutureStateVersionError) throw error;
    return null;
  }
}

export function queueJsonFiles(dir: string): string[] {
  try { return readdirSync(dir).filter(name => name.endsWith(".json")).sort(); }
  catch { return []; }
}

/** A suffix owned by one completed landing, read without opening a queue transaction. */
export function readLandedSpan(culprit: string, home = LANDING_HOME): string[] | undefined {
  const dir = join(home, "results");
  const landed: { tip?: string; commits: string[] }[] = [];
  try {
    for (const name of queueJsonFiles(dir)) {
      const result = readQueueJson<Result>(join(dir, name));
      if (!result) return;
      if (result.state === "landed" && Array.isArray(result.commits)) landed.push({ tip: result.tip, commits: result.commits });
    }
  } catch { return; }
  const owners = landed.filter(result => result.commits.includes(culprit));
  if (owners.length !== 1) return;
  const owner = owners[0]!;
  if (owner.commits.at(-1) !== owner.tip) return;
  const span = owner.commits.slice(owner.commits.indexOf(culprit));
  if (span.length < 2 || new Set(span).size !== span.length ||
      span.some(commit => typeof commit !== "string" || !/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(commit) ||
        landed.some(result => result !== owner && result.commits.includes(commit)))) return;
  return span;
}
