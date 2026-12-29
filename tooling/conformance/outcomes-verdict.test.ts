import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { acceptedChange, improves } from "./outcome-transition.ts";
import { judge, outcomeInventory, outcomeRecord, rawRoots } from "./outcomes-verdict.ts";
import { testScratch } from "../gate/test-scratch.ts";

test("a fixture with no record is pending, and a record whose program is gone is stale", t => {
  const directory = testScratch(t, "outcomes-verdict-fixtures");
  for (const [name, files] of [["recorded", ["src/main.ts", "outcome.json"]], ["new", ["src/main.ts"]], ["deleted", ["outcome.json"]]] as const) {
    for (const file of files) {
      mkdirSync(dirname(join(directory, name, file)), { recursive: true });
      writeFileSync(join(directory, name, file), "{}\n");
    }
  }
  assert.deepEqual(outcomeInventory(directory, ["deleted", "new", "recorded"]), { pending: ["new"], stale: ["deleted"] });
});

test("an improvement passes and is listed; a regression or a change still fails", () => {
  const node = "exit 0; Observed: x=1;";
  const agrees = { run: "build", category: "agrees", nts: node, node };
  const wrong = { run: "build", category: "wrong-answer", nts: "exit 0; Observed: x=2;", node };
  const aborted = { run: "build", category: "aborted", nts: "SIGSEGV; nts: refused: index 1 is outside [0, 1)", node };
  const refused = { run: "build", category: "refused", nts: "NTS1001 a shape", ran: "exit 0", node };
  const uncompilable = { run: "build", category: "uncompilable-c", nts: "error: use of undeclared identifier '__nts_vN'", node };
  const stored = (now: object) => outcomeRecord(now, "a".repeat(16));
  for (const [was, now, word] of [[wrong, agrees, "FIXED"], [refused, agrees, "FIXED"], [aborted, refused, "REFUSES NOW"],
    [wrong, refused, "REFUSES NOW"], [wrong, aborted, "LOUD NOW"], [wrong, uncompilable, "LOUD NOW"]] as const) {
    const verdict = judge(stored(was), now);
    assert.equal(verdict.word, word, `${was.category} -> ${now.category}`);
    assert.ok(verdict.ok && improves(verdict), `${was.category} -> ${now.category}`);
  }
  for (const [was, now, word] of [[agrees, wrong, "REGRESSED"], [agrees, refused, "REGRESSED"], [refused, wrong, "REGRESSED"],
    [refused, aborted, "REGRESSED"], [aborted, wrong, "REGRESSED"], [aborted, uncompilable, "CHANGED"],
    [wrong, { ...wrong, nts: "exit 0; Observed: x=3;" }, "CHANGED"]] as const) {
    const verdict = judge(stored(was), now);
    assert.equal(verdict.word, word, `${was.category} -> ${now.category}`);
    assert.ok(!verdict.ok && !improves(verdict), `${was.category} -> ${now.category}`);
  }
  assert.match(judge(stored(refused), wrong).why, /^was refused \(NTS1001 a shape\); now wrong-answer/, "a regression from a refusal says so");
  // Refused before and after, for other reasons or with its artefact running
  // differently: accepted, listed and rewritten, though no improvement.
  for (const now of [{ ...refused, nts: "NTS1100 a later shape" }, { ...refused, ran: "exit 1" }]) {
    const verdict = judge(stored(refused), now);
    assert.equal(verdict.word, "REFUSES DIFFERENTLY", JSON.stringify(now));
    assert.ok(verdict.ok && acceptedChange(verdict) && !improves(verdict), verdict.why);
  }
  assert.equal(judge(stored(wrong), wrong).word, "reproduces");
  assert.equal(judge(stored(agrees), { ...agrees, category: "not-measured" }).ok, false);
});

test("a recorded wrong answer that aborts now is improved, with no hand record", () => {
  // tests/outcomes/an-assign-decline-is-swallowed-by-finally's move, in its
  // record's shape: a `check` record holding a structured report that
  // disagrees, measured now as a report that aborts.
  const report = (status: string, disagreements: { compiled: string; node: string }[], aborts: string[]) => ({
    version: 1, status, counts: { functions: 1, expected: 2, compared: 2, unavailable: 0, runtime_declined: 0, timeouts: 0,
      approximated: 0, disagreements: disagreements.length, aborts: aborts.length },
    oracle: { expected: 2, received: 2, complete: true }, refusals: [], disagreements, aborts, error: null });
  const wrong = report("disagrees", [{ compiled: "probe 1 0000000000000000", node: "probe 1 8000000000000000" }], []);
  const aborted = report("aborted", [], ["nts: refused: a decline the finally block swallowed"]);
  const was = outcomeRecord({ run: "check", category: "wrong-answer", nts: "disagrees: 2 compared, 2 expected, 1 disagreements", node: null, check: wrong }, "a".repeat(16));
  const verdict = judge(was, { run: "check", category: "aborted", nts: aborted.aborts[0], node: null, check: aborted });
  assert.equal(verdict.word, "LOUD NOW", verdict.why);
  assert.ok(verdict.ok && improves(verdict), verdict.why);
  assert.equal(judge(outcomeRecord({ run: "check", category: "aborted", nts: aborted.aborts[0], node: null, check: aborted }, "a".repeat(16)),
    { run: "check", category: "wrong-answer", nts: "disagrees", node: null, check: wrong }).word, "REGRESSED", "and back is a regression");
});

test("a call no class answers is the root only where the evaluation lost a statement to it", () => {
  const refused = (at: string, name: string, method: string) =>
    `/f/src/main.ts:${at}: NTS1003 \`${name}\` cannot be compiled because it calls \`${method}\`, and no class in this program implements it, so its method has no body to declare`;
  const written = "wrote program.c, main.c, nts_runtime.c to /f/out";
  // tests/outcomes/an-override-called-through-an-interface-returning-unknown-under-counting:
  // the general form of a function whose copies per argument class are called.
  const general = refused("51:3", "attach", "Source#on");
  assert.deepEqual(rawRoots([general, written].join("\n")), []);
  // tests/outcomes/an-untyped-rest-passed-where-an-array-is-wanted.
  const lost = [refused("24:7", "Closure0#call", "Iterable<14>#@symbol23"),
    "/f/src/main.ts:24:1: NTS1003 the initializer of `f` was not compiled because it calls `Closure0#call`, which was refused above; the rest of the module's evaluation still runs",
    "/f/src/main.ts:25:1: NTS1003 this module-scope statement was dropped because it reads `f`, which a module statement evaluation skips would have assigned; the rest of the module's evaluation still runs, so the program this builds does less than its source says"];
  assert.deepEqual(rawRoots([...lost, written].join("\n")).map(root => root.code), ["NTS1003"]);
  // Any other refusal is the root by itself, whatever was refused after it.
  const other = "/f/src/main.ts:3:1: NTS1001 a generator is not supported by this lowering yet";
  assert.deepEqual(rawRoots([other, general].join("\n")), [{ code: "NTS1001", raw: "a generator" }]);
});
