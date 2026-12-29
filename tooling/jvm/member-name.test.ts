import assert from "node:assert/strict";
import {symlinkSync} from "node:fs";
import {dirname,join} from "node:path";
import {test} from "node:test";
import names from "../../compiler/codegen/jvm/generated-members.json" with {type: "json"};
import {writeMemberName} from "./member-name.ts";
import {rejectLiveTestEffects} from '../gate/reject-live-test-effects.ts';
import {copyModuleClosure} from "../gate/module-closure-fixture.ts";
import {fixtureEnvironment} from "../gate/test-environment.ts";
import {testScratch} from "../gate/test-scratch.ts";
import {spawnTest} from "../gate/test-wait.ts";

test("a fixed role lookup does not admit an unregistered key", t => {
  rejectLiveTestEffects(t);
  let output = "";
  const write = (text: string) => output += text;
  writeMemberName(["MODULE_INIT"], write);
  assert.equal(output, names.fixed.MODULE_INIT + "\n");
  output = "";
  for (const args of [["__proto__"], ["MODULE_INIT", "anotherName"]]) {
    assert.throws(() => writeMemberName(args, write), /usage: member-name\.ts/);
    assert.equal(output, "");
  }
});

test("the member lookup runs through a symlink to its tooling directory", t => {
  const scratch = testScratch(t, "member-name");
  const tree = join(scratch, "tree");
  const alias = join(scratch, "jvm");
  const entry = "tooling/jvm/member-name.ts";
  copyModuleClosure([entry], tree);
  const command = join(tree, entry);
  symlinkSync(dirname(command), alias);
  const result = spawnTest(process.execPath, [join(alias, "member-name.ts"), "PRINT"], {
    env: fixtureEnvironment(t), encoding: "utf8",
  });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, names.fixed.PRINT + "\n");
});
