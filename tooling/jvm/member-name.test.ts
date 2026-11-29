import assert from "node:assert/strict";
import {symlinkSync} from "node:fs";
import {dirname,join} from "node:path";
import {test} from "node:test";
import {gateSteps, interopOwed, owed} from "../gate/owed.mjs";
import names from "../../compiler/codegen/jvm/generated-members.json" with {type: "json"};
import {selectorFixture,stockSelectorFacts} from "../gate/selector-observations-fixture.ts";
import {writeMemberName} from "./member-name.ts";
import {rejectLiveTestEffects} from '../gate/reject-live-test-effects.ts';
import {copyModuleClosure} from "../gate/module-closure-fixture.ts";
import {fixtureEnvironment} from "../gate/test-environment.ts";
import {testScratch} from "../gate/test-scratch.ts";
import {spawnTest} from "../gate/test-wait.ts";

const reach = (rules: ReturnType<typeof owed>) => new Set([
  ...gateSteps(rules), ...rules.flatMap(rule => rule.steps),
]);

test("fixed JVM reader observations retain their selection and interop scope", t => {
  rejectLiveTestEffects(t);
  const observations = selectorFixture(stockSelectorFacts.jvm);
  for (const added of [false, true]) {
    const lookup = owed([{path: "tooling/jvm/member-name.ts", added}], undefined, observations);
    assert.ok(!lookup.some(rule => rule.full), "the lookup has real readers");
    for (const step of stockSelectorFacts.jvm["tooling/jvm/member-name.ts"]) assert.ok(reach(lookup).has(step));
    assert.equal(interopOwed(lookup), "all", "retain the stock reader graph's conservative scope");
    const initializer = owed([{path: "tooling/android/module-initializer.sh", added}], undefined, observations);
    assert.ok(!initializer.some(rule => rule.full), "the initializer has real callers");
    for (const step of stockSelectorFacts.jvm["tooling/android/module-initializer.sh"]) assert.ok(reach(initializer).has(step));
    assert.equal(interopOwed(initializer), null);
    // The compiler's embedded-input relation can additionally owe the JVM
    // crate's backend consumers. Preserve those additive stock facts too.
  }
  const unknown = "tooling/jvm/unplaced-member.ts";
  assert.ok(owed([{path: unknown, added: true}], undefined, observations).some(rule => rule.full));
});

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
