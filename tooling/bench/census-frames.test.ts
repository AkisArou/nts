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
  /hook has no frame slot %v4.task/);
  assert.throws(() => assertCensusFrameSlots(
    source.replace(hook("%v4.task", 1), hook("%v4.task", 1).replace("i32 0,", "i32 1,")), "llvm"),
  /different entry and exit sites for %v4.task/);
  assert.throws(() => assertCensusFrameSlots(
    source.replace(hook("%v4.task", 0), "br label %b2"), "llvm"),
  /block frame hooks bypass a return/);
});

test("LLVM rejects an alloca the frame-slot owner did not issue", () => {
  const storage = "ptrtoint (ptr getelementptr ({ i32, i64 }, ptr null, i32 1) to i64)";
  const hook = (entering: number, bytes = storage) =>
    `call void @nts_census_frame(ptr %v8.arg5.storage, i32 0, i64 ${bytes}, i32 ${entering})`;
  const owned = `define double @run_5(double %v0) nounwind {
b0:
  %v8.arg5.storage = alloca { i32, i64 }, align 8
  ${hook(1)}
  %census.scope = call i64 @nts_census_site(i64 0)
  store { i32, i64 } %v6, ptr %v8.arg5.storage, align 8
  %v8 = call double @tagged_5(ptr byval({ i32, i64 }) align 8 %v8.arg5.storage)
  ${hook(0)}
  call i64 @nts_census_site(i64 %census.scope)
  ret double %v8
}`;
  assert.equal(assertCensusFrameSlots(owned, "llvm"), 1);
  const byval = "  %v8 = call double @tagged_5(ptr byval({ i32, i64 }) align 8 %v8.arg5.storage)";
  const earlyExit = owned.replace(`${byval}\n  ${hook(0)}`, `  ${hook(0)}\n${byval}`);
  assert.notEqual(earlyExit, owned);
  assert.throws(() => assertCensusFrameSlots(earlyExit, "llvm"), /frame exit hook precedes/);
  // The same copy with neither hook, as emitted before the owner issued it.
  assert.throws(() => assertCensusFrameSlots(owned.replace(`  ${hook(1)}\n`, "").replace(`  ${hook(0)}\n`, ""),
    "llvm"), /unowned alloca %v8\.arg5\.storage/);
  // Bytes are the alloca's own type, spelled as it spells it.
  assert.throws(() => assertCensusFrameSlots(owned.replaceAll(storage, "16"), "llvm"),
    /wrong size for %v8\.arg5\.storage/);
  const array = owned.replaceAll("alloca { i32, i64 }, align 8", "alloca [16 x i8], align 16");
  assert.throws(() => assertCensusFrameSlots(array, "llvm"), /wrong size for %v8\.arg5\.storage/);
  assert.equal(assertCensusFrameSlots(array.replaceAll(storage, "16"), "llvm"), 1);
});

test("LLVM keeps a slot live through a load from its derived address", () => {
  const leave = "call void @nts_census_frame(ptr %slot, i32 0, i64 16, i32 0)";
  const load = "%result = load i64, ptr %address";
  const source = `define i64 @read(i64 %input) {
entry:
  %slot = alloca [16 x i8], align 8
  call void @nts_census_frame(ptr %slot, i32 0, i64 16, i32 1)
  %address = getelementptr i8, ptr %slot, i64 8
  store i64 %input, ptr %address
  ${load}
  ${leave}
  ret i64 %result
}`;
  assert.equal(assertCensusFrameSlots(source, "llvm"), 1);
  assert.throws(() => assertCensusFrameSlots(
    source.replace(`${load}\n  ${leave}`, `${leave}\n  ${load}`), "llvm"),
  /frame exit hook precedes/);
});

test("LLVM accepts an unhooked alloca only as a promotable register", () => {
  const search = `define internal i64 @search(i32 %from, i32 %length) {
entry:
  %at = alloca i32, align 4
  store i32 %from, ptr %at, align 4
  br label %loop
loop:
  %pos = load i32, ptr %at, align 4
  %next = add i32 %pos, 1
  store i32 %next, ptr %at, align 4
  %more = icmp ult i32 %next, %length
  br i1 %more, label %loop, label %done
done:
  ret i64 0
}`;
  assert.equal(assertCensusFrameSlots(search, "llvm"), 0);
  assert.throws(() => assertCensusFrameSlots(
    search.replace("ret i64 0", "call void @keep(ptr %at)\n  ret i64 0"), "llvm"), /unowned alloca %at/);
  assert.throws(() => assertCensusFrameSlots(
    search.replace("load i32, ptr %at", "load i64, ptr %at"), "llvm"), /unowned alloca %at/);
  assert.throws(() => assertCensusFrameSlots(
    search.replace("store i32 %next, ptr %at", "store ptr %at, ptr %at"), "llvm"), /unowned alloca %at/);
  const blockSlot = `define i32 @read(i32 %input) {
entry:
  br label %body
body:
  %slot = alloca i32, align 4
  store i32 %input, ptr %slot
  %result = load i32, ptr %slot
  ret i32 %result
}`;
  assert.throws(() => assertCensusFrameSlots(blockSlot, "llvm"),
    /unowned alloca %slot: outside the entry block/);
});

test("LLVM pairs a slot outside the entry block within its own block", () => {
  const hook = (entering: number) =>
    `call void @nts_census_frame(ptr %h, i32 0, i64 ptrtoint (ptr getelementptr (%hop, ptr null, i32 1) to i64), i32 ${entering})`;
  const adapter = `define internal void @invoke(ptr %block, i32 %a0) {
  %owned = call i1 @nts_is_owner_thread()
  br i1 %owned, label %here, label %carry
carry:
  %h = alloca %hop
  ${hook(1)}
  store i32 %a0, ptr %h
  call void @nts_block_carry(ptr %block, ptr %h)
  ${hook(0)}
  ret void
here:
  call void @run(i32 %a0)
  ret void
}`;
  assert.equal(assertCensusFrameSlots(adapter, "llvm"), 1);
  assert.throws(() => assertCensusFrameSlots(adapter.replace(`  ${hook(0)}\n`, ""), "llvm"),
    /unpaired frame slots at return/);
});
