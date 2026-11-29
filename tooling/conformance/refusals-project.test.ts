import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import test from "node:test";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { fixtureFiles } from "./fixture-workspace.ts";
import { MIRRORED_ROOT, escapingPaths, mirroredFixtures, refusalProject, refusalTree } from "./refusals-project.ts";

/** A repository shaped like the tree: a root config, `runtime/`, `tests/` and two fixtures. */
function repository(t: { after: (fn: () => void) => void }, { checkout = true } = {}) {
  const scratch = mkdtempSync(join(tmpdir(), "nts-refusals-project-"));
  t.after(() => rmSync(scratch, { recursive: true, force: true }));
  const root = join(scratch, "repo");
  const write = (path: string, text: string) => {
    mkdirSync(join(root, path, ".."), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  write("tsconfig.fixtures.json", `{"compilerOptions":{"strict":true}}\n`);
  write("runtime/gtk/tsconfig.json", `{"extends":"../../tsconfig.fixtures.json"}\n`);
  write("tests/programs/p/tsconfig.json", "{}\n");
  write("tests/refusals/tsconfig.base.json", `{"extends":"../../tsconfig.fixtures.json"}\n`);
  write("tests/refusals/gi/tsconfig.json", `{"extends":"../../../runtime/gtk/tsconfig.json","include":["src"]}\n`);
  write("tests/refusals/gi/src/main.ts", "// expect: nothing refused\n");
  write("tests/refusals/gi/types/extra.d.ts", "export {};\n");
  write("tests/refusals/plain/tsconfig.json", `{"extends":"../tsconfig.base.json"}\n`);
  write("tests/refusals/plain/src/main.ts", "// expect: nothing refused\n");
  if (checkout) {
    write(".gitignore", "node_modules/\n");
    const git = (...args: string[]) => {
      const done = spawnSync("git", gitArguments(args), { cwd: root, encoding: "utf8" });
      assert.equal(done.status, 0, done.stderr);
    };
    git("init", "-q");
    git("add", "-A");
  }
  // What an older in-place build left: an ignored link of a platform package.
  mkdirSync(join(root, "tests/refusals/gi/node_modules/@nts"), { recursive: true });
  symlinkSync(join(scratch, "store/gi-gio"), join(root, "tests/refusals/gi/node_modules/@nts/gi-gio"));
  return { scratch, root, refusals: join(root, "tests/refusals") };
}

/** Every path under `dir` with what it is, links by their target text. */
function listing(dir: string): string[] {
  const out: string[] = [];
  const walk = (at: string) => {
    for (const name of readdirSync(at).sort()) {
      const path = join(at, name), stat = lstatSync(path);
      if (name === ".git") continue;
      out.push(`${relative(dir, path)} ${stat.isSymbolicLink() ? `-> ${readlinkSync(path)}` : stat.isDirectory() ? "dir" : readFileSync(path, "utf8")}`);
      if (stat.isDirectory() && !stat.isSymbolicLink()) walk(path);
    }
  };
  walk(dir);
  return out;
}

test("a mirrored fixture resolves its relative paths through the tree and takes the writes beside it", t => {
  const { scratch, root, refusals } = repository(t);
  const before = listing(root);
  const tree = refusalTree(join(scratch, "tree"), refusals);
  const gi = refusalProject(tree, "gi", refusals);
  const plain = refusalProject(tree, "plain", refusals);
  assert.equal(gi, join(mirroredFixtures(tree), "gi"));
  // The fixture's own relative `extends`, read from where it now stands.
  const extended = JSON.parse(readFileSync(join(gi, "tsconfig.json"), "utf8")).extends;
  assert.equal(realpathSync(join(gi, extended)), realpathSync(join(root, "runtime/gtk/tsconfig.json")));
  const base = JSON.parse(readFileSync(join(plain, "tsconfig.json"), "utf8")).extends;
  assert.equal(realpathSync(join(plain, base)), realpathSync(join(root, "tests/refusals/tsconfig.base.json")));
  assert.deepEqual(readdirSync(tree).sort(), [...MIRRORED_ROOT, "tests"].sort(), "the mirror links only what fixtures reach");
  assert.deepEqual(readdirSync(join(tree, "tests")), ["refusals"]);
  // What a build writes beside its project, as `nts_surfaces::link` does.
  mkdirSync(join(gi, "node_modules/@nts"), { recursive: true });
  symlinkSync(join(scratch, "store/gi-glib"), join(gi, "node_modules/@nts/gi-glib"));
  writeFileSync(join(gi, "node_modules/@nts/.nts-publication-lock"), "");
  assert.deepEqual(listing(root), before, "nothing in the tree changed");
});

test("only the fixture's own files are copied, never an ignored node_modules an older build left", t => {
  const { scratch, root, refusals } = repository(t);
  writeFileSync(join(root, "tests/refusals/gi/src/new.ts"), "export {};\n"); // being written, not yet added
  assert.deepEqual(fixtureFiles(root, join(refusals, "gi")), ["src/main.ts", "src/new.ts", "tsconfig.json", "types/extra.d.ts"]);
  const gi = refusalProject(refusalTree(join(scratch, "tree"), refusals), "gi", refusals);
  assert.deepEqual(listing(gi).map(line => line.split(" ")[0]),
    ["src", "src/main.ts", "src/new.ts", "tsconfig.json", "types", "types/extra.d.ts"]);
  assert.equal(existsSync(join(gi, "node_modules")), false);
});

test("outside a checkout of its own, a fixture is its whole directory", t => {
  const { scratch, root, refusals } = repository(t, { checkout: false });
  // The scratch may sit in another repository's ignored directory: that
  // repository's listing is not this tree's.
  assert.equal(fixtureFiles(root, join(refusals, "plain")), null);
  const plain = refusalProject(refusalTree(join(scratch, "tree"), refusals), "plain", refusals);
  assert.deepEqual(listing(plain).map(line => line.split(" ")[0]), ["src", "src/main.ts", "tsconfig.json"]);
});

test("a fixture is mirrored once per tree", t => {
  const { scratch, refusals } = repository(t);
  const tree = refusalTree(join(scratch, "tree"), refusals);
  refusalProject(tree, "plain", refusals);
  assert.throws(() => refusalProject(tree, "plain", refusals), /cannot be mirrored/);
  assert.throws(() => refusalTree(tree, refusals), /EEXIST/);
});

test("a fixture whose config reaches past what the mirror carries is refused by name, never compiled without it", t => {
  const { scratch, root, refusals } = repository(t);
  const carried = new Set([...MIRRORED_ROOT, "tests/refusals/tsconfig.base.json"]);
  assert.deepEqual(escapingPaths("f", {
    extends: ["../tsconfig.base.json", "@scope/pkg/tsconfig.json"],
    include: ["src", "${configDir}/types", "../../../runtime/native/libc.d.ts", "../../../runtime/**/*.d.ts"],
    compilerOptions: { rootDir: ".", paths: { x: ["./x.ts"] } },
  }, carried), [], "the fixture's own files, the shared configs, runtime/ and package names stay");
  assert.deepEqual(escapingPaths("f", {
    extends: "../../../benchmarks/tsconfig.json",
    include: ["../other/src", "../../programs/p/src"],
    files: ["../../../*/x.d.ts"],
    compilerOptions: { typeRoots: ["../../../types"] },
  }, carried), ["benchmarks/tsconfig.json", "tests/refusals/other/src", "tests/programs/p/src", "*/x.d.ts", "types"]);
  writeFileSync(join(root, "tests/refusals/plain/tsconfig.json"), `{"extends":"../tsconfig.base.json","include":["../../../benchmarks/x.ts"]}\n`);
  assert.throws(() => refusalProject(refusalTree(join(scratch, "tree"), refusals), "plain", refusals),
    /refusal fixture plain reaches benchmarks\/x\.ts, which its mirror does not carry/);
});
