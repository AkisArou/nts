// The count driver's identity: what a native count is measured with, apart
// from the compiler and runtime it measures. Every native count row and every
// count acceptance (tooling/records/native-count-acceptances.json) names one.
// A change to it requires a recount of verified's comparable cells.
// An acceptance at the old identity can accept nothing
// after that, so the landing refuses a driver change that leaves one behind
// (checkCountAcceptanceDrivers, run by the benchmark-identities tree check).
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { relative } from "node:path";
import { fileURLToPath } from "node:url";
import { snapshotOf } from "../full-check/counts.ts";
import { Git, matchesLandedRevertSpan, recordedRevertSpan, revertTree } from "../full-check/git.ts";
import { layout } from "../full-check/layout.ts";
import { acceptedRevision, acceptedRevisionData, type AcceptedRevision } from "../gate/accepted-revision-data.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { dataDirectory, fileInput } from "../gate/reader-inputs/main.ts";
import { readLandedSpan } from "../landing/queue-receipts.ts";
import { readCountAcceptances, readSnapshots, staleDriverAcceptances, staleDriverProblem, strandedDriverNote, type CountAcceptance, type VerifiedDriver } from "../records/native-counts.ts";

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
// Only these exact adapter blobs preserve the native count driver's identity.
const COUNT_ADAPTER_COMPATIBILITY = [
  // The explicit driver path reaches the same instrument.
  ["tooling/bench/src/cli.rs", "706a2349e905ae27de40c9080e0de8bceae224bb", "8a5f493b4049cb7f2b1ca8977db21a1d4ac53c2f"],
  ["tooling/bench/src/main.rs", "002ca8071b594445098ab78dabd23ebd3395d4cb", "6558d278b8f71d58bab1f6b6ea9c094237937f51"],
  // #1492 bounds ScriptC counts and stages declarations for that build only.
  // The native lane filter skips that build and uses the executable manifest.
  ["tooling/bench/host-columns.ts", "25eda09968f4ca8d6edc2a9211c6cbea0fbdfcdb", "3ea2bb8ae889fadabb8dd5cf76e037d8017f49d8"],
  ["tooling/bench/src/capture.rs", "1a990832385860baf214702bd96f38680661180f", "8db29b0eb3b9e0db1373bd7b7f751b71c9420c91"],
  ["tooling/bench/src/main.rs", "53b81b24109b04c24a215d8d1b55d54c624532c1", "315d7729e89ff2b577082f0143e97754e978477b"],
  // #1478 names the new Options field, string_limit, at its language default
  // on top of #1492's blob; no counted code path changes. Mapped to the blob
  // the identity was measured with, since a listing line is replaced once.
  // #1623 replaces these exact-blob lists.
  ["tooling/bench/src/main.rs", "53b81b24109b04c24a215d8d1b55d54c624532c1", "9dc72836e4f09b1da704abd8dd18cf8c7be69c26"],
  // #1850 removes the resolved typed-array indexOf refusal from the CLBG diagnostic.
  ["tooling/bench/src/main.rs", "578361c4b7733bc3731d6f1877aa76fac983850b", "794cd42dc6c6ff85de8b45315618350651a6185c"],
  // #1889 shares the provider-flag helper and passes the same defines to the instrument.
  ["tooling/bench/src/main.rs", "578361c4b7733bc3731d6f1877aa76fac983850b", "641adaedf805d920c25583d524c0a1757ca0f978"],
  // #1928 links the closed-pair runtime for a program that has a closed-pair test. A program
  // without one builds from the same files; build.rs changes only a test's initializer.
  ["tooling/bench/src/main.rs", "578361c4b7733bc3731d6f1877aa76fac983850b", "b9b087506adf634cd72ce51780bcecf3e83a69f7"],
  ["tooling/bench/src/build.rs", "acc8a9d756c3a8f4e8ed1936410e6e2287835d62", "3c684d9633572e842c068ebb0f99b168d3832a15"],
  // #1969 records compile and link failures per column. Completed native
  // counts still build and measure with the same commands and work windows.
  ["tooling/bench/src/main.rs", "578361c4b7733bc3731d6f1877aa76fac983850b", "42e42b96c37fbab261a1f9c6656f56261caf15ac"],
  ["tooling/bench/src/build.rs", "acc8a9d756c3a8f4e8ed1936410e6e2287835d62", "89ce6c30b273c74365facd65b844cdefb565db41"],
  // #2001 changes only the refused-row unit test in main.rs.
  ["tooling/bench/src/main.rs", "578361c4b7733bc3731d6f1877aa76fac983850b", "7fd0e82537ebb55017e84366cb0d3e9d5d21fa70"],
  // #1986 selects the native runtime beside each emitted program. The existing
  // benchmark images match the base after stripping, and build.rs changes a test initializer.
  ["tooling/bench/src/main.rs", "578361c4b7733bc3731d6f1877aa76fac983850b", "3a2e2a7e8dd3a26c7cbf46feb33795231c81505b"],
  ["tooling/bench/src/build.rs", "acc8a9d756c3a8f4e8ed1936410e6e2287835d62", "e027a29376b8ad17e4c5ca7593ac302b95d8fe1d"],
  // #2003 links the table prototype runtime only where reached. Existing benchmark images match after stripping.
  ["tooling/bench/src/main.rs", "578361c4b7733bc3731d6f1877aa76fac983850b", "2a219325a5ecaedec5c2dc2817668f704d0632ad"],
  // #2043 passes the host CPU to LLVM emission and uses the same count instrument and work windows.
  ["tooling/bench/src/main.rs", "578361c4b7733bc3731d6f1877aa76fac983850b", "f9802f5b43a0229101ad0db2ab5b67d77f23d261"],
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
    ...COUNT_ADAPTER_COMPATIBILITY.map(([path, old, updated]) => [`100644 blob ${updated}\t${path}`, `100644 blob ${old}\t${path}`] as const)]);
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

