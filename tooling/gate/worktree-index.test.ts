import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, statSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { digestOf, sourceDigest } from "../bench/source-identity.ts";
import { scratchRepo } from "../landing/scratch-repo.ts";
import { prepareTree } from "../landing/service.ts";
import { gateEnvironment } from "./canonical-environment.ts";
import { copyModuleClosure } from "./module-closure-fixture.ts";
import { ownMemory } from "./test-memory.ts";
import { spawnTest } from "./test-wait.ts";

const pinned = new URL("./pinned.sh", import.meta.url);
const source = "runtime/web-platform/test/wpt/websockets/opening-handshake/003.html";
const renamed = source.replace("handshake", "hafdshake");

for (const route of ["pinned.sh", "prepareTree"]) test(`${route} repairs a clean-looking index and preserves warm files`, t => {
  const { dir, root, env, git, commit } = scratchRepo(t, "worktree-index");
  const tree = join(dir, "tree");
  const lockEvidence = join(tree, "target/read-tree-lock");
  const owned: NodeJS.ProcessEnv = { ...ownMemory(join(dir, "machine")), NTS_GATE_TREE: tree,
    NTS_GATE_TARGET: join(dir, "gate-target"), NTS_GATE_SETUP_ONLY: "1" };
  if (route === "pinned.sh") {
    const linker = join(root, "tooling/inputs/link.sh"), fixtureLinker = readFileSync(linker);
    unlinkSync(linker);
    copyModuleClosure(["tooling/gate/canonical-environment.ts", "tooling/gate/affinity/main.ts",
      "tooling/gate/worktree-index.ts", "tooling/inputs/linker.ts"], root);
    writeFileSync(linker, fixtureLinker);
    writeFileSync(join(root, "tooling/gate/pinned.sh"), readFileSync(pinned));
    // Affinity has its own kernel fixtures. This setup runs under the test's mask.
    writeFileSync(join(root, "tooling/gate/affinity/main.ts"), "");
    git(["add", "--", "tooling"]);
    const found = spawnTest("sh", ["-c", "command -v git"], { env, encoding: "utf8" });
    assert.equal(found.status, 0, found.stderr);
    const realGit = "'" + found.stdout.trim().replaceAll("'", "'\\''") + "'";
    const bin = join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "git"), `#!/bin/sh
set -eu
if [ "$2" = read-tree ]; then
  test "$(stat -Lc '%d:%i' /proc/self/fd/3)" = "$(stat -Lc '%d:%i' "$PWD.lock")"
  flock -n 3
  printf 'locked\\n' >> "$PWD/target/read-tree-lock"
fi
exec ${realGit} "$@"
`, { mode: 0o700 });
    owned.PATH = [bin, dirname(process.execPath), env.PATH].join(":");
  }
  const revision = commit({
    ".gitignore": "/target/\n/fixture.cache\n",
    [source]: "committed source bytes\n",
    "tooling/cli/source-roots.txt": "nts-bench: runtime\n",
  }, "source identity fixture");
  const prepare = () => {
    const setup = gateEnvironment(env, { run: join(dir, "setup"), oracleRoot: root, owned });
    if (route === "prepareTree") prepareTree(root, tree, revision, setup.env);
    else {
      const result = spawnTest("sh", [join(root, "tooling/gate/pinned.sh"), "--environment-ready", revision],
        { cwd: root, env: setup.env, encoding: "utf8" });
      assert.equal(result.status, 0, result.stdout + result.stderr);
    }
  };
  prepare();
  const warm = [join(tree, "target/artifact"), join(tree, "fixture.cache")];
  mkdirSync(dirname(warm[0]!));
  for (const path of warm) writeFileSync(path, path);
  const warmState = () => warm.map(path => ({ bytes: readFileSync(path), mtime: statSync(path, { bigint: true }).mtimeNs }));
  const before = warmState();
  const indexEntries = () => git(["ls-files", "--stage", "-z"], tree);
  const trackedBytes = () => git(["ls-files", "-z"], tree).split("\0").filter(Boolean).map(path => readFileSync(join(tree, path)));
  const diskDigest = () => digestOf(git(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "runtime"], tree)
    .split("\0").filter(Boolean).map(path => ({ path, content: readFileSync(join(tree, path)) })));
  const expected = sourceDigest(tree, revision, "nts-bench");
  const cleanEntries = indexEntries(), cleanBytes = trackedBytes();
  assert.equal(diskDigest(), expected);
  prepare();
  assert.equal(indexEntries(), cleanEntries);
  assert.deepEqual(trackedBytes(), cleanBytes);
  assert.equal(diskDigest(), expected);
  assert.deepEqual(warmState(), before);

  // Change one index pathname while retaining its cached TREE and a valid checksum.
  git(["update-index", "--index-version", "2"], tree);
  const treeOid = git(["write-tree"], tree);
  const indexPath = git(["rev-parse", "--path-format=absolute", "--git-path", "index"], tree);
  const index = readFileSync(indexPath);
  assert.equal(index.readUInt32BE(4), 2);
  const checksum = git(["rev-parse", "--show-object-format"], tree);
  const hashLength = createHash(checksum).digest().length;
  const payload = index.subarray(0, -hashLength);
  const pathAt = payload.indexOf(source);
  assert.ok(pathAt >= 0);
  assert.equal(payload.lastIndexOf(source), pathAt);
  assert.equal(source.length, renamed.length);
  payload.write(renamed, pathAt);
  writeFileSync(indexPath, Buffer.concat([payload, createHash(checksum).update(payload).digest()]));
  mkdirSync(dirname(join(tree, renamed)));
  renameSync(join(tree, source), join(tree, renamed));
  assert.equal(git(["write-tree"], tree), treeOid, "the cache still claims the committed tree");
  assert.equal(git(["status", "--porcelain"], tree), "");
  assert.ok(indexEntries().includes(renamed));
  const divergent = diskDigest();
  assert.notEqual(divergent, expected);
  git(["checkout", "-q", "--detach", "--force", revision], tree);
  assert.equal(diskDigest(), divergent, "the previous preparation left the wrong indexed path in use");

  prepare();
  assert.equal(indexEntries(), cleanEntries);
  assert.ok(!existsSync(dirname(join(tree, renamed))), "the stray directory is gone");
  assert.equal(readFileSync(join(tree, source), "utf8"), "committed source bytes\n");
  assert.equal(diskDigest(), expected);
  assert.deepEqual(warmState(), before);
  if (route === "pinned.sh") assert.equal(readFileSync(lockEvidence, "utf8"), "locked\nlocked\n");
  writeFileSync(join(tree, source), "committed source Bytes\n");
  assert.notEqual(diskDigest(), expected);
});
