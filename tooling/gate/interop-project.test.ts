import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, realpathSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { gitArguments } from "./git-arguments/main.ts";
import { finishInterop, prepareInterop, pruneInteropObjects } from "./interop-project.ts";
import { fixtureEnvironment } from "./test-environment.ts";
import { diffListings, listTree } from "./tree-writes.ts";

test("interop builds from a private project with resolved SwiftPM artifacts and framework links", t => {
  const scratch = mkdtempSync(join(tmpdir(), "nts interop "));
  t.after(() => rmSync(scratch, { recursive: true, force: true }));
  const root = join(scratch, "source");
  const target = join(scratch, "target");
  const run = join(scratch, "run");
  mkdirSync(run);
  const suite = "tests/interop";
  const project = `${suite}/macos-spm`;
  const framework = `${project}/.build/artifacts/Buzz.framework`;
  function write(path: string, contents: string, mode?: number) {
    const file = join(root, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, contents, { mode });
  }
  write(".gitignore", ".nts/\nnode_modules/\ntarget/\n.build/\n");
  write("tsconfig.fixtures.json", "{}");
  write("tooling/config/package.json", "{}");
  write(`${suite}/with-display.sh`, "#!/bin/sh\n", 0o755);
  write(`${project}/build.sh`, "#!/bin/sh\n", 0o755);
  write(`${project}/tsconfig.json`, "{}");
  write(`${project}/control/tsconfig.json`, '{"extends":"../../../../tsconfig.fixtures.json"}');
  write(`${project}/removed.ts`, "export {};");
  write(`${framework}/Versions/A/Buzz`, "fixture binary");
  symlinkSync("A", join(root, framework, "Versions/Current"));
  symlinkSync("Versions/Current/Buzz", join(root, framework, "Buzz"));
  symlinkSync("Versions/Current/Headers", join(root, framework, "Headers"));
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: root, env: fixtureEnvironment(t) });
  git("init", "-q");
  git("add", "-A");
  git("add", "-f", framework);
  rmSync(join(root, project, "removed.ts"));
  write(`${project}/build.sh`, "#!/bin/sh\n# staged from the current bytes\n");
  write(`${project}/src/new file.ts`, "export {};");
  const installed = join(root, suite, "node_modules/@nts");
  mkdirSync(installed, { recursive: true });
  symlinkSync("../../../../tooling/config", join(installed, "config"));
  write(`${suite}/node_modules/@nts/stale/package.json`, "{}");
  write(`${project}/node_modules/@nts/stale/package.json`, "{}");
  write(`${project}/.nts/cache/warm.o`, "old cache");
  write(`${project}/target/output`, "old output");
  write(`${project}/.build/.lock`, "old lock");

  const before = listTree(root, [".git"]);
  prepareInterop(root, target, run);
  const work = realpathSync(join(run, "active"));
  const workspace = join(work, "workspace");
  const copy = join(workspace, project);
  assert.equal(readFileSync(join(copy, "build.sh"), "utf8"), "#!/bin/sh\n# staged from the current bytes\n");
  assert.equal(statSync(join(workspace, suite, "with-display.sh")).mode & 0o111, 0o111);
  assert.equal(readFileSync(join(copy, "src/new file.ts"), "utf8"), "export {};");
  assert.equal(realpathSync(join(copy, "control/../../../../tsconfig.fixtures.json")), join(root, "tsconfig.fixtures.json"));
  assert.equal(realpathSync(join(workspace, suite, "node_modules/@nts/config")), join(root, "tooling/config"));
  assert.equal(readlinkSync(join(workspace, framework, "Versions/Current")), "A");
  assert.equal(readFileSync(join(workspace, framework, "Buzz"), "utf8"), "fixture binary");
  assert.equal(lstatSync(join(workspace, framework, "Headers")).isSymbolicLink(), true);
  for (const path of ["node_modules", ".nts/cache/warm.o", "target", ".build/.lock", "removed.ts"]) {
    assert.equal(existsSync(join(copy, path)), false, path);
  }
  assert.equal(existsSync(join(workspace, suite, "node_modules/@nts/stale")), false);

  writeFileSync(join(copy, ".nts/cache/runtime.o"), "new cache");
  writeFileSync(join(copy, ".build/.lock"), "new lock");
  writeFileSync(join(workspace, suite, "node_modules/@nts/.nts-publication-lock"), "");
  writeFileSync(join(copy, "build.sh"), "# private mutation");
  finishInterop(root, target, run, true);
  assert.equal(existsSync(work), false);
  assert.deepEqual(diffListings(before, listTree(root, [".git"])), []);
  assert.throws(() => prepareInterop(root, target, join(root, "run")), /inside source tree/);
  assert.throws(() => prepareInterop(root, join(root, suite), run), /inside source tree/);
});

