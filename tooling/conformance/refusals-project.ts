import {dataDirectory} from "../gate/reader-inputs/main.ts";
import {copyFixtureDirectory, fixtureWorkspace} from "./fixture-workspace.ts";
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

import { mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join, posix } from "node:path";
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
  const root = join(refusals, "../..");
  const shared = readdirSync(refusals, { withFileTypes: true })
    .filter(entry => !entry.isDirectory()).map(entry => `tests/refusals/${entry.name}`);
  fixtureWorkspace(root, scratch, [...MIRRORED_ROOT, ...shared]);
  mkdirSync(mirroredFixtures(scratch), { recursive: true });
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
 * Fixture `name` copied into the mirror at `tree`, as the project directory
 * to compile (its `tsconfig.json` is inside). Only the fixture's own files
 * are copied, by `fixtureFiles`; outside a checkout, its whole directory.
 * A fixture whose config reaches outside what the mirror carries is refused.
 */
export function refusalProject(tree: string, name: string, refusals = REFUSALS): string {
  const source = join(refusals, name);
  // The shared configs are the links; a copied sibling fixture is no part of this one.
  const shared = readdirSync(mirroredFixtures(tree), { withFileTypes: true }).filter((entry) => entry.isSymbolicLink());
  const carried = new Set([...MIRRORED_ROOT, ...shared.map((entry) => `tests/refusals/${entry.name}`)]);
  const escaping = escapingPaths(name, JSON.parse(readFileSync(join(source, "tsconfig.json"), "utf8")), carried);
  if (escaping.length > 0) {
    throw new Error(`refusal fixture ${name} reaches ${escaping.join(", ")}, which its mirror does not carry; ` +
      "add the root entry to MIRRORED_ROOT in tooling/conformance/refusals-project.ts");
  }
  return copyFixtureDirectory(join(refusals, "../.."), tree, join("tests/refusals", name), { allowUnversioned: true });
}
