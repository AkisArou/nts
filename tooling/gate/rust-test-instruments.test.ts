import assert from "node:assert/strict";
import {writeFileSync} from "node:fs";
import {join} from "node:path";
import {test} from "node:test";
import {rustTestInstruments} from "./rust-test-instruments.ts";
import {testScratch} from "./test-scratch.ts";

test("instrument reports account for only the named, completed libtest failures", t => {
  const directory = testScratch(t, "rust-test-instruments");
  const reason = "file observer stalled: seccomp notification awaited a reply";
  writeFileSync(join(directory, "guard::busy"), reason);
  const result = (names: string[]) =>
    `failures:\n${names.map(name => `    ${name}\n`).join("")}\ntest result: FAILED. 1 passed; ${names.length} failed; 0 ignored\n`;
  const cases = [{name: "guard::busy", reason}];
  assert.deepEqual(rustTestInstruments(directory, 101, result(["guard::busy"])), {cases, completedFailures: 0});
  assert.deepEqual(rustTestInstruments(directory, 101, result(["guard::busy", "guard::assertion"])),
    {cases, completedFailures: 1});
  assert.equal(rustTestInstruments(directory, 101, result(["guard::assertion"])), undefined);
  assert.equal(rustTestInstruments(directory, 101, "---- guard::busy stdout ----\n"), undefined);
  assert.equal(rustTestInstruments(directory, null, result(["guard::busy"])), undefined);
  assert.equal(rustTestInstruments(directory, 1, result(["guard::busy"])), undefined);
});
