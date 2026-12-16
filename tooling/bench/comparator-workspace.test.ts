import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { test } from "node:test";

import { COMPILE_OPTIONS, PACKAGE_JSON, comparatorRecipes, comparatorWorkspace, readComparatorSources, workspacePath } from "./comparator-workspace.ts";
import { testScratch } from "../gate/test-scratch.ts";

/** A repository with a case that imports a shared module two levels up, and stray files at its root. */
function repository(base: string): string {
  const root = join(base, "repository");
  const write = (path: string, text: string) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  write("benchmarks/common/shared.ts", "export const shared = (n: number): number => n * 2;\n");
  write("benchmarks/cases/a/case.ts", 'import { shared } from "../../common/shared.ts";\nimport type { Input } from "./input.d.ts";\nexport function work(n: Input): number { return shared(n) + 1; }\n');
  write("benchmarks/cases/a/input.d.ts", "export type Input = number;\n");
  write("benchmarks/cases/a/unused.d.ts", "export type Unused = string;\n");
  write("benchmarks/cases/a/README.md", "not a source\n");
  // What a stray root would change: CommonJS makes node refuse the cases' ESM.
  write("package.json", JSON.stringify({ type: "commonjs" }));
  write(".env", "FOO=planted\n");
  write("bunfig.toml", 'preload = ["./planted.ts"]\n');
  return root;
}

const SOURCES = ["benchmarks/cases/a/case.ts", "benchmarks/common/shared.ts"];
const DECLARATIONS = ["benchmarks/cases/a/input.d.ts"];

