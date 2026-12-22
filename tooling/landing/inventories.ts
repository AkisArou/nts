import { lstatSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { Git as FullCheckGit, matchesLandedRevertSpan, recordedRevertSpan, type RevertRange } from "../full-check/git.ts";
import { checkedInventoryOutput, inventoryDigest, type InventoryPolicy } from "../gate/landing-inventory-output.ts";
import { TYPE_PROJECTS, typeProjectName } from "../gate/tooling-type-projects.ts";
import { parseDiagnosticRecord, serializeDiagnosticRecord } from "../gate/tooling-type-records.ts";
import { checkTypeInventory, checkTypeProjects } from "../gate/tooling-type-checker.ts";
import { changedPaths, committedInventory, commitMessage, commitParents, fullCheckOwns, INVENTORY_PATHS, inventoryCommit,
  isAncestor, revParse, type Git } from "./git.ts";
import type { Entry } from "./queue.ts";
import type { Ran } from "./run.ts";

export const inventoryPolicyPath = (run: string): string => join(run, "inventory-policy.json");
const checkedTipLine = "Landing-inventories-for: ";
const typesPath = INVENTORY_PATHS["tooling-types"];
const typesAt = (git: Git, commit: string) => committedInventory(git, commit, typesPath);
function typesRecord(text: string) { return parseDiagnosticRecord(JSON.parse(text)); }

/** Restore only allowances that fell across the whole inverse. */
function revertAllowances(baseline: string, before: string, after: string): string {
  const currentTypes = typesRecord(baseline), afterTypes = typesRecord(after);
  for (const [name, prior] of Object.entries(typesRecord(before).projects)) {
    const current = currentTypes.projects[name], lowered = afterTypes.projects[name];
    if (!current || !lowered) continue;
    for (const [file, count] of Object.entries(prior.counts)) {
      const restored = count - (lowered.counts[file] ?? 0), accepted = current.counts[file] ?? 0;
      if (restored <= 0 || count <= accepted) continue;
      current.counts[file] = Math.min(count, accepted + restored);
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

/** Use the installed checker's registry for both historical roots.
 * The project paths in that registry resolve inside the supplied root. */
export function observeToolingTypes(root: string): string {
  const definitions = TYPE_PROJECTS.filter(project => lstatSync(join(root, typeProjectName(project)), { throwIfNoEntry: false }) !== undefined);
  const observation = checkTypeInventory(checkTypeProjects(root, definitions), { version: 2, projects: {} }, [], true);
  if (observation.body === undefined) throw Error(observation.problems.join("\n"));
  return observation.body;
}

export function ownedCulprit(git: Git, base: string, entry: Entry): string | undefined {
  if (entry.by !== "full-check" || !entry.first) return undefined;
  const culprit = /^This reverts commit ([a-f0-9]{40,64})\.$/m.exec(commitMessage(git, entry.sha))?.[1];
  return culprit && fullCheckOwns(git, "reverts", culprit, entry.sha) && isAncestor(git, culprit, base) ? culprit : undefined;
}

export async function prepareInventoryPolicy(git: Git, base: string, entry: Entry,
  observe: (parent: string, tip: string) => Promise<{ before: string; after: string }>,
  landedSpan?: (culprit: string) => readonly string[] | undefined): Promise<InventoryPolicy> {
  const policy = landingInventoryPolicy(git, base, entry);
  const culprit = ownedCulprit(git, base, entry);
  if (!culprit) return policy;
  const parent = revParse(git, culprit + "^");
  const span = recordedRevertSpan(commitMessage(git, entry.sha));
  const tip = span && matchesLandedRevertSpan(new FullCheckGit(git.root, git.env), base, span, landedSpan?.(culprit)) ? span.tip : culprit;
  const { before, after } = await observe(parent, tip);
  policy.baseline["tooling-types"] = revertAllowances(policy.baseline["tooling-types"]!, before, after);
  return policy;
}

export type InventoryPublication = { candidate: string; tip: string; digest: string; censusRevert?: string; censusRevertRange?: RevertRange };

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
