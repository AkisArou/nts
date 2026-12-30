import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { CARGO_OWNER } from "../gate/cargo.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { linkTree } from "../inputs/linker.ts";
import { sameCountIdentity, type CountBackend, type CountIdentity, type CountObservation, type CountSnapshot } from "../records/native-counts.ts";
import { requireCountCheckout } from "./count-probe-launcher.ts";

type SnapshotRows = CountSnapshot["rows"];

/** Recount only cells the existing source rule would otherwise compare. */
export function recountRows(snapshots: ReadonlyMap<CountBackend, CountSnapshot>, identities: ReadonlyMap<string, CountIdentity>) {
  const rows = new Map<string, Map<CountBackend, SnapshotRows[number]["value"]>>();
  for (const [backend, snapshot] of snapshots) {
    for (const { path, value } of snapshot.rows) {
      const current = identities.get(path);
      if (!current || current.source !== value.source || sameCountIdentity(value, current)) continue;
      const row = rows.get(path) ?? new Map();
      row.set(backend, value);
      rows.set(path, row);
    }
  }
  return rows;
}

/** Replace a base cell only with a real observation under the new driver. */
export function refreshedBase(snapshot: CountSnapshot, identities: ReadonlyMap<string, CountIdentity>,
  measured: ReadonlyMap<string, CountObservation>, onMissing: (path: string, reason: string) => never): CountSnapshot {
  return { ...snapshot, rows: snapshot.rows.map(row => {
    const identity = identities.get(row.path);
    if (!identity || row.value.source !== identity.source || sameCountIdentity(row.value, identity)) return row;
    const count = measured.get(row.path);
    if (count?.kind !== "counted") {
      return onMissing(row.path, count && "reason" in count ? count.reason : count?.kind ?? "no result");
    }
    if (count.reps !== row.value.reps)
      return onMissing(row.path, `counted ${count.reps} repetitions, expected ${row.value.reps}`);
    return { path: row.path, value: { ...identity, commit: snapshot.metadata.revision, instructions: count.instructions, reps: count.reps } };
  }) };
}

/** The standalone nts pin cannot drive nts-bench, which embeds the compiler.
 * Stage the verified sources away from the candidate and build the verified
 * benchmark producer only if the accepted snapshot has no retained binary. */
export function prepareRecountBase(root: string, revision: string, scratch: string, pinned: string, env: NodeJS.ProcessEnv) {
  const checkout = join(scratch, "verified");
  const git = (cwd: string, args: string[]) => execFileSync("git", gitArguments(args), { cwd, env, encoding: "utf8" }).trim();
  const common = dirname(git(root, ["rev-parse", "--path-format=absolute", "--git-common-dir"]));
  git(root, ["clone", "--shared", "--no-checkout", "--quiet", common, checkout]);
  git(checkout, ["checkout", "--detach", "--quiet", revision]);
  linkTree(checkout, "gate", common, { env });
  requireCountCheckout(checkout, revision);
  if (existsSync(pinned)) return { root: checkout, bench: resolve(pinned) };
  const target = join(scratch, "verified-target");
  execFileSync(process.execPath, [CARGO_OWNER, "build", "--release", "--locked", "-p", "nts-bench"], {
    cwd: checkout, env: { ...env, CARGO_TARGET_DIR: target }, stdio: "inherit",
  });
  return { root: checkout, bench: join(target, "release", "nts-bench") };
}
