// The line's wake of the landing service for a protection no landing holds.
//
// The landing's kernel protection (rank-slices.ts) has one writer, the landing
// service, which raises it while a landing is checking and releases it at its
// drain's idle point. Tooling from before 2026-12-03 raised it from admission
// instead, and still does whenever a historical commit's tools run on this
// machine (on 2026-12-13 a historical benchmark count raised 15.6 GiB with no
// landing running). Nothing released such a raise until the next landing.
//
// The machine's line calls `releaseWaker`'s check at its decisions
// (live-admission.ts), at most once a minute from one process. With a landing
// checking, the protection is the landing's own and is left alone; with none,
// the check reads every layer of the protection (landing-protection.ts) and,
// finding one raised, asks the service to run (`check.ts wake-release`,
// queue.ts's `Queue.wakeToRelease`), whose drain lands what is queued or
// releases at its idle point. The wake writes no slice. This module stays
// small: every admission imports it, and the service's launcher runs in the
// child it starts.
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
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

/** The shared checkout this module's repository belongs to: the service runs main's code from it. */
export function sharedRoot(): string {
  const here = dirname(fileURLToPath(import.meta.url));
  const common = spawnSync("git", gitArguments(["rev-parse", "--path-format=absolute", "--git-common-dir"]), { cwd: here, encoding: "utf8" });
  if (common.status !== 0) throw new Error(`the shared checkout is unknown: ${common.stderr.trim() || `git exit ${common.status}`}`);
  return dirname(common.stdout.trim());
}

/**
 * Starts `check.ts wake-release` from `root` (the shared checkout), detached:
 * the waiting job does not wait on the user manager. The job's name is the
 * value of `--what`, whatever it looks like (check-arguments.ts).
 */
export function wakeService(what: string, root = sharedRoot(), env: NodeJS.ProcessEnv = process.env): ChildProcess {
  const child = spawn(process.execPath, [join(root, "tooling/landing/check.ts"), "wake-release", "--pid", String(process.pid), "--what", what],
    { cwd: root, env, detached: true, stdio: "ignore" });
  child.once("error", () => { /* the next check, a minute later, tries again */ });
  child.unref();
  return child;
}

/**
 * What the machine's line calls at a decision: `what` is the waiting job,
 * `now` its monotonic clock in ms, `raised` whether any layer of the landing's
 * protection is raised (landing-protection.ts). At most once every `everyMs`
 * from this process, and only while no landing is checking in `home`, it reads
 * `raised` and, true, wakes the service. The service's launch lock collapses
 * concurrent wakes from many processes into one start.
 */
export function releaseWaker(home = LANDING_HOME, everyMs = RELEASE_WAKE_EVERY_MS,
  wake: (what: string) => void = what => { wakeService(what); }): (what: string, now: number, raised: () => boolean) => void {
  let last: number | undefined;
  return (what, now, raised) => {
    if (last !== undefined && now - last < everyMs) return;
    last = now;
    if (existsSync(join(home, "checking.json"))) return;
    if (raised()) wake(what);
  };
}