/** A full-check culprit revert: the commit it reverts, and the run that found it. */
export interface CulpritRevert { culprit: string; run: string }

const git = (root: string, args: string[], input?: string) =>
  execFileSync("git", gitArguments(args), { cwd: root, encoding: "utf8", maxBuffer: 1 << 26, stdio: ["pipe", "pipe", "pipe"], ...(input === undefined ? {} : { input }) });

/**
 * Whether `head` is a full-check culprit revert of a commit on accepted
 * `main`. Its message is only a claim: the controller's Full-check-run and
 * Full-check-step trailers make one, and the commit counts only when its tree
 * is accepted main with the named inverse applied. A span also needs the
 * successful landing receipt that owns all its members.
 */
export function fullCheckCulpritRevert(root: string, head: string, main: string,
  landedSpan: (culprit: string) => readonly string[] | undefined = readLandedSpan): { revert: CulpritRevert } | { refused: string } | undefined {
  const message = git(root, ["log", "-1", "--format=%B", head]);
  const trailers = git(root, ["interpret-trailers", "--parse"], message);
  const runs = [...trailers.matchAll(/^Full-check-run: (.+)$/gm)], steps = [...trailers.matchAll(/^Full-check-step: (.+)$/gm)];
  if (!runs.length && !steps.length) return undefined;
  const claim = `${head.slice(0, 12)} claims to be a full-check culprit revert`;
  if (runs.length !== 1 || steps.length !== 1) return { refused: `${claim} without exactly one Full-check-run and one Full-check-step trailer` };
  const culprits = [...message.matchAll(/^This reverts commit ([0-9a-f]{40}|[0-9a-f]{64})\.$/gm)].map(match => match[1]!);
  const span = recordedRevertSpan(message);
  if (span ? culprits.join(" ") !== span.commits.join(" ") : culprits.length !== 1)
    return { refused: `${claim} but names ${culprits.length} reverted commits` };
  const culprit = culprits[0]!;
  const repo = new Git(root), claimed = `${claim} of ${culprit.slice(0, 12)}`;
  if (!repo.isAncestor(culprit, main)) return { refused: `${claimed}, which is not on accepted main ${main.slice(0, 12)}` };
  if (span && !matchesLandedRevertSpan(repo, main, span, landedSpan(culprit)))
    return { refused: `${claimed}, but its span does not match one landed receipt on accepted main ${main.slice(0, 12)}` };
  const parent = span?.parent ?? repo.firstParent(culprit);
  const reversed = parent && revertTree(repo, main, { parent, tip: span?.tip ?? culprit });
  if (!reversed || reversed.conflict) return { refused: `${claimed}, whose diff does not reverse cleanly on accepted main ${main.slice(0, 12)}` };
  if (repo.run(["rev-parse", `${head}^{tree}`]) !== reversed.tree)
    return { refused: `${claimed}, but its tree is not accepted main ${main.slice(0, 12)} with ${span ? "the landing span's" : "that commit's"} diff reversed` };
  return { revert: { culprit, run: runs[0]![1]!.trim() } };
}

