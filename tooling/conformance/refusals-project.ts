import {dataDirectory} from "../gate/reader-inputs/main.ts";
import {gitArguments} from "../gate/git-arguments/main.ts";
// A refusal fixture as a project `nts` can compile without writing the tree
// under check: the one definition of how `tests/refusals/<name>` is opened.
//
// **Compiling a fixture where it stands writes into the tree.** A build that
// uses a `c:` or `gi:` platform links that platform's type packages into its
// project's `node_modules` for an editor to see (`nts_surfaces::link`), so
// the GTK fixtures gained `node_modules/@nts/*` and a publication lock inside
// the checked tree while concurrent steps read it (#1183). The compiler is
// right to link; a harness compiling the tree under check in place is not.
//
// So a run makes one mirror of the repository (`refusalTree`), and each
// fixture is a copy of its own files at its own place in it
// (`refusalProject`). A fixture's tsconfig is not rewritten: its relative
// `extends` and `include` (`../../../runtime/gtk/tsconfig.json`,
// `../tsconfig.base.json`) resolve through the mirror's links to the tree's
// files exactly as they do in place, the compiler's upward search for
// `node_modules` finds the tree's, and what the compiler writes beside the
// project lands in the copy. Shared by `blockers-check.mjs` and
// `integrity.ts`, the two gate steps that compile every fixture.

import { spawnSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, symlinkSync } from "node:fs";
import { dirname, join, posix } from "node:path";
import { fileURLToPath } from "node:url";

export const REFUSALS = fileURLToPath(dataDirectory(new URL("../../tests/refusals/", import.meta.url)));

/**
 * The root entries the mirror links: what the fixtures' configs reach
 * (`runtime/`, the two shared configs) and what resolution searches upward
 * for (`node_modules`, `package.json`). Named rather than listed, so the
 * mirror reads nothing of the root; a fixture whose config reaches any
 * other path outside `tests/refusals` is refused by name
 * (`escapingPaths`), never compiled against a mirror missing it. A name the
 * tree lacks is a dangling link, as absent as in the tree.
 */
export const MIRRORED_ROOT = Object.freeze(["node_modules", "package.json", "runtime", "tsconfig.base.json", "tsconfig.fixtures.json"]);

/** Where the mirror keeps the fixtures: `tests/refusals` under its root. */
export const mirroredFixtures = (tree: string) => join(tree, "tests", "refusals");

/**
 * The mirror's root, made once per run at `scratch` (which must not exist
 * yet): `MIRRORED_ROOT` and every non-directory entry of `tests/refusals`
 * (its shared configs) are links to the tree's own. No fixture is there
 * until `refusalProject` copies it.
 */
export function refusalTree(scratch: string, refusals = REFUSALS): string {
  mkdirSync(scratch, { recursive: false });
  const root = join(refusals, "../..");
  for (const name of MIRRORED_ROOT) symlinkSync(join(root, name), join(scratch, name));
  const fixtures = mirroredFixtures(scratch);
  mkdirSync(fixtures, { recursive: true });
  for (const entry of readdirSync(refusals, { withFileTypes: true })) {
    if (!entry.isDirectory()) symlinkSync(join(refusals, entry.name), join(fixtures, entry.name));
  }
  return scratch;
}

/**
 * The paths a fixture's own config names outside the fixture that the
 * mirror does not carry, as repository-relative paths. Its `extends`,
 * `include`, `exclude`, `files` and path options are relative to the
 * fixture's directory; `${configDir}` is the copy itself. The configs it
 * extends are the tree's own, reached through the mirror's links, and keep
 * their own relative paths.
 */
