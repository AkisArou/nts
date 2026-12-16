// The directory a benchmark row's comparators (node, Bun, ScriptC) run from.
//
// A comparator discovers configuration from where it runs and from where its
// sources sit: Bun reads `bunfig.toml` and `.env` from its cwd, and walks every
// ancestor of an imported file for `package.json` and `tsconfig.json`; node
// takes a module's type from its nearest `package.json`; a Bun AOT executable
// loads `.env` and `bunfig.toml` from its cwd; ScriptC's linker resolves a
// relative `libgcc_s.so.1` against its cwd. Run from the repository, a stray
// file at its root would change what a comparator runs. So each row gets a fresh directory
// outside the repository holding exactly what the benchmark declares: the
// row's captured sources at their repository-relative paths, its generated
// entry, and a fixed `package.json`, `tsconfig.json` and empty `bunfig.toml`.
// Bun's discovery is also pinned by flags, so it reads only those.
//
// The directory's path is a function of the row and its build directory, not
// fresh per run: ScriptC mangles its symbols with hashes of its sources'
// absolute paths, and with a random directory two counts of one unchanged
// row differed by 5 basis points on a native column whose band is 1.
//
// What a comparator runs under (these files and flags) is its recipe, recorded
// beside its pinned build: a timing taken under one recipe is no baseline for
// a timing under another (run-record.ts, own best).
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";

import { sha256 } from "./comparator-pins.ts";
import { ToolingInstrumentError } from "../gate/step-result.ts";
import { fileInput } from "../gate/reader-inputs/main.ts";
import type { Comparator } from "./run-record.ts";

/** The benchmark corpus's compile options: what nts compiles every case under, and what Bun transpiles them with. */
export const COMPILE_OPTIONS = fileInput(new URL("../../tsconfig.fixtures.json", import.meta.url));
/** The module type `benchmarks/package.json` gives the cases. */
export const PACKAGE_JSON = JSON.stringify({ private: true, type: "module" }) + "\n";

/** Bun's flags in a workspace at `directory`: no `.env`, and that workspace's config and tsconfig only; a compiled executable loads nothing from its cwd. */
function bunFlags(directory: string): { run: string[]; build: string[] } {
  const run = ["--no-env-file", `--config=${join(directory, "bunfig.toml")}`, `--tsconfig-override=${join(directory, "tsconfig.json")}`];
  return { run, build: [...run, "--no-compile-autoload-dotenv", "--no-compile-autoload-bunfig", "--no-compile-autoload-tsconfig", "--no-compile-autoload-package-json"] };
}

/** The project config ScriptC reads beside its wrapper (`scriptc/entry.mjs`): the corpus's strictness, NodeNext, node's types from the checkout. */
export function scriptcProject(root: string): string {
  return JSON.stringify({
    compilerOptions: {
      strict: true,
      strictNullChecks: true,
      allowJs: true,
      checkJs: false,
      skipLibCheck: true,
      target: "ES2024",
      module: "NodeNext",
      moduleResolution: "NodeNext",
      types: ["node"],
      typeRoots: [join(root, "node_modules/@types")],
      allowImportingTsExtensions: true,
      noEmit: true,
    },
    files: ["entry.mjs"],
  });
}

/**
 * Each comparator's recipe: a SHA-256 of the workspace files and flags it
 * runs under, with the workspace and checkout paths abstracted, so it names
 * the configuration rather than where one row's copy of it sat.
 */
export function comparatorRecipes(): Record<Comparator, string> {
  const digest = (value: unknown) => createHash("sha256").update(JSON.stringify(value)).digest("hex");
  const cwd = "<workspace>", flags = bunFlags(cwd), packageJson = PACKAGE_JSON;
  const bun = { cwd, packageJson, tsconfig: createHash("sha256").update(readFileSync(COMPILE_OPTIONS)).digest("hex"), bunfig: "" };
  return {
    node: digest({ cwd, packageJson }),
    "Bun JIT": digest({ ...bun, flags: flags.run }),
    "Bun AOT": digest({ ...bun, flags: flags.build }),
    ScriptC: digest({ cwd, packageJson, project: scriptcProject("<root>") }),
  };
}