/** What the landing's driver check found: failures, and stranded rows a culprit revert leaves to the full check. */
export interface CountAcceptanceDriverCheck { problems: string[]; stranded: string[] }

/**
 * The landing's question: does this change move the count driver's identity
 * away from accepted main's while an acceptance still names main's? Both
 * identities use this host's tools, so only a committed driver change can
 * fail it; equal listings decide without running a tool. What a row left
 * behind owes depends on the driver recorded in verified's base rows. A
 * verified full-check culprit revert cannot change what it
 * strands, so it passes and names each such row and its remedy instead.
 */
export function countAcceptanceDriverProblems({ candidate, accepted, verified, acceptances, tools, revert }: {
  candidate: string; accepted: string; verified: (host: HostTools) => VerifiedDriver;
  acceptances: readonly CountAcceptance[]; tools: () => HostTools; revert?: CulpritRevert;
}): CountAcceptanceDriverCheck {
  if (compatibleCountDriverTree(candidate) === compatibleCountDriverTree(accepted)) return { problems: [], stranded: [] };
  const host = tools(), before = driverIdentityOf(accepted, host), after = driverIdentityOf(candidate, host);
  const stale = staleDriverAcceptances(acceptances, before, after);
  if (!stale.length) return { problems: [], stranded: [] };
  const base = verified(host);
  return revert
    ? { problems: [], stranded: stale.map(entry => strandedDriverNote(entry, before, after, revert.culprit, base)) }
    : { problems: stale.map(entry => staleDriverProblem(entry, before, after, base)), stranded: [] };
}

/** The driver of the accepted base rows the full check compares with. */
function verifiedCountDriver(root: string, host: HostTools): VerifiedDriver {
  let revision: string | undefined;
  try {
    revision = git(root, ["rev-parse", "--verify", "refs/heads/verified^{commit}"]).trim();
    const { snapshots } = readSnapshots(snapshotOf(layout(), revision));
    const drivers = new Set<string>();
    for (const snapshot of snapshots.values()) {
      for (const row of snapshot.rows) drivers.add(row.value.driver);
    }
    if (drivers.size > 1) return { error: `verified ${revision}'s snapshot rows record multiple drivers: ${[...drivers].sort().join(", ")}` };
    const [driver] = drivers;
    return driver === undefined
      ? { revision, driver: countDriverIdentity(root, revision, host), fallback: true }
      : { revision, driver };
  } catch (error) {
    const what = revision === undefined ? "refs/heads/verified" : `verified ${revision}'s count base`;
    return { error: `${what} cannot be read: ${error instanceof Error ? error.message.split("\n")[0] : String(error)}` };
  }
}

/** The candidate checkout at `root` against accepted main. */
export function checkCountAcceptanceDrivers(root: string, env: NodeJS.ProcessEnv = process.env): CountAcceptanceDriverCheck {
  const failed = (problem: string) => ({ problems: [`count acceptances: ${problem}`], stranded: [] });
  const main = acceptedRevision(root);
  if ("error" in main) return failed(`accepted main is unavailable: ${main.error}`);
  const accepted = acceptedCountDriverListing(main);
  if (typeof accepted !== "string") return failed(`accepted main ${main.revision.slice(0, 12)}'s count driver cannot be listed: ${accepted.error}`);
  const head = git(root, ["rev-parse", "HEAD"]).trim(), candidate = countDriverListing(root, head);
  const tools = () => hostTools(env), acceptances = readCountAcceptances();
  if (compatibleCountDriverTree(candidate) === compatibleCountDriverTree(accepted)) return { problems: [], stranded: [] };
  const claim = fullCheckCulpritRevert(root, head, main.revision);
  const result = countAcceptanceDriverProblems({ candidate, accepted, verified: host => verifiedCountDriver(root, host), acceptances, tools,
    revert: claim && "revert" in claim ? claim.revert : undefined });
  if (claim && "refused" in claim && result.problems.length) result.problems.unshift(`count acceptances: ${claim.refused}; it is judged as an ordinary change`);
  return result;
}