export function escapingPaths(name: string, config: unknown, carried: ReadonlySet<string>): string[] {
  const at = posix.join("tests/refusals", name);
  const options = (config as { compilerOptions?: Record<string, unknown> })?.compilerOptions ?? {};
  const named = [
    ...[(config as { extends?: unknown })?.extends].flat().filter((path): path is string => typeof path === "string" && path.startsWith(".")),
    ...(["include", "exclude", "files"] as const).flatMap((key) => (config as Record<string, unknown>)?.[key] ?? []),
    ...(["rootDir", "baseUrl", "typeRoots", "rootDirs"] as const).flatMap((key) => options[key] ?? []),
    ...Object.values((options.paths as Record<string, string[]> | undefined) ?? {}).flat(),
  ];
  const escaping: string[] = [];
  for (const path of named) {
    if (typeof path !== "string") throw new Error(`refusal fixture ${name}: a config path is not a string: ${JSON.stringify(path)}`);
    if (path.startsWith("${configDir}")) continue;
    const resolved = posix.normalize(posix.join(at, path));
    if (resolved === at || resolved.startsWith(`${at}/`)) continue;
    // The segment the path leaves through: a root entry, or an entry of tests/refusals.
    const through = resolved.startsWith("tests/refusals/") ? resolved.split("/").slice(0, 3).join("/") : resolved.split("/", 1)[0] ?? resolved;
    if (!carried.has(through)) escaping.push(resolved);
  }
  return escaping;
}

/**
 * The fixture's files the tree carries, relative to its directory: the ones
 * git tracks or would track (untracked but not ignored, so a fixture being
 * written is read as written), and never an ignored `node_modules` an older
 * in-place build left behind. `null` outside a checkout of its own.
 */
export function fixtureFiles(name: string, refusals = REFUSALS): string[] | null {
  const directory = join(refusals, name);
  // A tree that is no checkout, inside another repository's ignored
  // directory, would list nothing from that repository.
  const top = spawnSync("git", gitArguments(["rev-parse", "--show-toplevel"]), { cwd: directory, encoding: "utf8" });
  if (top.status !== 0 || realpathSync(top.stdout.trim()) !== realpathSync(join(refusals, "../.."))) return null;
  const listed = spawnSync("git", gitArguments(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "."]), { cwd: directory, encoding: "utf8" });
  if (listed.status !== 0) throw new Error(`git ls-files failed in ${directory}: ${listed.stderr}`);
  // `--cached` still lists a file deleted from the working tree.
  return [...new Set(listed.stdout.split("\0").filter(Boolean))].filter((file) => existsSync(join(directory, file))).sort();
}

/**
 * Fixture `name` copied into the mirror at `tree`, as the project directory
 * to compile (its `tsconfig.json` is inside). Only the fixture's own files
 * are copied, by `fixtureFiles`; outside a checkout, its whole directory.
 * A fixture whose config reaches outside what the mirror carries is refused.
 */
export function refusalProject(tree: string, name: string, refusals = REFUSALS): string {
  const source = join(refusals, name);
  const project = join(mirroredFixtures(tree), name);
  if (existsSync(project) || lstatSync(source).isSymbolicLink()) throw new Error(`refusal fixture ${name} cannot be mirrored at ${project}`);
  // The shared configs are the links; a copied sibling fixture is no part of this one.
  const shared = readdirSync(mirroredFixtures(tree), { withFileTypes: true }).filter((entry) => entry.isSymbolicLink());
  const carried = new Set([...MIRRORED_ROOT, ...shared.map((entry) => `tests/refusals/${entry.name}`)]);
  const escaping = escapingPaths(name, JSON.parse(readFileSync(join(source, "tsconfig.json"), "utf8")), carried);
  if (escaping.length > 0) {
    throw new Error(`refusal fixture ${name} reaches ${escaping.join(", ")}, which its mirror does not carry; ` +
      "add the root entry to MIRRORED_ROOT in tooling/conformance/refusals-project.ts");
  }
  const files = fixtureFiles(name, refusals);
  if (files === null) {
    cpSync(source, project, { recursive: true, verbatimSymlinks: true });
    return project;
  }
  mkdirSync(project);
  for (const file of files) {
    mkdirSync(dirname(join(project, file)), { recursive: true });
    copyFileSync(join(source, file), join(project, file));
  }
  return project;
}
