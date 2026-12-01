import { test } from "node:test";
import assert from "node:assert/strict";
import { fixedReservation } from "./reservation.ts";

const budget = { slots: 24, fe: 24 };
const llvm = { slots: 8, min: 2, fe: true };

test("a pending fixed step cannot withhold slots held by other fixed steps", () => {
  // The measured run: tests 8 + test262-cases 8 + blockers 1 + outcomes 1, and five more.
  assert.equal(fixedReservation(llvm, { slots: 23, fe: 10 }, budget), 0);
});

test("a satisfiable fixed step still withholds its minimum against elastic grants", () => {
  assert.equal(fixedReservation(llvm, { slots: 8 + 1 + 1, fe: 1 + 1 }, budget), 2);
  assert.equal(fixedReservation(llvm, { slots: 22, fe: 2 }, budget), 2, "an exact slot fit is eligible");
});

test("the fixed CPU and frontend floors must both leave room for the minimum", () => {
  assert.equal(fixedReservation(llvm, { slots: 23, fe: 8 }, budget), 0);
  assert.equal(fixedReservation(llvm, { slots: 8, fe: 23 }, budget), 0);
  assert.equal(fixedReservation({ ...llvm, fe: false }, { slots: 8, fe: 24 }, budget), 2);
});

test("the existing default minimum is clamped to the CPU budget", () => {
  assert.equal(fixedReservation({ slots: 8 }, { slots: 0, fe: 0 }, { slots: 3, fe: 3 }), 3);
});
