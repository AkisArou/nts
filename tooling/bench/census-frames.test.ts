import assert from "node:assert/strict";
import { test } from "node:test";
import { assertCensusFrameSlots } from "./census-frames.ts";

test("C hooks belong to each declared slot and each returning path", () => {
  const source = `void resume(int pause) {
    NtsTask first;
    nts_census_frame(&first, 0, sizeof first, 1);
    NtsTask second;
    nts_census_frame(&second, 0, sizeof second, 1);
    uint64_t __nts_census_scope = nts_census_site(UINT64_C(0));
    if (pause) goto __nts_b1;
    nts_census_frame(&first, 0, sizeof first, 0);
    nts_census_frame(&second, 0, sizeof second, 0);
    return;
__nts_b1:;
    NtsTask task = { &resume, 0, frame };
    nts_census_frame(&task, 0, sizeof task, 1);
    nts_enqueue_microtask(task);
    nts_census_frame(&task, 0, sizeof task, 0);
    nts_census_frame(&first, 0, sizeof first, 0);
    nts_census_frame(&second, 0, sizeof second, 0);
    return;
}`;
  assert.equal(assertCensusFrameSlots(source, "c"), 3);
  assert.throws(() => assertCensusFrameSlots(
    source.replace("&second, 0, sizeof second, 1", "&first, 0, sizeof first, 1"), "c"),
  /duplicate or misplaced entry hook for first/);
  assert.throws(() => assertCensusFrameSlots(
    source.replace("nts_census_frame(&task, 0, sizeof task, 0);", ""), "c"),
  /unpaired frame slots at return/);
  assert.throws(() => assertCensusFrameSlots(
    source.replace("nts_enqueue_microtask(task);", "nts_enqueue_microtask((NtsTask){ &resume, 0, frame });"),
    "c"), /task needs a named frame slot/);
  assert.throws(() => assertCensusFrameSlots(
    source.replace("nts_enqueue_microtask(task);", "nts_promise_subscribe(p, nts_callback_task(r, 1, false));"),
    "c"), /task needs a named frame slot/);
});

test("LLVM rejects missing and ambiguous pairs even when slots have identical type and size", () => {
  const hook = (name: string, entering: number) =>
    `call void @nts_census_frame(ptr ${name}, i32 0, i64 ptrtoint (ptr getelementptr (%struct.NtsTask, ptr null, i32 1) to i64), i32 ${entering})`;
  const source = `define void @resume(i1 %pause) {
b0:
  %v3.task = alloca %struct.NtsTask, align 8
  ${hook("%v3.task", 1)}
  %census.scope = call i64 @nts_census_site(i64 0)
  br i1 %pause, label %b1, label %b2
b1:
  %v4.task = alloca %struct.NtsTask, align 8
  ${hook("%v4.task", 1)}
  ${hook("%v4.task", 0)}
  ${hook("%v3.task", 0)}
  ret void
b2:
  ${hook("%v3.task", 0)}
  ret void
}`;
  assert.equal(assertCensusFrameSlots(source, "llvm"), 2);
  assert.throws(() => assertCensusFrameSlots(
    source.replace(hook("%v4.task", 0), hook("%v3.task", 0)), "llvm"),
  /duplicate or misplaced exit hook for %v3.task/);
  assert.throws(() => assertCensusFrameSlots(
    source.replace(hook("%v4.task", 1), hook("%v99.task", 1)), "llvm"),
  /hook has no frame slot %v99.task/);
  assert.throws(() => assertCensusFrameSlots(
    source.replace(hook("%v4.task", 1), ""), "llvm"),
  /different entry and exit sites for %v4.task/);
  assert.throws(() => assertCensusFrameSlots(
    source.replace(hook("%v4.task", 0), "br label %b2"), "llvm"),
  /block frame hooks bypass a return/);
});
