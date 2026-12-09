// The count driver's identity: what a native count is measured with, apart
// from the compiler and runtime it measures. Every native count row and every
// count acceptance (tooling/records/native-count-acceptances.json) names one.
// A change to it invalidates every row, which the full check then records
// fresh, never compares; an acceptance at the old identity can accept nothing
// after that, so the landing refuses a driver change that leaves one behind
// (checkCountAcceptanceDrivers, run by the benchmark-identities tree check).
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { relative } from "node:path";
import { fileURLToPath } from "node:url";
import { acceptedRevision, acceptedRevisionData, type AcceptedRevision } from "../gate/accepted-revision-data.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { dataDirectory, fileInput } from "../gate/reader-inputs/main.ts";
import { readCountAcceptances, staleDriverAcceptances, type CountAcceptance } from "../records/native-counts.ts";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));
const path = (url: URL) => relative(ROOT, fileURLToPath(url)).replace(/\/$/, "");
/**
 * The harness and its drivers, the comparator harness headers its drivers
 * include: with the host's clang and perf, a change to any of them changes the
 * identity. Listed in `git ls-tree` at the measured commit, so the order here
 * does not matter.
 */
export const COUNT_DRIVER_PATHS = [
  path(dataDirectory(new URL("./src/", import.meta.url))),
  path(fileInput(new URL("./Cargo.toml", import.meta.url))),
  path(fileInput(new URL("./count-driver.ts", import.meta.url))),
  path(fileInput(new URL("./host-columns.ts", import.meta.url))),
  path(dataDirectory(new URL("../../benchmarks/common/", import.meta.url))),
] as const;
/** The count driver's own entry: a probe counts with the controller's blob of it. */
export const COUNT_DRIVER_ENTRY = COUNT_DRIVER_PATHS[2];
// Accepted main's driver listing is read through its owner, never the candidate tree.
const ACCEPTED_TREE = acceptedRevisionData(new URL("../..", import.meta.url));

// #1313 adds replay of the exact warmup and final brackets already recorded
// by calibration. This equivalence applies only to these two exact blobs.
export const COUNT_DRIVER_REPLAY_COMPATIBILITY: Readonly<{ previous: string; replay: string }> = {
  previous: "281c2aa18f7fb56121f956324ca4529c6849d7d5",
  replay: "0cf1a0487ce48b7899f5a59b320be71601321bf2",
};
// Adding the explicit driver path changes how the same instrument is reached.
// Only these exact adapter blobs preserve that part of the driver identity.
const COUNT_ADAPTER_TRANSPORT = [
  ["tooling/bench/src/cli.rs", "706a2349e905ae27de40c9080e0de8bceae224bb", "8a5f493b4049cb7f2b1ca8977db21a1d4ac53c2f"],
  ["tooling/bench/src/main.rs", "002ca8071b594445098ab78dabd23ebd3395d4cb", "6558d278b8f71d58bab1f6b6ea9c094237937f51"],
] as const;

export interface HostTools { clang: string; perf: string }

/** The host tools' identity: the first line each prints for its version. */
export function hostTools(env: NodeJS.ProcessEnv = process.env): HostTools {
  const first = (command: string) => execFileSync(command, ["--version"], { env, encoding: "utf8" }).split("\n")[0]!.trim();
  return { clang: first("clang"), perf: first("perf") };
}

/** The driver paths' committed entries at `commit`, as `git ls-tree -r --full-tree` lists them. */
export function countDriverListing(root: string, commit: string): string {
  return execFileSync("git", gitArguments(["ls-tree", "-r", "--full-tree", commit, "--", ...COUNT_DRIVER_PATHS]), { cwd: root, encoding: "utf8", maxBuffer: 1 << 26 });
}

/** Accepted main's driver listing, the same bytes countDriverListing gives at its revision. */
export function acceptedCountDriverListing(main: AcceptedRevision): string | { error: string } {
  return main.listing(ACCEPTED_TREE, COUNT_DRIVER_PATHS);
}

const countDriverEntry = (blob: string) => `100644 blob ${blob}\t${COUNT_DRIVER_ENTRY}`;

export function compatibleCountDriverTree(tree: string): string {
  const { previous, replay } = COUNT_DRIVER_REPLAY_COMPATIBILITY;
  const replacements = new Map([[countDriverEntry(replay), countDriverEntry(previous)],
    ...COUNT_ADAPTER_TRANSPORT.map(([path, old, updated]) => [`100644 blob ${updated}\t${path}`, `100644 blob ${old}\t${path}`] as const)]);
  return tree.split("\n").map(line => replacements.get(line) ?? line).join("\n");
}

/** The identity of a driver listing under `tools`; a probe substitutes the controller's driver blob. */
export function driverIdentityOf(listing: string, tools: HostTools, controllerBlob?: string): string {
  const entries = listing.split("\n");
  const driver = entries.findIndex(entry => entry.endsWith("\t" + COUNT_DRIVER_ENTRY));
  assert.ok(driver >= 0, "no count driver in the listing");
  if (controllerBlob !== undefined) entries[driver] = countDriverEntry(controllerBlob);
  return createHash("sha256").update(JSON.stringify({ version: 1, tree: compatibleCountDriverTree(entries.join("\n")), tools })).digest("hex");
}

/** The count driver's identity at `commit`: its committed inputs, and the host tools it counts with. */
export function countDriverIdentity(root: string, commit: string, tools: HostTools, controllerBlob?: string): string {
  const listing = countDriverListing(root, commit);
  assert.ok(listing.split("\n").some(entry => entry.endsWith("\t" + COUNT_DRIVER_ENTRY)), `no count driver at ${commit}`);
  return driverIdentityOf(listing, tools, controllerBlob);
}

/**
 * The landing's question: does this change move the count driver's identity
 * away from accepted main's while an acceptance still names main's? Both
 * identities use this host's tools, so only a committed driver change can
 * fail it; equal listings decide without running a tool.
 */
export function countAcceptanceDriverProblems({ candidate, accepted, acceptances, tools }: {
  candidate: string; accepted: string; acceptances: readonly CountAcceptance[]; tools: () => HostTools;
}): string[] {
  if (compatibleCountDriverTree(candidate) === compatibleCountDriverTree(accepted)) return [];
  const host = tools();
  return staleDriverAcceptances(acceptances, driverIdentityOf(accepted, host), driverIdentityOf(candidate, host));
}

/** The candidate checkout at `root` against accepted main. */
export function checkCountAcceptanceDrivers(root: string, env: NodeJS.ProcessEnv = process.env): string[] {
  const main = acceptedRevision(root);
  if ("error" in main) return [`count acceptances: accepted main is unavailable: ${main.error}`];
  const accepted = acceptedCountDriverListing(main);
  if (typeof accepted !== "string") return [`count acceptances: accepted main ${main.revision.slice(0, 12)}'s count driver cannot be listed: ${accepted.error}`];
  const head = execFileSync("git", gitArguments(["rev-parse", "HEAD"]), { cwd: root, encoding: "utf8" }).trim();
  return countAcceptanceDriverProblems({ candidate: countDriverListing(root, head), accepted, acceptances: readCountAcceptances(), tools: () => hostTools(env) });
}
