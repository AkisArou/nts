import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { NEW_TREES, poolAt, treeName, treePath } from "./pool-folders.ts";
import { testScratch } from "./test-scratch.ts";

test("a pool has its home, and the folder its home names once that is there", t => {
  const root = testScratch(t, "pool-folders"), dir = join(root, "pool"), added = join(root, "data");
  assert.deepEqual(poolAt(dir), { dir });
  mkdirSync(dir);
  writeFileSync(join(dir, NEW_TREES), `${added}\n`);
  assert.throws(() => poolAt(dir), /names .*data, which is not there: is its disk mounted\?/);
  mkdirSync(added);
  assert.deepEqual(poolAt(dir), { dir, added });
  for (const wrong of ["", "data", `${added}/`, dir]) {
    writeFileSync(join(dir, NEW_TREES), wrong);
    assert.throws(() => poolAt(dir), /names no other folder by its absolute path/);
  }
});

test("a tree's number says which folder it is in", () => {
  const pool = { dir: "/home/pool", added: "/data/pool" };
  for (const [name, path] of [["1", "/home/pool/1"], ["100", "/home/pool/100"], ["101", "/data/pool/101"]] as const) {
    assert.equal(treePath(pool, name), path);
    assert.equal(treeName(pool, path), name);
  }
  for (const path of ["/data/pool/1", "/home/pool/101", "/home/pool/x", "/home/pool/1/target", "/data/pool"]) assert.equal(treeName(pool, path), null);
  assert.equal(treeName({ dir: "/home/pool" }, "/home/pool/101"), "101");
});
