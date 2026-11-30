import { readFileSync } from "node:fs";
import { join } from "node:path";
import { checkedInventoryOutput, inventoryDigest, type InventoryPolicy } from "../gate/landing-inventory-output.ts";
import { parseDiagnosticRecord, serializeDiagnosticRecord } from "../gate/tooling-type-records.ts";
import { changedPaths, committedInventory, commitMessage, commitParents, fullCheckOwns, hasInventoryWriters, INVENTORY_PATHS, inventoryCommit,
  isAncestor, revParse, type Git } from "./git.ts";
import type { Entry } from "./queue.ts";
import type { Ran } from "./run.ts";

export const inventoryPolicyPath = (run: string): string => join(run, "inventory-policy.json");
const checkedTipLine = "Landing-inventories-for: ";
const typesPath = INVENTORY_PATHS["tooling-types"];
const typesAt = (git: Git, commit: string) => committedInventory(git, commit, typesPath);
function typesRecord(text: string) { return parseDiagnosticRecord(JSON.parse(text)); }

/** Restore only allowances that fell between the culprit and its own parent. */
function revertAllowances(baseline: string, before: string, after: string): string {
  const currentTypes = typesRecord(baseline), afterTypes = typesRecord(after);
  for (const [name, prior] of Object.entries(typesRecord(before).projects)) {
    const current = currentTypes.projects[name], lowered = afterTypes.projects[name];
    if (!current || !lowered) continue;
    for (const [file, count] of Object.entries(prior.counts)) {
      if (count <= (lowered.counts[file] ?? 0) || count <= (current.counts[file] ?? 0)) continue;
      current.counts[file] = count;
      if (!current.modules.includes(file)) current.modules.push(file);
    }
  }
  return serializeDiagnosticRecord(currentTypes);
}

export function landingInventoryPolicy(git: Git, base: string, entry?: Entry): InventoryPolicy {
  const baseline = typesAt(git, base);
  let pendingTypes: string[] = [];
  if (entry?.by === "full-check") {
    const message = commitMessage(git, entry.sha);
    const measured = /^Records-measured-at: ([a-f0-9]{40,64})$/m.exec(message)?.[1];
    if (measured && fullCheckOwns(git, "records", measured, entry.sha) &&
        changedPaths(git, revParse(git, entry.sha + "^"), entry.sha).includes(typesPath)) {
      const current = typesRecord(baseline);
      pendingTypes = Object.keys(typesRecord(typesAt(git, entry.sha)).projects).filter(name => !Object.hasOwn(current.projects, name));
    }
  }
  return { baseline: { "tooling-types": baseline }, pendingTypes, emit: entry !== undefined };
}

export function observationInventoryPolicy(git: Git, revision: string): InventoryPolicy {
  return { baseline: { "tooling-types": typesAt(git, revision) }, emit: true, observe: true };
}

export function ownedCulprit(git: Git, base: string, entry: Entry): string | undefined {
  if (entry.by !== "full-check" || !entry.first) return undefined;
  const culprit = /^This reverts commit ([a-f0-9]{40,64})\.$/m.exec(commitMessage(git, entry.sha))?.[1];
  return culprit && fullCheckOwns(git, "reverts", culprit, entry.sha) && isAncestor(git, culprit, base) ? culprit : undefined;
}

export async function prepareInventoryPolicy(git: Git, base: string, entry: Entry, observe: (revision: string) => Promise<string>): Promise<InventoryPolicy> {
  const policy = landingInventoryPolicy(git, base, entry);
  const culprit = ownedCulprit(git, base, entry);
  if (!culprit) return policy;
  const parent = revParse(git, culprit + "^");
  const unavailable = [parent, culprit].find(revision => !hasInventoryWriters(git, revision));
  if (unavailable) return { ...policy, unavailableRevert: `${unavailable.slice(0,12)} predates the inventory writers and grants no diagnostic allowance` };
  const before = await observe(parent);
  const after = await observe(culprit);
  policy.baseline["tooling-types"] = revertAllowances(policy.baseline["tooling-types"]!, before, after);
  return policy;
}

export type InventoryPublication = { candidate: string; tip: string; digest: string; censusRevert?: string };

/** Also used on restart before a previously advanced tip is pushed. */
export function assertInventoryPublication(git: Git, { candidate, tip, digest }: InventoryPublication): void {
  if (tip !== candidate && (commitParents(git, tip).join(" ") !== candidate ||
    !commitMessage(git, tip).split("\n").includes(checkedTipLine + candidate) ||
    changedPaths(git, candidate, tip).some(path => path !== typesPath)))
    throw Error("published tree differs from the checked candidate outside its tooling diagnostic inventory");
  if (inventoryDigest(typesAt(git, tip)) !== digest)
    throw Error(`${typesPath}: committed bytes differ from the validated inventory SHA-256`);
}

export function observedTypes(ran: Ran) {
  const row = ran.steps.find(row => row.name === "tooling-types");
  if (row?.verdict !== "PASS") throw Error("tooling-types: no passing inventory writer");
  return checkedInventoryOutput(row.attempt && row.attempt > 1 ? join(ran.run, `attempt-${row.attempt}`) : ran.run, "tooling-types");
}

export function publishInventories(git: Git, candidate: string, ran: Ran, recordsMessage?: string): InventoryPublication {
  const types = observedTypes(ran);
  const tip = inventoryCommit(git, candidate, {
    [typesPath]: types.body,
  }, `${recordsMessage?.trimEnd() ?? "Regenerate landing inventories"}\n\n${checkedTipLine}${candidate}\nLanding-run: ${ran.run}\n`);
  const publication = { candidate, tip, digest: types.digest };
  assertInventoryPublication(git, publication);
  return publication;
}

/** A rollout revert checks the already accepted bytes with the older checker. */
export function keepCheckedDiagnostics(git: Git, tip: string, base: string): InventoryPublication {
  const body = typesAt(git, tip);
  if (body !== typesAt(git, base)) throw Error("the older checker must use the accepted diagnostic inventory");
  return { candidate: tip, tip, digest: inventoryDigest(body) };
}

export function rerunInventoryPolicy(run: string): InventoryPolicy | undefined {
  try { return { ...JSON.parse(readFileSync(inventoryPolicyPath(run), "utf8")) as InventoryPolicy, emit: false }; }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    return undefined;
  }
}
