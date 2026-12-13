// The line's wake of the landing service for a protection no landing holds.
//
// The landing's kernel protection (rank-slices.ts) has one writer, the landing
// service, which raises it while a landing is checking and releases it at its
// drain's idle point. Tooling from before 2026-12-03 raised it from admission
// instead, and still does whenever a historical commit's tools run on this
// machine (on 2026-12-13 a historical benchmark count raised 15.6 GiB with no
// landing running). Nothing released such a raise until the next landing.
//
// The machine's line reads the protection at every decision
// (live-admission.ts). On reading it raised, it calls `releaseWaker`'s wake:
// with a landing checking, the protection is the landing's own and is left
// alone; with none, the wake asks the service to run (`check.ts wake-release`,
// queue.ts's `Queue.wakeToRelease`), whose drain lands what is queued or
// releases at its idle point. The wake writes no slice. This module stays
// small: every admission imports it, and the service's launcher runs in the
// child it starts.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { assertStateVersion } from "../gate/state-version.ts";
import { LANDING_HOME } from "./layout.ts";

/**
 * The last wake of the service to release a protection no landing holds
 * (`Queue.wakeToRelease`): when, by which process for what, and what the
 * launch answered. `admit.ts --status` shows it.
 */
export type ReleaseWake = { version: 1; at: string; by: { pid: number; what: string }; outcome: string };

/** The file `Queue.wakeToRelease` records its last wake in, under the landing's home. */
export const RELEASE_WAKE_FILE = "release-wake.json";

/** The last wake recorded in `home`, or null when none was. */
export function lastReleaseWake(home = LANDING_HOME): ReleaseWake | null {
  const path = join(home, RELEASE_WAKE_FILE);
  let value: unknown;
  try { value = JSON.parse(readFileSync(path, "utf8")); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT" || error instanceof SyntaxError) return null;
    throw error;
  }
  assertStateVersion(value, 1, path);
  return value as ReleaseWake;
}

/** How often one process wakes the service for the same stale protection. */
export const RELEASE_WAKE_EVERY_MS = 60_000;

/**
 * Starts `check.ts wake-release` from the shared checkout, which runs main's
 * code as the service does, detached: the waiting job does not wait on the
 * user manager.
 */
function wakeService(what: string): void {
  const here = dirname(fileURLToPath(import.meta.url));
  const common = spawnSync("git", gitArguments(["rev-parse", "--path-format=absolute", "--git-common-dir"]), { cwd: here, encoding: "utf8" });
  if (common.status !== 0) throw new Error(`the shared checkout is unknown: ${common.stderr.trim() || `git exit ${common.status}`}`);
  const root = dirname(common.stdout.trim());
  const child = spawn(process.execPath, [join(root, "tooling/landing/check.ts"), "wake-release", "--pid", String(process.pid), "--what", what],
    { cwd: root, detached: true, stdio: "ignore" });
  child.once("error", () => { /* the next wake, a minute later, tries again */ });
  child.unref();
}

/**
 * What the machine's line calls on reading the landing's slice protected:
 * `what` is the waiting job, `now` its monotonic clock in ms. It wakes the
 * service when no landing is checking in `home`, at most once every `everyMs`
 * from this process; the service's launch lock collapses concurrent wakes
 * from many processes into one start.
 */
export function releaseWaker(home = LANDING_HOME, everyMs = RELEASE_WAKE_EVERY_MS,
  wake: (what: string) => void = wakeService): (what: string, now: number) => void {
  let last: number | undefined;
  return (what, now) => {
    if (last !== undefined && now - last < everyMs) return;
    if (existsSync(join(home, "checking.json"))) return;
    last = now;
    wake(what);
  };
}
