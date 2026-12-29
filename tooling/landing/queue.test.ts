import {fixtureEnvironment} from "../gate/test-environment.ts";
// The durable landing queue and its owner lock.
//
//   node --test tooling/landing/queue.test.ts
import { test, type TestContext } from "node:test";
import assert from "node:assert/strict";
import childProcess, { spawnSync } from "node:child_process";
import { syncBuiltinESMExports } from "node:module";
import fs, { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { acquire, holder, withLock } from "./lock.ts";
import { liveQueueEffects, Queue, serviceRunning, submit, withdrawChange } from "./queue.ts";
import { lastReleaseWake } from "./release-wake.ts";
import { fileLockDeadline, lockFileSync } from "../differential/file-lock.ts";
import {WithdrawalRequested,WithdrawalWatch} from './withdrawal-watch.ts';
import { scratchRepo } from "./scratch-repo.ts";
import { landingQueue, submitTo } from "../full-check/queue.ts";

const home = (t: { after: (f: () => void) => void }) => {
  const dir = mkdtempSync(join(process.env.TMPDIR ?? tmpdir(), "landing-queue-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
};
const sha = (c: string) => c.repeat(40);

test("changes are checked in the order they were queued, and a revert goes first", t => {
  const q = new Queue(home(t));
  const a = q.submit(sha("a"), { branch: "task/a" });
  const b = q.submit(sha("b"), { branch: "task/b" });
  const revert = q.submit(sha("c"), { first: true, by: "full-check", note: "revert of bbbbbbbbbbbb" });
  assert.deepEqual(q.waiting().map(e => e.id), [revert.id, a.id, b.id]);
  // The queue is its files: a new process reads the same order.
  assert.deepEqual(new Queue(q.home).waiting().map(e => e.id), [revert.id, a.id, b.id]);
  const taken = q.take()!;
  assert.equal(taken.id, revert.id);
  assert.equal(q.checking()?.id, revert.id);
  assert.deepEqual(q.waiting().map(e => e.id), [a.id, b.id]);
  assert.throws(() => q.submit("main"), /full commit id/);
});

test("a change waits for the one it lands after, and holds nobody up", t => {
  const q = new Queue(home(t));
  const a = q.submit(sha("a")), b = q.submit(sha("b"), { after: sha("a") }), c = q.submit(sha("c"), { after: sha("b") }), free = q.submit(sha("d"));
  q.answer(q.take()!, { state: "held", message: "its check did not finish" });
  assert.equal(q.take()!.id, free.id, "the change behind them does not wait");
  assert.equal(q.join(), null, "nor do they join a landing without the one they name");
  q.answer(q.checking()!, { state: "landed", message: "LANDED" });
  assert.equal(q.take(), null);
  // A refused start is outstanding only while there is work for a service.
  q.serviceRefused("the fixture has none");
  assert.equal(q.startFailure(), null, "nothing here is for a service to do");
  q.retry(a.id);
  assert.ok(q.startFailure(), "now there is");
  assert.equal(q.take()!.id, a.id);
  assert.deepEqual([q.join()?.id, q.join()?.id], [b.id, c.id], "one landing may hold all three, in order");
  q.requeue();
  q.answer(q.take()!, { state: "landed", message: "LANDED" });
  assert.equal(q.take()!.id, b.id, "and so may one after another");
});

test("a refused or withdrawn change ends each one behind it by name", t => {
  const q = new Queue(home(t)), says: string[] = [];
  const a = q.submit(sha("a")), b = q.submit(sha("b"), { after: sha("a") }), c = q.submit(sha("c"), { after: sha("b") }), free = q.submit(sha("d"));
  q.answer(q.take()!, { state: "refused", message: "red: tests FAIL" });
  assert.deepEqual(q.endFollowers().map(result => [result.id, result.state, result.message]), [
    [b.id, "withdrawn", `withdrawn: it lands after ${a.id}, which was refused: red: tests FAIL`],
    [c.id, "withdrawn", `withdrawn: it lands after ${b.id}, which was withdrawn: withdrawn: it lands after ${a.id}, which was refused: red: tests FAIL`],
  ]);
  assert.deepEqual(q.waiting().map(entry => entry.id), [free.id]);
  const late = q.submit(sha("e"), { after: sha("a") });
  assert.deepEqual(q.endFollowers().map(result => result.id), [late.id], "also when it ended before the submission");
  const e = q.submit(sha("e"), { after: sha("d") });
  assert.equal(withdrawChange(q, free.id, line => says.push(line)), 0);
  assert.equal(q.result(e.id)?.state, "withdrawn");
  assert.match(says.join("\n"), /^e{12} withdrawn: it lands after /m);
});

test("a change behind one the queue lost is ended by name, and one it cannot read is not lost", t => {
  const q = new Queue(home(t));
  const a = q.submit(sha("a")), b = q.submit(sha("b"), { after: sha("a") });
  q.serviceRefused("the fixture has none");
  const [file] = readdirSync(join(q.home, "queue")).filter(name => name.endsWith(`${a.id}.json`)), path = join(q.home, "queue", file!);
  const written = readFileSync(path, "utf8");
  writeFileSync(path, "{");
  assert.deepEqual([q.turn(b), q.endFollowers()], ["waits", []], "its file is still there");
  writeFileSync(path, written);
  // Held, then its entry and its answer lost in turn: neither may leave the next one waiting.
  q.answer(q.take()!, { state: "held", message: "its check did not finish" });
  assert.deepEqual([q.turn(b), q.startFailure()], ["waits", null]);
  rmSync(join(q.home, "held", `${a.id}.json`));
  assert.ok(q.startFailure(), "there is work for a service: to say so");
  rmSync(join(q.home, "results", `${a.id}.json`));
  assert.ok(q.startFailure());
  assert.deepEqual(q.endFollowers().map(result => [result.id, result.state, result.message]),
    [[b.id, "withdrawn", `withdrawn: it lands after ${a.id}, which the queue no longer has: submit both again`]]);
  assert.deepEqual(q.waiting(), []);
});

test("a change lands after a queued or landed one, never after one the queue does not know", t => {
  const q = new Queue(home(t));
  assert.throws(() => q.submit(sha("b"), { after: sha("a") }), /^Error: a{12} is neither queued nor landed/);
  assert.deepEqual(q.waiting(), []);
  q.submit(sha("a"));
  q.answer(q.take()!, { state: "landed", message: "LANDED" });
  const b = q.submit(sha("b"), { after: sha("a") });
  assert.equal(q.take()!.id, b.id);
});

test("submitting a commit again gives back the entry it waits under, until that one is withdrawn", t => {
  const dir = home(t), q = new Queue(dir), again = { same: true } as const;
  q.submit(sha("a"));
  const b = q.submit(sha("b"), { ...again, after: sha("a") });
  assert.equal(new Queue(dir).submit(sha("b"), { ...again, after: sha("a") }).id, b.id, "waiting");
  q.answer(q.take()!, { state: "landed", message: "LANDED" });
  q.take();
  assert.equal(q.submit(sha("b"), again).id, b.id, "being checked");
  q.answer(q.checking()!, { state: "held", message: "held" });
  assert.equal(q.submit(sha("b"), again).id, b.id, "held");
  q.retry(b.id);
  q.take();
  assert.equal(q.withdraw(b.id), "requested");
  const fresh = q.submit(sha("b"), again);
  assert.notEqual(fresh.id, b.id, "one on its way out answers for nobody else");
  assert.notEqual(q.submit(sha("b")).id, fresh.id, "the full check's own submissions keep an entry each");
});

test("durable revert actions keep one queue entry and one cancellation request across replay", t => {
  const dir = home(t), options = { first: true, by: "full-check" }, commit = sha("c");
  const q = new Queue(dir), entry = q.submitOnce(commit, options)!;
  assert.equal(new Queue(dir).submitOnce(commit, options), null, "queued");
  assert.equal(q.take()?.id, entry.id);
  assert.equal(new Queue(dir).submitOnce(commit, options), null, "checking");
  assert.equal(q.withdraw(commit, { once: true }), "requested");
  const marker = q.withdrawalMarker(entry.id);
  assert.ok(marker);
  assert.equal(new Queue(dir).withdraw(commit, { once: true }), "requested");
  assert.equal(q.withdrawalMarker(entry.id), marker);
  q.answer(q.checking()!, { state: "withdrawn", message: "stopped" });
  assert.equal(new Queue(dir).withdraw(commit, { once: true }), "withdrawn");
  assert.equal(new Queue(dir).submitOnce(commit, options), null, "answered");
  assert.deepEqual(q.waiting(), []);
  assert.deepEqual(q.results().map(row => row.id), [entry.id]);
});

test("an answer is durable before the change leaves checking, and a crash puts it back in front", t => {
  const q = new Queue(home(t));
  const a = q.submit(sha("a")), b = q.submit(sha("b"));
  q.take();
  q.update({ base: sha("0"), tip: sha("1"), phase: "landing" });
  assert.equal(q.checking()?.phase, "landing");
  // The service died here: restart puts the change back ahead of the others.
  const [again] = q.requeue();
  assert.equal(again!.id, a.id);
  assert.equal(q.checking(), null);
  assert.deepEqual(q.waiting().map(e => e.id), [a.id, b.id]);
  const taken = q.take()!;
  const result = q.answer(taken, { state: "refused", message: "tests FAIL", run: "/runs/x" });
  assert.equal(q.checking(), null);
  assert.equal(q.result(a.id)?.state, "refused");
  assert.equal(result.message, "tests FAIL");
  assert.deepEqual(q.results().map(r => r.id), [a.id]);
});

test("a held change waits aside until it is retried, at the front", t => {
  const q = new Queue(home(t));
  const a = q.submit(sha("a")), b = q.submit(sha("b"));
  q.answer(q.take()!, { state: "held", message: "tooling: hung" });
  assert.deepEqual(q.held().map(e => e.id), [a.id]);
  assert.deepEqual(q.waiting().map(e => e.id), [b.id]);
  q.retry(a.id);
  assert.deepEqual(q.held(), []);
  assert.deepEqual(q.waiting().map(e => e.id), [a.id, b.id]);
  assert.throws(() => q.retry(a.id), /no held change/);
});

test("a reserved ID submits once independently of another entry for the same SHA", t => {
  const queue = new Queue(home(t)), commit = sha("a"), foreign = queue.submit(commit);
  const id = `${commit.slice(0, 12)}-abacabad`;
  assert.equal(queue.answerFor(id), null);
  const owned = queue.submitOnce(commit, { id, first: true })!;
  assert.equal(owned.id, id);
  assert.equal(queue.submitOnce(commit, { id, first: true }), null);
  assert.deepEqual(queue.waiting().map(entry => entry.id), [id, foreign.id]);
  const held = queue.answer(queue.take()!, { state: "held", message: "ordinary hold" });
  assert.deepEqual(queue.answerFor(id), held);
  assert.equal(queue.answerFor(foreign.id), "waiting");
  assert.equal(queue.submitOnce(commit, { id }), null);
});

test("the before-enqueue write cannot reenter the queue and a failure leaves nothing published", t => {
  const queue = new Queue(home(t)), commit = sha("a"), id = `${commit.slice(0, 12)}-abacabad`;
  for (const access of [() => queue.waiting(), () => new Queue(queue.home).submit(sha("b"))]) {
    assert.throws(() => queue.submitOnce(commit, { id, beforeEnqueue: () => { access(); } }),
      /before-enqueue callback cannot access/);
    assert.deepEqual(queue.waiting(), []);
  }
  const fault = Error("controller state write failed");
  assert.throws(() => queue.submitOnce(commit, { id, beforeEnqueue: () => { throw fault; } }), error => error === fault);
  assert.equal(queue.answerFor(id), null);
  assert.deepEqual(queue.waiting(), []);
  assert.equal(new Queue(queue.home).submitOnce(commit, { id })?.id, id);
});

test("SHA observation prefers live waits and holds over terminal results from duplicates", t => {
  const queue = new Queue(home(t)), commit = sha("a");
  const first = queue.submit(commit);
  const ordinary = queue.answer(queue.take()!, { state: "held", message: "ordinary hold" });
  const second = queue.submit(commit);
  assert.equal(queue.answerFor(commit), "waiting");
  queue.answer(queue.take()!, { state: "held", message: "disk hold",
    diskHold: { target: queue.home, mount: queue.home, freeBytes: 1, floorBytes: 2 } });
  assert.equal(queue.answerFor(commit), "waiting");
  assert.deepEqual(queue.answerFor(first.id), ordinary);
  assert.equal(queue.withdraw(second.id), "withdrawn");
  assert.deepEqual(queue.answerFor(commit), ordinary);
  assert.equal(queue.answerFor(commit, { liveOnly: true, excluding: first.id }), null);
});

test("a held withdrawal requires the exact receipt and records its ownership once", t => {
  const queue = new Queue(home(t)), entry = queue.submit(sha("a"));
  const hold = () => queue.answer(queue.take()!, { state: "held", message: "ordinary hold" });
  const first = hold(), stale = { id: first.id, answerNonce: first.answerNonce! };
  queue.retry(entry.id);
  assert.equal(queue.withdraw(entry.sha, { held: stale }), "unknown");
  queue.take();
  assert.equal(queue.withdraw(entry.sha, { held: stale }), "unknown");
  assert.equal(queue.withdrawRequested(entry.id), false);
  const current = queue.answer(queue.checking()!, { state: "held", message: "different hold" });
  assert.equal(queue.withdraw(entry.sha, { held: stale }), "unknown");
  const options = { held: { id: current.id, answerNonce: current.answerNonce! } };
  assert.equal(queue.withdraw(entry.sha, options), "withdrawn");
  const receipt = queue.result(entry.id);
  assert.equal(receipt?.withdrawnHold, current.answerNonce);
  assert.equal(queue.withdraw(entry.sha, options), "withdrawn");
  assert.deepEqual(queue.result(entry.id), receipt);
  const other = queue.submit(sha("b"));
  const external = hold();
  assert.equal(queue.withdraw(other.id), "withdrawn");
  assert.equal(queue.withdraw(other.id, { held: { id: other.id, answerNonce: external.answerNonce! } }), "unknown");
  assert.equal(queue.result(other.id)?.withdrawnHold, undefined);
});

test("queue timing survives restart and retry under the same id", t => {
  const clock = t.mock.timers;
  const time = (seconds: number) => new Date(Date.UTC(2026, 10, 27, 12, 0, seconds)).toISOString();
  clock.enable({ apis: ["Date"], now: Date.parse(time(0)) });
  const q = new Queue(home(t));
  const entry = q.submit(sha("a"));
  clock.setTime(Date.parse(time(1)));
  const checked = q.take()!;
  assert.equal(checked.first_checking_at, time(1));
  // A checking record from before the first-checking field still owns its start.
  const legacy = { ...checked };
  delete legacy.first_checking_at;
  writeFileSync(join(q.home, "checking.json"), JSON.stringify(legacy));
  clock.setTime(Date.parse(time(2)));
  q.update({ run: "/runs/first", selected_at: time(2) });
  assert.equal(q.requeue()[0]?.first_checking_at, time(1));
  clock.setTime(Date.parse(time(3)));
  assert.equal(q.take()?.started_at, time(3));
  const held = q.answer(entry, { state: "held", message: "awaiting retry" });
  assert.equal(held.id, entry.id);
  assert.equal(held.submitted_at, time(0));
  assert.equal(held.first_checking_at, time(1));
  assert.equal(held.selected_at, time(2));

  const first = q.submit(sha("b"), { first: true });
  clock.setTime(Date.parse(time(4)));
  q.retry(entry.id);
  assert.deepEqual(q.waiting().map(row => row.id), [first.id, entry.id]);
  assert.equal(q.withdraw(first.id), "withdrawn");
  clock.setTime(Date.parse(time(5)));
  assert.equal(q.take()?.first_checking_at, time(1));
  q.update({ run: "/runs/retry", selected_at: time(5) });
  q.answer(entry, { state: "landed", message: "landed" });
  const landed = new Queue(q.home).result(entry.id)!;
  assert.equal(landed.id, entry.id);
  assert.equal(landed.submitted_at, time(0));
  assert.equal(landed.first_checking_at, time(1));
  assert.equal(landed.selected_at, time(5));
});

test('disk readiness restores its original key and cannot resurrect a newer answer',t=>{
  const q=new Queue(home(t)),entry=q.submit(sha('a')),later=q.submit(sha('b'));
  const disk={target:join(q.home,'target'),freeBytes:0,floorBytes:40*2**30,mount:'/'};
  const held=q.answer(q.take()!,{state:'held',message:'disk',diskHold:disk});
  assert.equal(q.retryDiskReady(entry.id,'different answer'),null);
  const restored = q.retryDiskReady(entry.id,held.answerNonce!);
  assert.equal(restored?.submitted_at,entry.submitted_at);
  assert.equal(restored?.first_checking_at,held.first_checking_at);
  assert.deepEqual(q.waiting().map(row=>row.id),[entry.id,later.id]);assert.equal(q.retryDiskReady(entry.id,held.answerNonce!),null);
  q.answer(q.take()!,{state:'held',message:'disk again',diskHold:disk});
  // A durable request can arrive just before the drained result is published.
  writeFileSync(join(q.home,'withdraw',entry.id),JSON.stringify({version:1,at:'fixture',request:'before-held'}));
  assert.equal(q.withdraw(entry.id),'withdrawn');assert.equal(q.retryDiskReady(entry.id,q.result(entry.id)!.answerNonce!),null);
  assert.equal(q.withdrawRequested(entry.id),false);assert.deepEqual(q.held(),[]);
});

test('a same-timestamp newer disk answer cannot reuse an old readiness observation',t=>{
  const original=Date.prototype.toISOString;Date.prototype.toISOString=()=> '2026-11-16T00:00:00.000Z';
  try{
    const q=new Queue(home(t)),entry=q.submit(sha('a'));
    const disk={target:join(q.home,'target'),freeBytes:0,floorBytes:40*2**30,mount:'/'};
    const old=q.answer(q.take()!,{state:'held',message:'first shortage',diskHold:disk});
    q.retry(entry.id);
    const newer=q.answer(q.take()!,{state:'held',message:'new shortage',diskHold:{...disk,freeBytes:1}});
    assert.equal(newer.at,old.at);assert.notEqual(newer.answerNonce,old.answerNonce);
    assert.equal(q.retryDiskReady(entry.id,old.answerNonce!),null);
    assert.equal(q.result(entry.id)?.message,'new shortage');assert.equal(q.held().length,1);assert.deepEqual(q.waiting(),[]);
    assert.ok(q.retryDiskReady(entry.id,newer.answerNonce!));assert.equal(q.held().length,0);
  }finally{Date.prototype.toISOString=original;}
});

test("a withdrawal answers a waiting change at once and the one being checked when its check ends", t => {
  const q = new Queue(home(t));
  const a = q.submit(sha("a")), b = q.submit(sha("b"));
  q.take();
  assert.equal(q.withdraw(sha("a").slice(0, 12)), "requested");
  assert.ok(q.withdrawRequested(a.id));
  assert.equal(q.withdraw(b.id), "withdrawn");
  const withdrawn = q.result(b.id)!;
  assert.equal(withdrawn.state, "withdrawn");
  assert.equal(withdrawn.submitted_at, b.submitted_at);
  assert.equal(withdrawn.first_checking_at, null);
  assert.equal(withdrawn.selected_at, null);
  assert.deepEqual(q.waiting(), []);
  assert.equal(q.withdraw("nothing"), "unknown");
  q.answer(q.checking()!, { state: "withdrawn", message: "withdrawn while it was checked" });
  assert.equal(q.withdrawRequested(a.id), false);
});

test("the status says what the service does, and since when", t => {
  const q = new Queue(home(t));
  assert.equal(q.status().state, "idle");
  q.setStatus({ state: "held", id: "x", message: "memory: 9.0 GB" });
  const since = q.status().since;
  q.setStatus({ state: "held", id: "x", message: "memory: 10.0 GB" });
  assert.equal(q.status().since, since, "the same hold keeps its start");
  assert.equal(q.status().message, "memory: 10.0 GB");
});

test('the withdrawal watch sees both an existing marker and a later request, without aborting another entry',async t=>{
  const q=new Queue(home(t)),a=q.submit(sha('a')),b=q.submit(sha('b'));
  q.take();q.withdraw(a.id);
  const watcher=new WithdrawalWatch(q);t.after(()=>watcher.close());
  const first=watcher.entry(a.id),other=watcher.entry(b.id);
  assert.equal(first.signal.aborted,true);
  assert.ok(first.signal.reason instanceof WithdrawalRequested);
  first.close();
  q.answer(a,{state:'withdrawn',message:'drained'});q.take();
  const aborted=new Promise<void>(resolve=>other.signal.addEventListener('abort',()=>resolve(),{once:true}));
  q.withdraw(b.id);await aborted;
  assert.ok(other.signal.reason instanceof WithdrawalRequested);
  assert.equal(q.withdraw(b.id),'requested');
  other.close();
});

test('withdrawal and publication have one irreversible transition',t=>{
  const q=new Queue(home(t)),a=q.submit(sha('a'));q.take();
  q.withdraw(a.id);
  assert.deepEqual(q.publish(a.id,()=>{throw Error('must not advance main');}),{withdrawn:true});
  q.answer(a,{state:'withdrawn',message:'drained'});
  const b=q.submit(sha('b'));q.take();
  assert.deepEqual(q.publish(b.id,()=>({ok:false,moved:sha('c')})),{withdrawn:false,result:{ok:false,moved:sha('c')}});
  assert.equal(q.checking()?.phase,'checking');
  assert.deepEqual(q.publish(b.id,()=>({ok:true})),{withdrawn:false,result:{ok:true}});
  assert.equal(q.withdraw(b.id),'too-late');
  assert.equal(q.withdrawRequested(b.id),false);
  q.answer(b,{state:'landed',message:'landed'});
  assert.equal(q.withdraw(b.id),'too-late');
});

test('an unproved cancellation remains held with its request and cannot be retried or answered withdrawn by a repeat',t=>{
  const q=new Queue(home(t)),a=q.submit(sha('a'));q.take();q.withdraw(a.id);
  q.answer(a,{state:'held',message:'scope drain unproved'});
  assert.equal(q.withdrawRequested(a.id),true);
  assert.equal(q.withdraw(a.id),'requested');
  assert.equal(q.result(a.id)?.state,'held');
  assert.throws(()=>q.retry(a.id),/has not drained/);
});

test('withdrawal watch setup refuses before any entry is taken if its directory is missing',t=>{
  const q=new Queue(home(t)),a=q.submit(sha('a'));
  rmSync(join(q.home,'withdraw'),{recursive:true});
  assert.throws(()=>new WithdrawalWatch(q),/landing withdrawal watcher could not start.*withdraw/);
  assert.deepEqual(q.waiting().map(entry=>entry.id),[a.id]);assert.equal(q.checking(),null);
});

test("submit, as the full check calls it, puts a revert first and starts no second service", t => {
  const s = scratchRepo(t, "landing-submit");
  const home = join(s.dir, "landing");
  const q = new Queue(home);
  const waiting = q.submit(s.git(["rev-parse", "HEAD"]), { branch: "fix/a" });
  const revert = s.commit({ "docs/workflow.md": "reverted\n" }, "Revert \"something\"");
  const lock = acquire(join(home, "serve.lock"))!; // a service is draining
  t.after(() => lock.release());
  const { entry } = submit("HEAD", { first: true, note: `revert of ${"f".repeat(12)}`, root: s.root, home });
  assert.equal(entry.sha, revert);
  assert.equal(entry.by, "full-check");
  assert.deepEqual(q.waiting().map(e => e.id), [entry.id, waiting.id]);
  assert.ok(serviceRunning(home));
  assert.deepEqual(q.reconcileService(s.root), { state: "ready", message: "running" });
});

type ManagerAnswer = { status?: number; stdout?: string; stderr?: string };
function observeManager(t: TestContext, query: () => ManagerAnswer, launch: (args: string[]) => ManagerAnswer) {
  const spawn = childProcess.spawnSync;
  t.mock.method(childProcess, "spawnSync", (command: string, args: string[], options: object) => {
    if (command !== "systemctl" && command !== "systemd-run") return spawn(command, args, options);
    const outcome = command === "systemctl" ? query() : args[0] === "--version" ? {} : launch(args);
    return { status: 0, stdout: "", stderr: "", signal: null, ...outcome };
  });
  syncBuiltinESMExports();
  t.after(() => { t.mock.restoreAll(); syncBuiltinESMExports(); });
}

test("a service that refuses to start tells everyone who waits on it, and is not started again at once", t => {
  const dir = home(t);
  let time = Date.parse("2026-12-03T00:00:00Z"), launched = 0;
  const q = new Queue(dir, { ...liveQueueEffects, now: () => new Date(time).toISOString() });
  q.submit(sha("a"));
  observeManager(t, () => ({ stdout: "inactive" }), () => { launched++; return { status: 0 }; });
  assert.deepEqual(q.reconcileService(dir), { state: "ready", message: "started nts-landing-check" });
  q.serviceRefused("record.json cannot be read");
  assert.match(q.startFailure()!.message, /^nts-landing-check refused to start: record\.json cannot be read$/);
  time += 59_999;
  assert.deepEqual(q.reconcileService(dir), { state: "failed",
    message: "nts-landing-check refused to start: record.json cannot be read; next start attempt from 2026-12-03T00:01:00.000Z" });
  assert.equal(launched, 1);
  time += 1;
  assert.equal(q.reconcileService(dir)?.state, "ready");
  assert.equal(launched, 2);
});

test("start failures back off across queue readers, cap at one minute, and reset on success", t => {
  const dir = home(t);
  const start = Date.parse("2026-12-03T00:00:00Z");
  let time = start, active = "inactive", failing = true;
  const attempts: number[] = [];
  const effects = { ...liveQueueEffects, now: () => new Date(time).toISOString() };
  const q = new Queue(dir, effects);
  const entry = q.submit(sha("a"));
  observeManager(t, () => ({ stdout: active }), () => {
    attempts.push(time - start);
    if (failing) return { status: 1, stderr: "Failed to start transient service unit: Connection reset by peer" };
    active = "activating";
    return { status: 0 };
  });

  for (let seconds = 0; seconds < 196; seconds++) {
    time = start + seconds * 1_000;
    new Queue(dir, effects).reconcileService(dir);
  }
  assert.deepEqual(attempts, [0, 5_000, 15_000, 35_000, 75_000, 135_000, 195_000]);
  assert.match(q.startFailure()?.message ?? "", /could not start nts-landing-check: .*Connection reset by peer/);
  assert.equal(q.startFailure()?.retryAt, new Date(start + 255_000).toISOString());
  time = start + 255_000;
  failing = false;
  assert.deepEqual(q.reconcileService(dir), { state: "ready", message: "started nts-landing-check" });
  assert.equal(q.startFailure(), null);
  assert.deepEqual(q.reconcileService(dir), { state: "ready", message: "starting" });
  active = "active";
  assert.deepEqual(q.reconcileService(dir), { state: "ready", message: "running" });
  assert.equal(attempts.length, 8);

  active = "inactive";
  failing = true;
  time += 1_000;
  q.reconcileService(dir);
  assert.equal(q.startFailure()?.retryAt, new Date(time + 5_000).toISOString());
  assert.deepEqual(q.waiting().map(e => e.id), [entry.id]);
  assert.equal(q.withdraw(entry.id), "withdrawn");
  assert.equal(q.startFailure(), null, "an empty queue has no outstanding startup failure");
  time += 60_000;
  assert.equal(q.reconcileService(dir), null);
  assert.equal(attempts.length, 9);
});

for (const collision of ["already exists", "already loaded"]) test(`a legacy launcher racing the start is ${collision}`, t => {
  const dir = home(t), queue = new Queue(dir);
  const entry = queue.submit(sha("a"));
  let state = "inactive", attempts = 0;
  observeManager(t, () => ({ stdout: state }), () => {
    attempts++;
    state = "activating"; // The old launcher wins between the query and this start.
    return { status: 1, stderr: `Failed to start transient service unit: Unit nts-landing-check.service ${collision}` };
  });
  assert.deepEqual(queue.reconcileService(dir), { state: "ready", message: "starting" });
  assert.equal(queue.startFailure(), null);
  assert.deepEqual(queue.reconcileService(dir), { state: "ready", message: "starting" });
  assert.equal(attempts, 1);
  assert.equal(queue.waiting()[0]?.id, entry.id);
});

// 2026-12-13: tooling from a historical commit raised the landing's runtime
// MemoryLow with no landing running; nothing released it until the next landing.
test("a wake to release starts the idle service on an empty queue, and concurrent wakes make one start", t => {
  const dir = home(t), queue = new Queue(dir), by = { pid: 1, what: "an agent's build" };
  let state = "inactive", launches = 0;
  observeManager(t, () => ({ stdout: state }), () => { launches++; state = "activating"; return { status: 0 }; });
  assert.equal(queue.reconcileService(dir), null, "an empty queue needs no service of its own");

  // Another launcher holds the attempt: this wake leaves it to that one.
  const launcher = lockFileSync(join(dir, "service-launch.lock"), "a concurrent wake", fileLockDeadline())!;
  assert.equal(new Queue(dir).wakeToRelease(by, dir), null);
  assert.equal(lastReleaseWake(dir)?.outcome, "another launcher holds the attempt");
  launcher.release();

  assert.deepEqual(new Queue(dir).wakeToRelease(by, dir), { state: "ready", message: "started nts-landing-check" });
  assert.deepEqual(new Queue(dir).wakeToRelease(by, dir), { state: "ready", message: "starting" }, "the unit is activating");
  assert.equal(launches, 1, "one start for every wake");
  const wake = lastReleaseWake(dir)!;
  assert.deepEqual([wake.by, wake.outcome], [by, "ready: starting"]);
  assert.ok(Date.parse(wake.at) > 0);
  assert.deepEqual(JSON.parse(readFileSync(join(dir, "service-start.json"), "utf8")).failure, null);
});

test("a wake while the service runs starts nothing; the same wake with the service gone starts it", t => {
  const dir = home(t), by = { pid: 1, what: "an agent's build" };
  let launches = 0;
  observeManager(t, () => ({ stdout: "inactive" }), () => { launches++; return { status: 0 }; });
  // The service holds the queue (it may raise before its checking entry exists).
  const serving = acquire(join(dir, "serve.lock"))!;
  assert.deepEqual(new Queue(dir).wakeToRelease(by, dir), { state: "ready", message: "running" });
  assert.equal(launches, 0);
  serving.release();
  assert.deepEqual(new Queue(dir).wakeToRelease(by, dir), { state: "ready", message: "started nts-landing-check" });
  assert.equal(launches, 1);
});

test("a lost ActiveState reply retries the read before making one start", t => {
  const dir = home(t), queue = new Queue(dir);
  queue.submit(sha("a"));
  let queries = 0, attempts = 0;
  observeManager(t, () => ++queries === 1
    ? { status: 1, stderr: "Failed to get properties: Connection reset by peer" }
    : { stdout: "inactive" }, () => { attempts++; return { status: 0 }; });
  assert.deepEqual(queue.reconcileService(dir), { state: "ready", message: "started nts-landing-check" });
  assert.deepEqual([queries, attempts], [2, 1]);
  assert.equal(queue.startFailure(), null);
});

for (const fault of ["launch lock", "receipt temporary"]) test(`ENOSPC at the ${fault} preserves accepted submissions`, async t => {
  const s = scratchRepo(t, "accepted-before-start"), dir = join(s.dir, "landing");
  const queue = new Queue(dir);
  observeManager(t, () => ({ stdout: "inactive" }), () => ({ status: 1, stderr: "fixture manager refused" }));
  const open = fs.openSync;
  t.mock.method(fs, "openSync", (path: Parameters<typeof open>[0], flags: Parameters<typeof open>[1], mode?: Parameters<typeof open>[2]) => {
    const refused = fault === "launch lock" ? path === join(dir, "service-launch.lock")
      : flags === "wx" && typeof path === "string" && path.startsWith(join(dir, "service-start.json."));
    if (refused) throw Object.assign(Error(`ENOSPC: fixture ${fault}`), { code: "ENOSPC" });
    return open(path, flags, mode);
  });
  syncBuiltinESMExports();

  const { entry, service } = submit("HEAD", { root: s.root, home: dir });
  assert.deepEqual(service, { state: "failed", message: `could not reconcile nts-landing-check: ENOSPC: fixture ${fault}` });
  assert.deepEqual(queue.waiting().map(item => item.id), [entry.id]);
  const next = s.commit({ "results/next.tsv": "next\n" }, "next records");
  const landing = landingQueue({ root: s.root, home: dir });
  const warnings: string[] = [];
  t.mock.method(console, "warn", (message: string) => warnings.push(message));
  const result = await submitTo(landing, next, { once: true });
  assert.deepEqual(result, { submitted: true, line: `submitted ${next} to the landing queue` });
  assert.deepEqual(warnings, [`landing service for ${queue.waiting().find(item => item.sha === next)?.id}: ${service?.message}`]);
  const waiting = queue.waiting().map(item => item.id);
  assert.equal(waiting.length, 2);
  const replay = await submitTo(landing, next, { once: true });
  assert.deepEqual(replay, { submitted: true, line: `the landing queue already knows ${next}` });
  assert.equal(warnings.at(-1), `landing service for ${next}: ${service?.message}`);
  assert.deepEqual(queue.waiting().map(item => item.id), waiting);
});

test("one owner holds the lock; a dead owner's lock is taken over", t => {
  const dir = home(t), path = join(dir, "serve.lock");
  const lock = acquire(path)!;
  assert.ok(lock);
  assert.equal(holder(path), process.pid);
  assert.equal(acquire(path), null, "held by a live process");
  lock.release();
  assert.equal(existsSync(path), false);
  // A process that held it and exited.
  const child = spawnSync(process.execPath, ["--input-type=module", "-e",
    `import {acquire} from ${JSON.stringify(new URL("./lock.ts", import.meta.url).href)}; acquire(${JSON.stringify(path)});`], {env:fixtureEnvironment(t)});
  assert.equal(child.status, 0, child.stderr?.toString());
  assert.ok(existsSync(path) && readFileSync(path, "utf8").includes(` ${child.pid} `));
  assert.equal(holder(path), null);
  const taken = acquire(path);
  assert.ok(taken, "the dead owner's lock is taken over");
  taken!.release();
  writeFileSync(path, "garbage\n");
  assert.throws(()=>withLock(path,()=>true),/malformed owner bytes.*garbage.*confirm.*remove this file/);
  assert.equal(readFileSync(path,'utf8'),'garbage\n','corruption is not a dead owner');
});


test("future queue state refuses reads, transitions and deletions byte for byte",t=>{
  const q=new Queue(home(t)),entry=q.submit(sha("a"));
  const queued=join(q.home,"queue",readdirSync(join(q.home,"queue"))[0]!);
  const checking=join(q.home,"checking.json"),result=join(q.home,"results",entry.id+".json"),status=join(q.home,"status.json");
  const future='{ "version": 2, "id": "opaque", "extra": true }\n';
  for(const [path,actions] of [
    [queued,[()=>q.waiting(),()=>q.take(),()=>q.withdraw(entry.id)]],
    [checking,[()=>q.checking(),()=>q.update({phase:"landing"}),()=>q.requeue(),()=>q.answer(entry,{state:"refused",message:"old"})]],
    [result,[()=>q.result(entry.id),()=>q.answer(entry,{state:"refused",message:"old"})]],
    [status,[()=>q.status(),()=>q.setStatus({state:"idle"})]],
  ] as const){
    writeFileSync(path,future);
    if(path===checking)assert.equal(existsSync(result),false);
    for(const action of actions){assert.throws(action,/future state version 2/);assert.equal(readFileSync(path,"utf8"),future);}
    if(path===checking)assert.equal(existsSync(result),false,"an incompatible transition publishes no partial result");
    rmSync(path);
  }
  const held=join(q.home,"held",entry.id+".json");writeFileSync(held,future);
  assert.throws(()=>q.retry(entry.id),/future state version 2/);assert.equal(readFileSync(held,"utf8"),future);
});
