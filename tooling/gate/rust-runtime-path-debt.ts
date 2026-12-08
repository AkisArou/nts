import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { acceptedRevision, acceptedRevisionData } from "./accepted-revision-data.ts";
import { durableRecord } from "./durable-record.ts";
import { gitArguments } from "./git-arguments/main.ts";
import { infrastructureProbe } from "./infrastructure-probe.ts";
import { fileInput } from "./reader-inputs/main.ts";
import { rustBuildModules } from "./rust-modules.ts";
import { inspectRustRepoInputs, repoInputPaths, type RawInputSite } from "./rust-repo-inputs.ts";
import { parseRustRuntimeManifest } from "./rust-runtime-declarations.ts";
import { assertStateVersion } from "./state-version.ts";

const debtFile = fileInput(new URL("./rust-runtime-path-debt.json", import.meta.url));
const acceptedDebt = acceptedRevisionData(new URL("./rust-runtime-path-debt.json", import.meta.url));
const acceptedDeclarations = acceptedRevisionData(new URL("./rust-runtime-inputs.json", import.meta.url));
const acceptedTree = acceptedRevisionData(new URL("../..", import.meta.url));
type DebtRow = Pick<RawInputSite, "file" | "kind" | "expression"> & { count: number };
type Debt = { version: 1; sites: DebtRow[] };
export const DEBT_PATH = "tooling/gate/rust-runtime-path-debt.json";

const key = ({ file, kind, expression }: Omit<DebtRow, "count">) => JSON.stringify([file, kind, expression]);
const missingBlob = (error: string) => /does not exist in|exists on disk, but not in/.test(error);

function parseDebt(text: string): Debt {
  const value: unknown = JSON.parse(text);
  assertStateVersion(value, 1, DEBT_PATH);
  const debt = value as Debt;
  const keys = new Set<string>();
  if (!Array.isArray(debt.sites)) throw Error(`Invalid inventory in ${DEBT_PATH}`);
  for (const row of debt.sites) {
    if (!row || typeof row.file !== "string" || !row.file.endsWith(".rs")
      || !["manifest-directory", "repository-path"].includes(row.kind)
      || typeof row.expression !== "string" || !row.expression
      || !Number.isSafeInteger(row.count) || row.count < 1 || keys.has(key(row)))
      throw Error(`Invalid site in ${DEBT_PATH}: ${JSON.stringify(row)}`);
    keys.add(key(row));
  }
  return debt;
}

function counts(sites: readonly RawInputSite[]): Debt {
  const rows = new Map<string, DebtRow>();
  for (const { file, kind, expression } of sites) {
    const identity = { file, kind, expression }, id = key(identity);
    const existing = rows.get(id);
    if (existing) existing.count++;
    else rows.set(id, { ...identity, count: 1 });
  }
  return { version: 1, sites: [...rows.values()].sort((a, b) => key(a).localeCompare(key(b), "en")) };
}

/** Match both inventories: candidate rows cannot grow, and must match live debt. */
export function rustRuntimeDebtProblems(sites: readonly RawInputSite[], candidate: Debt, accepted: Debt): string[] {
  const previous = new Map(accepted.sites.map(row => [key(row), row.count]));
  const unmatched = new Map(candidate.sites.map(row => [key(row), row.count]));
  const seen = new Map<string, number>();
  const problems: string[] = [];
  for (const site of sites) {
    const id = key(site), count = (seen.get(id) ?? 0) + 1;
    seen.set(id, count);
    if (count > Math.min(previous.get(id) ?? 0, unmatched.get(id) ?? 0)) {
      problems.push(`${site.file}:${site.line}: use repo_input for ${site.kind}: ${site.expression}`);
    }
  }
  for (const row of candidate.sites) {
    const id = key(row);
    if (row.count > (previous.get(id) ?? 0) && row.count > (seen.get(id) ?? 0))
      problems.push(`${row.file}: unauthorized Rust repository path debt row: ${row.expression}`);
    else if (row.count > (seen.get(id) ?? 0))
      problems.push(`${row.file}: retired Rust repository path debt; run rust-runtime-structure.ts --record: ${row.expression}`);
  }
  return problems;
}

/** The initial checkout has no accepted inventory. Derive its ceiling from
 * the same sources on accepted main before creating or trusting a debt row. */
function acceptedInventory(root: string, sites: readonly RawInputSite[], packages: ReadonlyMap<string, ReadonlySet<string>>): Debt {
  const main = acceptedRevision(root);
  if ("error" in main) throw Error(`Rust runtime path debt: ${main.error}`);
  const content = main.show(acceptedDebt);
  if (typeof content === "string") return parseDebt(content);
  if (!missingBlob(content.error)) throw Error(`Rust runtime path debt: ${content.error}`);
  const tree = infrastructureProbe({purpose:"Accepted Rust repository paths",command:"git",cwd:root,maxBuffer:64<<20,
    args:gitArguments(["ls-tree","-r","--name-only","-z",main.revision])}).stdout;
  const files = new Set(tree.split("\0").filter(Boolean));
  const tracked = repoInputPaths(files);
  const declarations = main.show(acceptedDeclarations);
  if (typeof declarations !== "string") throw Error(`Accepted Rust runtime declarations: ${declarations.error}`);
  const read = new Map<string, Buffer>();
  const modules = {
    isFile: (file: string) => files.has(file),
    read(file: string) {
      const cached = read.get(file);
      if (cached) return cached;
      const accepted = main.within(acceptedTree, file);
      if (typeof accepted !== "string") throw Error(`Rust runtime path debt for ${file}: ${accepted.error}`);
      const bytes = Buffer.from(accepted);
      read.set(file, bytes);
      return bytes;
    },
  };
  // The initializer can grandfather only test mounts already on accepted main.
  const testMountedFiles = new Set<string>();
  for (const {target} of parseRustRuntimeManifest(JSON.parse(declarations)).targets) {
    const build = rustBuildModules(root, target.source, () => true, modules);
    for (const file of build.testMountedFiles) testMountedFiles.add(file);
  }
  const observed: RawInputSite[] = [];
  for (const file of new Set(sites.map(site => site.file))) {
    if (!files.has(file)) continue;
    const accepted = modules.read(file).toString("utf8");
    observed.push(...inspectRustRepoInputs(file, accepted, {tracked,packages:packages.get(file)!,testMount:testMountedFiles.has(file)}).raw);
  }
  return counts(observed);
}

export function checkRustRuntimePathDebt(root: string, sites: readonly RawInputSite[], packages: ReadonlyMap<string, ReadonlySet<string>>, record: boolean): void {
  const path = fileURLToPath(debtFile);
  let retained: Debt | undefined;
  try { retained = parseDebt(readFileSync(path, "utf8")); }
  catch (error) {
    if (!record || (error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  const accepted = acceptedInventory(root, sites, packages);
  const observed = counts(sites);
  const candidate = record ? observed : retained!;
  const ceiling = record && retained ? retained : accepted;
  const problems = rustRuntimeDebtProblems(sites, candidate, accepted);
  if (record && ceiling !== accepted) problems.push(...rustRuntimeDebtProblems(sites, candidate, ceiling));
  if (problems.length) throw Error([...new Set(problems)].join("\n"));
  if (record) durableRecord(path, candidate);
  console.log(`Rust runtime paths: ${sites.length} legacy sites in ${candidate.sites.length} inventory rows`);
}