export type ComparatorWorkspace = {
  /** The directory, resolved: every comparator's cwd. */
  directory: string;
  /** Where a repository file listed for the row sits in the workspace; anything else refuses. */
  staged(path: string): string;
  /** Copy additional files from a column's capture manifest, before that column runs. */
  stage(sources: readonly string[]): void;
  /** Write a generated file (an entry, a timer, a wrapper) into the workspace. */
  write(name: string, text: string): string;
  /** Bun's flags for running a source: no `.env`, and this workspace's config and tsconfig only. */
  bunRun: readonly string[];
  /** Bun's flags for `bun build --compile`: the same, and an executable that loads nothing from its cwd. */
  bunBuild: readonly string[];
  /** Every file the workspace holds, relative to it, with its SHA-256: what the comparators ran. */
  manifest(): { path: string; sha256: string }[];
  /** Remove the workspace; idempotent. */
  remove(): void;
};

function inside(parent: string, path: string): boolean {
  const r = relative(parent, path);
  return r === "" || (!r.startsWith(".." + sep) && r !== ".." && !isAbsolute(r));
}

/**
 * The workspace of row `name` built in `out`, under `parent` (the caller's
 * temporary directory): one path for one row and build directory, so the
 * comparators see the same absolute paths on every run. Two runs of one row
 * in one build directory already share that directory's files.
 */
export function workspacePath(out: string, name: string, parent = tmpdir()): string {
  const key = createHash("sha256").update(realpathSync(out)).digest("hex").slice(0, 16);
  return join(realpathSync(parent), `nts-bench-${key}-${name}`);
}

/**
 * A fresh workspace at `path` (which must lie outside the repository, and is
 * replaced if it exists), holding copies of `sources`: repository-relative
 * paths below `root`.
 */
export function comparatorWorkspace(root: string, sources: readonly string[], path: string): ComparatorWorkspace {
  const repository = realpathSync(root), directory = join(realpathSync(dirname(path)), basename(path));
  if (inside(repository, directory))
    throw new ToolingInstrumentError("tooling-setup", `a comparator workspace must lie outside the repository: ${directory} is under ${repository}`);
  rmSync(directory, { recursive: true, force: true });
  mkdirSync(directory);
  const files = new Set<string>(), listed = new Map<string, string>();
  const place = (name: string): string => {
    const path = resolve(directory, name);
    assert.ok(inside(directory, path) && path !== directory, `${name} leaves the comparator workspace`);
    mkdirSync(dirname(path), { recursive: true });
    files.add(relative(directory, path));
    return path;
  };
  const stage = (sources: readonly string[]) => {
    for (const source of sources) {
      const from = resolve(repository, source);
      if (isAbsolute(source) || !inside(repository, from) || from === repository)
        throw new ToolingInstrumentError("tooling-setup", `comparator source ${source} is not a path below the repository`);
      const to = place(relative(repository, from));
      copyFileSync(from, to);
      listed.set(from, to);
    }
  };
  try {
    stage(sources);
    writeFileSync(place("package.json"), PACKAGE_JSON);
    writeFileSync(place("tsconfig.json"), readFileSync(COMPILE_OPTIONS));
    writeFileSync(place("bunfig.toml"), "");
  } catch (error) {
    rmSync(directory, { recursive: true, force: true });
    throw error;
  }
  const flags = bunFlags(directory);
  return {
    directory,
    stage,
    staged(path) {
      const from = resolve(path), given = resolve(root);
      const copy = listed.get(inside(given, from) ? join(repository, relative(given, from)) : from);
      if (!copy) throw new ToolingInstrumentError("tooling-setup", `${path} is not among the row's captured sources, so no comparator may run it`);
      return copy;
    },
    write(name, text) {
      const path = place(name);
      writeFileSync(path, text);
      return path;
    },
    bunRun: flags.run,
    bunBuild: flags.build,
    manifest: () => [...files].sort().map((path) => ({ path, sha256: sha256(join(directory, path)) })),
    remove: () => rmSync(directory, { recursive: true, force: true }),
  };
}

/** The row's comparator sources, as nts-bench wrote them from the row's capture. */
export function readComparatorSources(path: string): string[] {
  const sources: unknown = JSON.parse(readFileSync(path, "utf8"));
  assert.ok(Array.isArray(sources) && sources.every((s) => typeof s === "string" && s.length), `${path} lists no comparator sources`);
  return sources as string[];
}