test("interop keeps objects across completed runs and recovers an abandoned workspace", t => {
  const scratch = mkdtempSync(join(tmpdir(), "nts-interop-lease-"));
  t.after(() => rmSync(scratch, { recursive: true, force: true }));
  const root = join(scratch, "source");
  const target = join(root, "target");
  const project = join("tests/interop", "example");
  mkdirSync(join(root, project), { recursive: true });
  writeFileSync(join(root, project, "tsconfig.json"), "{}");
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: root, env: fixtureEnvironment(t) });
  git("init", "-q");
  git("add", "-A");
  function run(name: string) {
    const directory = join(scratch, name);
    mkdirSync(directory);
    return directory;
  }
  const first = run("first");
  prepareInterop(root, target, first);
  const work = realpathSync(join(first, "active"));
  const copy = join(work, "workspace", project);
  const object = join(copy, ".nts/cache/runtime.o");
  const build = join(work, "build", "stale.o");
  const packages = join(copy, "node_modules");
  const swiftScratch = join(copy, ".build");
  writeFileSync(object, "compiled by first");
  writeFileSync(build, "generated output");
  mkdirSync(packages);
  mkdirSync(swiftScratch);
  finishInterop(root, target, first, true);

  const warm = run("warm");
  prepareInterop(root, target, warm);
  assert.equal(realpathSync(join(warm, "active")), work);
  assert.equal(readFileSync(object, "utf8"), "compiled by first");
  for (const path of [build, packages, swiftScratch]) assert.equal(existsSync(path), false, path);
  finishInterop(root, target, warm, true);

  const abandoned = run("abandoned");
  prepareInterop(root, target, abandoned);
  assert.equal(realpathSync(join(abandoned, "active")), work);
  assert.equal(readFileSync(object, "utf8"), "compiled by first");
  writeFileSync(object, "an interrupted object write");
  writeFileSync(build, "abandoned output");
  mkdirSync(packages);
  mkdirSync(swiftScratch);

  const recovered = run("recovered");
  prepareInterop(root, target, recovered);
  assert.equal(realpathSync(join(recovered, "active")), work);
  assert.throws(() => finishInterop(root, target, abandoned, true), /does not own/);
  for (const path of [object, build, packages, swiftScratch]) assert.equal(existsSync(path), false, path);
  writeFileSync(object, "failed compile");
  finishInterop(root, target, recovered, false);

  const afterFailure = run("after-failure");
  prepareInterop(root, target, afterFailure);
  assert.equal(existsSync(object), false);
  finishInterop(root, target, afterFailure, true);
});

test("the interop cache size cap keeps a recently used object and its dependency record", t => {
  const cache = mkdtempSync(join(tmpdir(), "nts-interop-cache-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  const project = join(cache, "project");
  mkdirSync(project);
  const reused = [join(project, "reused.o"), join(project, "reused.deps")] as const;
  const unused = ["unused.o", "unused.deps"].map(name => join(project, name));
  for (const [files, written] of [[reused, 1], [unused, 2]] as const) {
    for (const path of files) {
      writeFileSync(path, "cache file");
      utimesSync(path, written, written);
    }
  }
  utimesSync(reused[0], 3, 1);
  const reusedBytes = reused.map(path => statSync(path)).reduce((sum, stat) => sum + Math.max(stat.size, stat.blocks * 512), 0);
  pruneInteropObjects(cache, reusedBytes);
  assert.ok(reused.every(path => existsSync(path)));
  assert.ok(unused.every(path => !existsSync(path)));
});