test("a comparator workspace holds exactly the row's sources and its fixed configuration, outside the repository", t => {
  const base = testScratch(t, "comparator-workspace"), root = repository(base), parent = join(base, "temporary");
  mkdirSync(parent);
  const path = workspacePath(base, "a", parent);
  assert.equal(path, workspacePath(base, "a", parent), "one row and build directory have one workspace path");
  assert.notEqual(path, workspacePath(root, "a", parent));
  assert.notEqual(path, workspacePath(base, "b", parent));
  mkdirSync(path);
  writeFileSync(join(path, "stale"), "");
  const workspace = comparatorWorkspace(root, SOURCES, path);
  t.after(() => workspace.remove());
  assert.equal(workspace.directory, path);
  assert.equal(existsSync(join(path, "stale")), false, "a workspace starts fresh");
  assert.equal(relative(realpathSync(root), workspace.directory).startsWith(".."), true);
  const configs = ["bunfig.toml", "package.json", "tsconfig.json"];
  assert.deepEqual(workspace.manifest().map(file => file.path), [...SOURCES, ...configs].sort());
  assert.equal(existsSync(join(path, DECLARATIONS[0]!)), false);
  workspace.stage(DECLARATIONS);
  for (const source of [...SOURCES, ...DECLARATIONS])
    assert.equal(readFileSync(join(workspace.directory, source), "utf8"), readFileSync(join(root, source), "utf8"));
  assert.equal(readFileSync(join(workspace.directory, "package.json"), "utf8"), PACKAGE_JSON);
  assert.deepEqual(readFileSync(join(workspace.directory, "tsconfig.json")), readFileSync(COMPILE_OPTIONS));
  assert.equal(readFileSync(join(workspace.directory, "bunfig.toml"), "utf8"), "");
  assert.equal(existsSync(join(workspace.directory, ".env")), false);
  assert.equal(existsSync(join(workspace.directory, "benchmarks/cases/a/README.md")), false);
  assert.equal(existsSync(join(workspace.directory, "benchmarks/cases/a/unused.d.ts")), false);
  assert.equal(workspace.staged(join(root, "benchmarks/cases/a/case.ts")), join(workspace.directory, "benchmarks/cases/a/case.ts"));
  assert.throws(() => workspace.staged(join(root, "benchmarks/cases/a/README.md")), /not among the row's captured sources/);
  workspace.write("entry.ts", "");
  const expected = [...SOURCES, ...DECLARATIONS, ...configs, "entry.ts"].sort();
  assert.deepEqual(workspace.manifest().map(file => file.path), expected);
  const staged = readdirSync(workspace.directory, { recursive: true, withFileTypes: true })
    .filter(file => file.isFile())
    .map(file => relative(workspace.directory, join(file.parentPath, file.name)))
    .sort();
  assert.deepEqual(staged, expected);
  assert.match(workspace.manifest()[0]!.sha256, /^[0-9a-f]{64}$/);
  workspace.remove();
  assert.equal(existsSync(workspace.directory), false);
});

test("Bun's discovery is pinned: no .env, the workspace's config and tsconfig, and an executable that loads nothing from its cwd", t => {
  const base = testScratch(t, "comparator-workspace-bun"), root = repository(base);
  const workspace = comparatorWorkspace(root, SOURCES, workspacePath(base, "a", base));
  t.after(() => workspace.remove());
  assert.deepEqual(workspace.bunRun, ["--no-env-file", `--config=${workspace.directory}/bunfig.toml`, `--tsconfig-override=${workspace.directory}/tsconfig.json`]);
  assert.deepEqual(workspace.bunBuild, [...workspace.bunRun, "--no-compile-autoload-dotenv", "--no-compile-autoload-bunfig",
    "--no-compile-autoload-tsconfig", "--no-compile-autoload-package-json"]);
});

test("node runs the staged case as the benchmark declares it, where the repository's stray root would refuse it", t => {
  const base = testScratch(t, "comparator-workspace-node"), root = repository(base);
  const run = (cwd: string, entry: string) => spawnSync(process.execPath,
    ["--input-type=module", "-e", `const { work } = await import(${JSON.stringify(entry)}); console.log(work(20));`],
    { cwd, encoding: "utf8" });
  const inPlace = run(root, join(root, "benchmarks/cases/a/case.ts"));
  assert.notEqual(inPlace.status, 0, "control: the stray CommonJS root changes what node does with the case in place");
  assert.match(inPlace.stderr, /Cannot use import statement outside a module/);
  const workspace = comparatorWorkspace(root, SOURCES, workspacePath(base, "a", base));
  t.after(() => workspace.remove());
  const staged = run(workspace.directory, workspace.staged(join(root, "benchmarks/cases/a/case.ts")));
  assert.equal(staged.status, 0, staged.stderr);
  assert.equal(staged.stdout.trim(), "41");
});

test("a workspace refuses a source outside the repository and a parent inside it", t => {
  const base = testScratch(t, "comparator-workspace-refusals"), root = repository(base);
  const path = workspacePath(base, "a", base);
  assert.throws(() => comparatorWorkspace(root, ["../outside.ts"], path), /not a path below the repository/);
  assert.throws(() => comparatorWorkspace(root, ["/etc/hostname"], path), /not a path below the repository/);
  assert.equal(existsSync(path), false, "a refused workspace is removed");
  mkdirSync(join(root, "target"));
  writeFileSync(join(root, "target/kept"), "");
  assert.throws(() => comparatorWorkspace(root, SOURCES, join(root, "target")), /must lie outside the repository/);
  assert.equal(existsSync(join(root, "target/kept")), true, "a refused path inside the repository is left as it was");
  assert.deepEqual(readFileSync(join(root, "package.json"), "utf8"), JSON.stringify({ type: "commonjs" }));
  writeFileSync(join(base, "sources.json"), JSON.stringify(SOURCES));
  assert.deepEqual(readComparatorSources(join(base, "sources.json")), SOURCES);
  writeFileSync(join(base, "empty.json"), JSON.stringify([""]));
  assert.throws(() => readComparatorSources(join(base, "empty.json")), /lists no comparator sources/);
});

test("each comparator's recipe names its configuration, never where one row's workspace sat", () => {
  const recipes = comparatorRecipes();
  assert.deepEqual(Object.keys(recipes), ["node", "Bun JIT", "Bun AOT", "ScriptC"]);
  for (const recipe of Object.values(recipes)) assert.match(recipe, /^[a-f0-9]{64}$/);
  assert.equal(new Set(Object.values(recipes)).size, 4, "the engines run under different flags and files");
  assert.deepEqual(comparatorRecipes(), recipes, "a pure function of the configuration");
});
