import assert from "node:assert/strict";
import { test } from "node:test";
import { judgeEarlyNegative, judgeEarlyPositive } from "./early-errors.ts";

const declaredTwice = { diagnostics: [{ code: "NTS0006", message: "`f` is declared twice in one scope" }] };
const typeError = { diagnostics: [{ code: "TS2322", message: "a type error" }] };

test("an early SyntaxError passes a negative that expects one at parse or early phase", () => {
  for (const phase of ["parse", "early"]) {
    assert.deepEqual(judgeEarlyNegative(declaredTwice, { phase, error_type: "SyntaxError" }), { outcome: "pass", evidence: ["NTS0006"] });
  }
});

test("an early SyntaxError fails a negative that expects another error or phase", () => {
  for (const negative of [{ phase: "parse", error_type: "ReferenceError" }, { phase: "runtime", error_type: "SyntaxError" },
    { phase: "resolution", error_type: "SyntaxError" }]) {
    const verdict = judgeEarlyNegative(declaredTwice, negative);
    assert.equal(verdict?.outcome, "fail", JSON.stringify(negative));
    assert.match(verdict.outcome === "fail" ? verdict.cause : "", /NTS0006 is an early SyntaxError/);
  }
});

test("a positive case that draws an early error fails loudly", () => {
  assert.deepEqual(judgeEarlyPositive(declaredTwice), {
    outcome: "fail", cause: "an early error valid JavaScript does not raise: NTS0006", detail: "`f` is declared twice in one scope",
  });
});

test("a case with no early error is left to the other rules", () => {
  assert.equal(judgeEarlyPositive(typeError), undefined);
  assert.equal(judgeEarlyNegative(typeError, { phase: "parse", error_type: "SyntaxError" }), undefined);
  assert.equal(judgeEarlyPositive({}), undefined);
});
