import assert from "node:assert/strict";
import {beforeEach,test} from "node:test";
import {gateSteps, interopOwed, owed} from "../gate/owed.mjs";
import names from "../../compiler/codegen/jvm/generated-members.json" with {type: "json"};
import {selectorFixture} from "../gate/selector-observations-fixture.ts";
import {writeMemberName} from "./member-name.ts";
import {forbidLiveCalls} from '../gate/pure-test-fixture.ts';

beforeEach(t=>forbidLiveCalls(t));

const reach = (rules: ReturnType<typeof owed>) => new Set([
  ...gateSteps(rules), ...rules.flatMap(rule => rule.steps),
]);

test("fixed JVM callers retain their actual stock reader coverage", () => {
  const observations = selectorFixture({
    "tooling/jvm/member-name.ts": ["tests", "on-device", "interop"],
    "tooling/android/module-initializer.sh": ["tests", "on-device"],
  });
  for (const added of [false, true]) {
    const lookup = owed([{path: "tooling/jvm/member-name.ts", added}], undefined, observations);
    assert.ok(!lookup.some(rule => rule.full), "the lookup has real readers");
    for (const step of ["tests", "on-device", "interop"]) assert.ok(reach(lookup).has(step));
    assert.equal(interopOwed(lookup), "all", "retain the stock reader graph's conservative scope");
    const initializer = owed([{path: "tooling/android/module-initializer.sh", added}], undefined, observations);
    assert.ok(!initializer.some(rule => rule.full), "the initializer has real callers");
    for (const step of ["tests", "on-device"]) assert.ok(reach(initializer).has(step));
    assert.equal(interopOwed(initializer), null);
    // The compiler's embedded-input relation can additionally owe the JVM
    // crate's backend consumers. Preserve those additive stock facts too.
  }
  const unknown = "tooling/jvm/unplaced-member.ts";
  assert.ok(owed([{path: unknown, added: true}], undefined, observations).some(rule => rule.full));
});

test("a fixed role lookup does not admit an unregistered key", () => {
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
