import { test as nodeTest, type TestContext } from "node:test";
import assert from "node:assert/strict";
import { AsyncLocalStorage } from "node:async_hooks";
import { EventEmitter } from "node:events";
import { dirname, join } from "node:path";
import { STEP_CPU_MEASURE, GNU_CPU_MEASURE } from "../gate/step-time.ts";
import { fixtureContract } from "../gate/verdict-contract-fixture.ts";
import { assertObservedGroupEmpty, type ProcessGroupBirth } from "../gate/process-group.ts";
import { workerLifecycle, newWorkerTerminal } from "../gate/worker-lifecycle.ts";
import { recordPath } from "../differential/oracle-record-paths.ts";
import { recordsMessage } from "../full-check/records.ts";
import { certifyCandidateGroups } from "./candidate-environment.ts";
import { advanceMain, changedPaths, deleteBranch, hasCommit, isAncestor, landingReplay, pushedMain, pushMain, revParse, treeOf } from "./git.ts";
import { holder } from "./lock.ts";
import { workerPresenceFile } from "./pool-presence.ts";
import { observedPool, observedProcess, NOW, GB } from "./pool-observations-fixture.ts";
import { Queue, withdrawChange, type QueueEffects, type Result } from "./queue.ts";
import { createWithdrawalWatch, WithdrawalWatch } from "./withdrawal-watch.ts";
import { recordLines, recoverLandingCancellation, type Ran, type RunOptions } from "./run.ts";
import { missingCall, observedRun, testReservation } from "./run-observations-fixture.ts";
import { selectionJob } from "./selection-memory.ts";
import { landingCpuMeasure, landingSelection, readLandingCosts, type Selection } from "./selection.ts";
import { describeLandingStatus, statusText } from "./status.ts";
import { drain, machineConfig, ownCode, prune, updateLandingCosts, type Config, type ServiceEffects } from "./service.ts";
import { readLandingVerdict, verdictPath, writeLandingVerdict, type LandingVerdict, type VerdictStore } from "./verdict.ts";

function selection(steps: string[]): Selection {
  return landingSelection({ owed: { steps: [...steps, "integrity"] }, paths: [], catalogue: [...steps, "integrity"],
    table: Object.fromEntries([...steps.map(step => [step, { form: "as-is" as const }]), ["integrity", { form: "after" as const }]]),
    inCorpus: () => false, rows: new Map(), cost: () => ({ cpu: 10, measured: true, source: "test" }), budget: { slots: 24, frontends: 24, seconds: 600 } });
}

/** The landing protection the fixture's line log holds. */
const PROTECTION = 16 * 2 ** 30;

const choice = (steps:string[])=>({selection:selection(steps),kind:"other" as const,interop:null,doctests:null});

function observedService(overrides: Partial<Config> = {}) {
  const fixture = observedPool(2, {}, "/observed-service");
  const { s, p: pool, files, host } = fixture, git = s.gitView;
  s.git(["push","-q","origin","main"]);
  const home = join(s.dir, "landing"), tree = join(s.dir, "landing-tree"), target = join(s.dir, "target");
  let now = NOW, ids = 0, locked = false;
  let emitChanged: (()=>void)|undefined;
  let watcher:EventEmitter|undefined;
  const stamp = () => new Date(now++).toISOString();
  const logs:string[]=[], checked:string[]=[], trace:string[]=[];
  const iso = () => new Date(now).toISOString();
  const queueEffects:QueueEffects={
    mkdir:path=>files.mkdirSync(path,{recursive:true}),
    mutate:(_lock,write)=>write(),
    record(path,value) {
      files.record(path,value);
      const parent=dirname(path);
      if(parent===join(home,"withdraw"))emitChanged?.();
      if(parent===join(home,"results"))trace.push("answer "+(value as Result).state);
    },
    remove:path=>files.rmSync(path,{force:true}), assertWritable:()=>{},
    exists:files.existsSync, read:path=>files.readFileSync(path,"utf8"),
    readJson:<T>(path:string):T|null=>files.existsSync(path)?JSON.parse(files.readFileSync(path,"utf8")) as T:null,
    files:path=>files.existsSync(path)?files.readdirSync(path).filter(name=>name.endsWith(".json")):[],
    now:stamp, uuid:()=>String(++ids).padStart(8,"0"),
  };
  const queue = new Queue(home,queueEffects);
  const store:VerdictStore={
    read:files.readFileSync,timestamp:iso,record(path,_version,value) {
      trace.push("receipt");
      files.mkdirSync(dirname(path),{recursive:true});files.record(path,value);
    },
  };
  const effects:ServiceEffects={
    git:{
      revParse:(_git,ref)=>revParse(git,ref),
      isAncestor:(_git,ancestor,tip)=>isAncestor(git,ancestor,tip),
      hasCommit:(_git,id)=>hasCommit(git,id),
      replay:(_git,base,id,branch,report)=>{
        trace.push("replay");
        return landingReplay(git,base,id,branch,report,(_git,base,id)=>s.rebase(base,id,(commit,path,tip)=>{
          const measured=/^Records-measured-at: ([0-9a-f]{40})$/m.exec(commit.message)?.[1];
          if(!measured||path!==recordPath("tests/programs/changed"))return;
          const source="tests/programs/changed/main.ts";
          return s.snapshot(measured).files.get(source)!==s.snapshot(tip).files.get(source) ? "tests/programs/changed" : undefined;
        }));
      },
      changedPaths:(_git,base,tip)=>changedPaths(git,base,tip),
      treeOf:(_git,tip)=>treeOf(git,tip),
      advance:(_git,base,tip)=>{trace.push("CAS");return advanceMain(git,base,tip);},
      push:(_git,remote)=>{trace.push("push");return pushMain(git,remote);},
      pushed:(_git,remote)=>pushedMain(git,remote),
      deleteBranch:(_git,...args)=>{trace.push("delete branch");return deleteBranch(git,...args);},
      commits:(_config,base,tip)=>s.git(["rev-list","--reverse",base+".."+tip]).split("\n").filter(Boolean),
    },
    queue:asked=>{assert.equal(asked,home);return queue;},
    lock:()=>{
      if(locked)return null;
      locked=true;return {release:()=>{trace.push("unlock");locked=false;}};
    },
    disk:config=>pool.capacity.paced(config.target),
    wallNow:()=>now++,
    waitForDisk:async ms=>missingCall("disk wait "+ms),
    closeRecovered:async()=>missingCall("unobserved recovered cancellation"),
    recordCosts:(_home,ran,kind)=>{updateLandingCosts(new Map(),ran,kind);},
    verdict:(home,input)=>writeLandingVerdict(home,input,store),
    prune:()=>[],
    slices:bytes=>{slices.push(bytes);return [];},
    landingProtection:()=>PROTECTION,
  };
  const release=pool.release.bind(pool);
  pool.release=(...args)=>{trace.push("release tree");return release(...args);};
  const reservations=new Map<string,{what:string;priority:string;held:ReturnType<typeof testReservation>}>();
  // The landing protections the service set on the rank slices, in order (its one writer).
  const slices:number[]=[];
  const runSteps = async (options:RunOptions):Promise<Ran>=>{
    trace.push("check");
    assert.equal(options.acceptedBase,queue.checking()?.base);
    checked.push(options.commit);
    const red = files.existsSync(join(options.tree,"RED"));
    return {state:red?"red":"green",message:red?`tests FAIL; logs ${options.run}`:"green",run:options.run,wall_s:2,pending:[],refresh:[],
      steps:options.steps.map(name=>({name,verdict:red&&name==="tests"?"FAIL":"PASS",cpu:5,cpu_measure:landingCpuMeasure(name),wall:1}))};
  };
  const config:Config={
    home,root:s.root,remote:"origin",tree,target,pool,effects,env:{},
    select:()=>choice(["build","tests","rustfmt"]),
    holdSelection:async tip=>{
      const id="selection-"+tip, job=selectionJob("service",tip,target,{});
      const held=testReservation(id,{release:()=>{reservations.delete(id);}});
      reservations.set(id,{what:job.request.what,priority:job.env.NTS_MEMORY_PRIORITY!,held});
      return held;
    },
    prepare:tip=>{trace.push("prepare");s.checkout(tree,tip,null,true);}, runSteps,
    watchWithdrawals:(queue,onFailure)=>new WithdrawalWatch(queue,onFailure,(_path,changed)=>{
      emitChanged=changed;
      const events=watcher=new EventEmitter();
      return {on:(type,fn)=>events.on(type,fn),close:()=>{emitChanged=undefined;}};
    }),
    log:line=>logs.push(line), ...overrides,
  };
  const task = (branch:string,edits:Record<string,string|null>,{push=true,message=`task ${branch}`}={})=>{
    const tree=pool.take(branch);
    const sha=s.commit(edits,message,tree.path);
    if(push)s.git(["push","-q","origin",branch],tree.path);
    return {tree:tree.path,sha};
  };
  const submit=(branch:string,sha:string,first=false)=>queue.submit(sha,{branch,first});
  return {
    fixture,s,pool,files,host,config,effects,queue,logs,checked,trace,task,submit,reservations,slices,store,runSteps,
    main:s.main,origin:()=>s.remote.get("refs/heads/main"),
    status:(at=now)=>describeLandingStatus(queue,locked?42:null,at,name=>name.startsWith("refs/remotes/")?s.remote.get("refs/heads/main")!:revParse(git,name)),
    watchFault:(error:Error)=>watcher!.emit("error",error),
    locked:()=>locked,
  };
}
type ObservedService=ReturnType<typeof observedService>;
const caseScope=new AsyncLocalStorage<{service?:ObservedService}>();
const test=(title:string,body:(t:TestContext)=>void|Promise<void>)=>nodeTest(title,t=>caseScope.run({},()=>body(t)));
function service(_t:TestContext,overrides:Partial<Config>={}){
  const f=observedService(overrides);caseScope.getStore()!.service=f;return f;
}
const active=()=>caseScope.getStore()!.service!;
const existsSync=(path:string)=>active().files.existsSync(path);
const mkdirSync=(...args:Parameters<ObservedService["files"]["mkdirSync"]>)=>active().files.mkdirSync(...args);
const readFileSync=(path:string,encoding:"utf8")=>active().files.readFileSync(path,encoding);
const writeFileSync=(path:string,text:string)=>active().files.writeFileSync(path,text);

test('a replay names stale oracle fixtures, lands surviving edits, and distinguishes both withdrawals',async t=>{
  for(const other of ['new','absent','on main']){
    const f=service(t),fixture='tests/programs/changed',source=`${fixture}/main.ts`,shard=recordPath(fixture);
    const measured=f.s.commit({[source]:'export function old(){return 1;}\n'},'A: measured fixture');
    const message=recordsMessage({commit:measured,part:'core',main:measured,run:'/runs/core',attempt:1,output:''});
    const {sha:submission}=f.task('records',{[shard]:'measured at A\n',...(other!=='absent'?{'results/other.tsv':'fresh\n'}:{})},{message});
    const base=f.s.commit({
      [source]:'export function old(){return 1;}\nexport function added(){return 2;}\n',
      ...(other==='on main'?{'results/other.tsv':'fresh\n'}:{}),
    },'B: new cases');
    const entry=f.queue.submit(submission,{branch:'records',by:'full-check'});
    await drain(f.config);
    const result=f.queue.result(entry.id)!;
    const keepOther=other==='new';
    assert.equal(result.state,keepOther?'landed':'withdrawn',result.message);
    assert.equal(result.id,entry.id);
    assert.equal(result.submitted_at,entry.submitted_at);
    assert.ok(result.first_checking_at && result.first_checking_at >= entry.submitted_at);
    assert.equal(result.selected_at,keepOther ? new Date(Number(result.run!.split('-').at(-1))).toISOString() : null);
    assert.ok(f.logs.some(line=>line.includes(`left pending: ${fixture}`)),f.logs.join('\n'));
    assert.equal(existsSync(join(f.s.root,shard)),false,'the stale oracle row never reaches main');
    if(keepOther)assert.equal(readFileSync(join(f.s.root,'results/other.tsv'),'utf8'),'fresh\n');
    else{
      assert.equal(f.main(),base,'nothing is left to land');
      const reason=other==='absent'?'all records were dropped':'nothing left after replay';
      assert.equal(result.message,`withdrawn: ${reason}; left pending: ${fixture}`);
      assert.deepEqual(f.checked,[],'an empty submission starts no checks');
    }
  }
});

test('a moved landing base rechecks oracle identity before running the next check',async t=>{
  const f=service(t),fixture='tests/programs/changed',source=`${fixture}/main.ts`,shard=recordPath(fixture);
  const measured=f.s.commit({[source]:'old\n'},'A');
  const message=recordsMessage({commit:measured,part:'core',main:measured,run:'/runs/core',attempt:1,output:''});
  const {sha:submission}=f.task('records',{[shard]:'measurement\n','results/other.tsv':'keep\n'},{message});
  const run=f.config.runSteps;
  let checks=0;
  f.config.runSteps=async options=>{
    checks++;
    assert.equal(existsSync(join(options.tree,shard)),checks===1,'the second check sees only rows still fresh at its base');
    if(checks===1)f.s.commit({[source]:'new cases\n'},'B lands during the check');
    return run(options);
  };
  const entry=f.submit('records',submission);await drain(f.config);
  assert.equal(f.queue.result(entry.id)!.state,'landed');
  assert.equal(checks,2);
  assert.equal(existsSync(join(f.s.root,shard)),false);
  assert.ok(f.logs.some(line=>line.includes(`left pending: ${fixture}`)));
});

test("queued changes land one at a time, each rebased onto the newest main, pushed, its branch deleted and its tree freed", async t => {
  const f = service(t);
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  const b = f.task("fix/b", { "src/b.txt": "b\n" });
  const ea = f.submit("fix/a", a.sha), eb = f.submit("fix/b", b.sha);
  const drained = await drain(f.config);
  assert.equal(drained.state, "drained");
  assert.deepEqual(drained.answered.map(r => r.state), ["landed", "landed"]);
  const ra = f.queue.result(ea.id)!, rb = f.queue.result(eb.id)!;
  assert.equal(ra.id, ea.id);
  assert.equal(ra.submitted_at, ea.submitted_at);
  assert.ok(ra.first_checking_at && ra.first_checking_at >= ea.submitted_at);
  assert.equal(ra.selected_at, new Date(Number(ra.run!.split("-").at(-1))).toISOString());
  assert.equal(ra.tip, a.sha, "a was on main's line: it lands as itself");
  assert.notEqual(rb.tip, b.sha, "b was rebased onto main with a in it");
  assert.equal(f.s.git(["rev-parse", `${rb.tip}^`]), ra.tip);
  assert.equal(f.main(), rb.tip);
  assert.equal(f.origin(), rb.tip, "main is pushed");
  assert.equal(readFileSync(join(f.s.root, "src/b.txt"), "utf8"), "b\n", "the shared checkout moved with main");
  assert.deepEqual(rb.commits, [rb.tip]);
  assert.deepEqual(rb.landing, ["build", "tests", "rustfmt"]);
  assert.deepEqual(rb.deferred, ["integrity"]);
  for (const branch of ["fix/a", "fix/b"]) {
    assert.equal(f.s.git(["branch", "--list", branch]), "", `${branch} is deleted here`);
    assert.equal(f.s.git(["ls-remote", "--heads", "origin", branch]), "", `${branch} is deleted on origin`);
  }
  // Each tree was freed at the main its task landed as; the next task to take
  // one gets the newest main then.
  assert.deepEqual(f.pool.trees().map(t => `${t.state} ${t.head.slice(0, 12)}`), [`free ${ra.tip!.slice(0, 12)}`, `free ${rb.tip!.slice(0, 12)}`]);
  assert.match(rb.message, /^LANDED [0-9a-f]{12} as [0-9a-f]{12}: main is [0-9a-f]{12}; pushed to origin$/);
  assert.equal(f.queue.status().state, "idle");
});

test("a successful landing migrates held trees' presence while the verified controller stays on its old checkout", async t => {
  const f = service(t);
  const verified = f.main(), controller = join(f.s.dir, "controller");
  f.s.git(["branch", "verified", verified]);
  f.s.checkout(controller, verified, null);
  const held = f.task("worker", { "work.txt": "still held\n" }, { push: false });
  const { dev, ino } = f.files.statSync(held.tree);
  const file = workerPresenceFile(held.tree);
  const old = { version: 2, branch: "worker", dev, ino, state: "detached", detachedAt: 1000 };
  writeFileSync(file, JSON.stringify(old));
  const readPresence = () => JSON.parse(readFileSync(file, "utf8"));

  const red = f.task("red", { RED: "red\n" });
  const refused = f.submit("red", red.sha);
  await drain(f.config);
  assert.equal(f.queue.result(refused.id)?.state, "refused");
  assert.deepEqual(readPresence(), old);

  const green = f.s.commit({ RED: null, "green.txt": "green\n" }, "green candidate", red.tree);
  f.s.git(["push", "-q", "origin", "red"], red.tree);
  const landed = f.submit("red", green);
  await drain(f.config);
  assert.equal(f.queue.result(landed.id)?.state, "landed");
  assert.equal(f.main(), green);
  assert.equal(f.s.git(["rev-parse", "HEAD"], controller), verified);
  assert.equal(f.s.git(["rev-parse", "verified"]), verified);
  assert.deepEqual(readPresence(), { ...old, version: 1 });
  assert.equal(f.s.git(["rev-parse", "HEAD"], held.tree), held.sha);
  assert.equal(readFileSync(join(held.tree, "work.txt"), "utf8"), "still held\n");
  assert.ok(f.logs.some(line => line.includes("worker presence (task worker) in the version-1 shape: detached")), f.logs.join("\n"));
});

test("the landing's protection is raised before each check runs and released only once nothing can run", async t => {
  const f = service(t), green = f.config.runSteps, during: number[] = [];
  // The wrong accept: a release anywhere before a check's run resolves leaves that landing unprotected.
  f.config.runSteps = async options => { during.push(f.slices.at(-1)!); await Promise.resolve(); during.push(f.slices.at(-1)!); return green(options); };
  const a = f.task("fix/a", { "src/a.txt": "a\n" }), b = f.task("fix/b", { "src/b.txt": "b\n" });
  f.submit("fix/a", a.sha); f.submit("fix/b", b.sha);
  const drained = await drain(f.config);
  assert.deepEqual(drained.answered.map(r => r.state), ["landed", "landed"]);
  assert.deepEqual(during, [PROTECTION, PROTECTION, PROTECTION, PROTECTION], "every check runs protected");
  assert.deepEqual(f.slices, [PROTECTION, PROTECTION, 0], "raised for each landing, released once at the idle point");
  const idle = service(t);
  await drain(idle.config);
  assert.deepEqual(idle.slices, [0], "an idle service holds no protection, whatever an earlier process left");
});

test("a protection that cannot be raised is in the check's status line and in its answer", async t => {
  const f = service(t), green = f.config.runSteps;
  let line = "";
  f.effects.slices = bytes => { if (bytes > 0) throw new Error("set-property refused"); return []; };
  f.config.runSteps = async options => { line = statusText(f.status()); return green(options); };
  const a = f.task("fix/a", { "src/a.txt": "a\n" }), ea = f.submit("fix/a", a.sha);
  await drain(f.config);
  assert.match(line, /^checking: .*; LANDING UNPROTECTED: set-property refused$/m);
  const answer = f.queue.result(ea.id)!;
  assert.equal(answer.state, "landed");
  assert.equal(answer.unprotected, "set-property refused");
  assert.match(answer.message, /; LANDING UNPROTECTED: set-property refused$/);
  assert.ok(f.logs.some(entry => entry.startsWith("LANDING UNPROTECTED")), f.logs.join("\n"));
});

test("the idle service reports an unverified protection release", async t => {
  const f = service(t);
  f.effects.slices = () => { throw new Error("runtime control remains raised"); };
  await drain(f.config);
  const failure = "the landing's protection could not be released: runtime control remains raised";
  assert.ok(f.logs.includes(failure), f.logs.join("\n"));
  assert.ok(statusText(f.status()).includes(failure));
});

test("the service's selection starts at the landing's rank and ends before the run it chose; a selection that stops a change ends it too", async t => {
  const open: number[] = [];
  const f=service(t);
  const green=f.config.runSteps;
  f.config.runSteps=async options=>{
    open.push(f.reservations.size);
    return green(options);
  };
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  f.submit("fix/a", a.sha);
  const landed = await drain(f.config);
  assert.deepEqual(landed.answered.map(r => r.state), ["landed"]);
  const tip = f.queue.result(landed.answered[0]!.id)!.tip!;
  assert.deepEqual(open, [0], `the selection of ${tip.slice(0, 12)} ended before its run started`);
  assert.equal(f.reservations.size,0);
  // A selection that refuses, holds or owes nothing ends too.
  for (const select of [() => { throw new Error("broken rules"); }, () => ({ selection: selection([]), kind: "other" as const, interop: null, doctests: null })]) {
    const g = service(t, { select });
    const b = g.task("fix/b", { "src/b.txt": "b\n" });
    g.submit("fix/b", b.sha);
    const drained = await drain(g.config);
    assert.equal(drained.answered.length, 1);
    assert.equal(g.reservations.size,0,drained.answered[0]!.message);
  }
});

test("a landing whose records are all current reports their refresh requests apart, and no pending row", async t => {
  const refresh = "refresh requested: memory-census: tree-teardown in results/memory-census/tree-teardown.json";
  // The run's step log lists the census's refresh request; the landing classifies it as run.ts does.
  const f = service(t, { runSteps: async options => {
    mkdirSync(options.run, { recursive: true });
    writeFileSync(join(options.run, "records.log"), `  ${refresh}\n  memory-census: every row current\n`);
    return { state: "green", message: "green", run: options.run, wall_s: 2, ...recordLines(options.run,active().files),
      steps: options.steps.map(name => ({ name, verdict: "PASS" as const, cpu: 5, cpu_measure: landingCpuMeasure(name), wall: 1 })) };
  } });
  const a = f.task("fix/a", { "README.md": "a\n" });
  const ea = f.submit("fix/a", a.sha);
  assert.deepEqual((await drain(f.config)).answered.map(r => r.state), ["landed"]);
  const r = f.queue.result(ea.id)!;
  assert.deepEqual([r.pending, r.refresh], [[], [refresh]]);
  assert.doesNotMatch(r.message, /pending/, "a refresh request is no pending row");
  assert.match(r.message, /; 1 native refresh request\(s\), answered by the full check after landing$/);
});

test("retention runs between runs, after each answer, and a failing retention never changes a landing", async t => {
  const order: string[] = [];
  const f = service(t, { retain: () => { order.push("retain"); throw Error("fixture retention failed"); } });
  const run = f.config.runSteps;
  f.config.runSteps = async options => { order.push("run"); return run(options); };
  const a = f.task("fix/a", { "src/a.txt": "a\n" }), b = f.task("fix/b", { "src/b.txt": "b\n" });
  f.submit("fix/a", a.sha); f.submit("fix/b", b.sha);
  const drained = await drain(f.config);
  assert.deepEqual(drained.answered.map(r => r.state), ["landed", "landed"]);
  assert.deepEqual(order, ["run", "retain", "run", "retain"]);
  assert.equal(f.logs.filter(line => /^incremental retention failed: Error: fixture retention failed; [0-9a-f]{12}'s answer stands$/.test(line)).length, 2, f.logs.join("\n"));
});

test("a revert from the full check is checked before the changes waiting", async t => {
  const f = service(t);
  const a = f.task("fix/a", { "src/a.txt": "a\n" }, { push: false });
  f.submit("fix/a", a.sha);
  f.s.git(["switch", "-q", "--detach", "main"], f.s.dir.concat("/pool/2"));
  const revert = f.s.commit({ "docs/workflow.md": "reverted\n" }, "Revert of something", f.s.dir.concat("/pool/2"));
  const er = f.queue.submit(revert, { first: true, by: "full-check" });
  const drained = await drain(f.config);
  assert.equal(drained.answered[0]!.id, er.id);
  assert.deepEqual(drained.answered.map(r => r.state), ["landed", "landed"]);
});

test("a change that conflicts with main is refused, naming the files, and the queue goes on", async t => {
  const f = service(t);
  const a = f.task("fix/a", { "docs/workflow.md": "the task's words\n" });
  const b = f.task("fix/b", { "src/b.txt": "b\n" });
  f.s.commit({ "docs/workflow.md": "main's words\n" }, "main moved");
  const ea = f.submit("fix/a", a.sha);
  f.submit("fix/b", b.sha);
  const drained = await drain(f.config);
  assert.deepEqual(drained.answered.map(r => r.state), ["refused", "landed"]);
  assert.match(f.queue.result(ea.id)!.message, /conflicts with main [0-9a-f]{12} in docs\/workflow\.md \(at [0-9a-f]{12}\): rebase it onto main/);
  assert.notEqual(f.s.git(["branch", "--list", "fix/a"]), "", "a refused change keeps its branch");
  assert.equal(f.pool.trees().find(t => t.branch === "fix/a")?.state, "held", "and its tree");
});

test("a red check refuses the change with its failing steps and run, and main does not move", async t => {
  const f = service(t);
  const before = f.main();
  const a = f.task("fix/a", { "RED": "tests fail\n" });
  const ea = f.submit("fix/a", a.sha);
  await drain(f.config);
  const r = f.queue.result(ea.id)!;
  assert.equal(r.state, "refused");
  assert.match(r.message, /^red: tests FAIL; logs .*\/runs\/[0-9a-f]{12}-\d+$/);
  assert.equal(f.main(), before);
  assert.notEqual(f.s.git(["ls-remote", "--heads", "origin", "fix/a"]), "", "its branch stays on origin");
});

test("a held check waits aside, and lands once retried", async t => {
  let held = true;
  const f = service(t);
  const green = f.config.runSteps;
  f.config.runSteps = async options => held ? { state: "held", message: "examples INSTRUMENT: memory pressure three times", run: options.run, steps: [], pending: [], refresh: [], wall_s: 1 } : green(options);
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  const ea = f.submit("fix/a", a.sha);
  await drain(f.config);
  assert.equal(f.queue.result(ea.id)!.state, "held");
  assert.deepEqual(f.queue.held().map(e => e.id), [ea.id]);
  held = false;
  f.queue.retry(ea.id);
  await drain(f.config);
  assert.equal(f.queue.result(ea.id)!.state, "landed");
});

test('a disk-held entry lets a no-build landing pass and returns at its original arrival once statfs admits',async t=>{
  const f=service(t,{diskRecheckMs:20}),a=f.task('fix/disk',{'src/disk.txt':'build\n'}),b=f.task('fix/docs',{'docs/disk.md':'no build\n'});
  f.pool.give('fix/docs');
  f.fixture.observe({freeBytes:39*GB,freeInodes:100});
  const capacity=f.pool.capacity,reclaim=capacity.reclaim.bind(capacity),allocated=capacity.host.allocatedBytes;
  let reclaims=0,reads=0,reclaiming=false,waits=0;
  capacity.reclaim=(...args)=>{reclaims++;reclaiming=true;try{return reclaim(...args);}finally{reclaiming=false;}};
  capacity.host.allocatedBytes=path=>{assert.ok(reclaiming,'no du outside a reclaim: '+path);return allocated(path);};
  const reading=capacity.reading.bind(capacity);capacity.reading=path=>{reads++;return reading(path);};
  const ea=f.submit('fix/disk',a.sha),eb=f.submit('fix/docs',b.sha);
  const green=f.config.runSteps;let built=0;
  f.config.select=(_base,_tip,paths)=>choice(paths.every(path=>path.startsWith('docs/'))?[]:['build']);
  const during:number[]=[];
  f.config.runSteps=async options=>{if(options.steps.includes('build'))built++;during.push(f.slices.at(-1)!);return green(options);};
  let before=0;
  f.effects.waitForDisk=async ms=>{
    assert.equal(ms,20);
    assert.equal(f.slices.at(-1),0,'no landing runs while the disk is below its floor, so nothing is protected');
    if(++waits===1){
      assert.equal(f.queue.result(eb.id)?.state,'landed');
      assert.equal(f.queue.result(ea.id)?.state,'held');assert.equal(built,0,'no build starts below the floor');
      assert.equal(f.queue.checking(),null,'the held entry owns no running check');
      assert.equal(f.reservations.size,0);
      const status=f.status();
      assert.equal(status.service.state,'held');assert.equal(status.checking,null);
      assert.equal(status.service.message,`waiting for disk: ${ea.id}: 39.0 GiB free on /, below its 40.0 GiB floor; automatic retry at original arrival; nothing is held`);
      assert.equal(status.held[0]?.retryWhen,'disk-capacity');assert.match(statusText(status),/automatic retry when disk permits/);
      before=reads;
    }
    if(waits===6){
      assert.ok(reads>=before+5);
      assert.equal(reclaims,1,'re-reading statfs never reclaims again before RECLAIM_AGAIN_MS');
      f.fixture.observe({freeBytes:40*GB,freeInodes:100});
    }
    assert.ok(waits<=6,'capacity observation should admit on the next read');
  };
  const result=await drain(f.config);
  assert.equal(result.state,'drained');assert.equal(built,1);
  assert.deepEqual(result.answered.map(row=>[row.id,row.state]),[[ea.id,'held'],[eb.id,'landed'],[ea.id,'landed']]);
  assert.ok(f.logs.some(line=>line.includes('returns at its original queue arrival')),f.logs.join('\n'));
  assert.deepEqual(during,[PROTECTION],'the retried landing, the one that runs steps, runs protected');
  assert.ok(f.slices.lastIndexOf(PROTECTION)>f.slices.indexOf(0),`raised again after the disk wait's release: ${f.slices}`);
  assert.equal(f.slices.at(-1),0);
});

test('withdrawing a disk-held entry answers it immediately and the idle service exits',async t=>{
  const f=service(t,{diskRecheckMs:20}),a=f.task('fix/disk-withdraw',{'src/withdraw-disk.txt':'build\n'});
  f.fixture.observe({freeBytes:39*GB,freeInodes:100});
  const ea=f.submit('fix/disk-withdraw',a.sha);
  f.config.select=()=>choice(['build']);
  let built=0;const green=f.config.runSteps;f.config.runSteps=async options=>{built++;return green(options);};
  f.effects.waitForDisk=async ()=>{
    assert.equal(f.slices.at(-1),0,'the disk wait holds no protection: nothing is checking');
    assert.match(f.queue.status().message!,new RegExp('^waiting for disk: '+ea.id));
    assert.equal(f.queue.checking(),null);assert.equal(f.queue.result(ea.id)?.state,'held');
    const messages:string[]=[];
    assert.equal(withdrawChange(f.queue,ea.id,line=>messages.push(line)),0);
    assert.match(messages.join('\n'),/withdrawn/);
    assert.equal(f.queue.result(ea.id)?.state,'withdrawn','withdrawal responds before waking the drain');
  };
  assert.equal((await drain(f.config)).state,'drained');assert.equal(f.queue.result(ea.id)?.state,'withdrawn');assert.equal(built,0);
  assert.equal(f.queue.held().length,0);assert.equal(f.queue.status().state,'idle');
  assert.equal(f.slices[0],PROTECTION,'raised when the entry was taken');
  assert.ok(f.slices.slice(1).every(bytes=>bytes===0),`released for the wait and never raised again: ${f.slices}`);
});

test('a tests-only landing waits for disk before prepare and lets a docs landing pass',async t=>{
  const f=service(t,{diskRecheckMs:20}),input='tooling/bench/layouts-native-result.ts';
  const rust=f.task('fix/runtime-input',{[input]:'export const runtime = 1;\n'});
  const docs=f.task('fix/disk-notes',{'docs/disk-notes.md':'# Disk\n'});
  f.pool.give('fix/disk-notes');
  f.fixture.observe({freeBytes:39*GB,freeInodes:100});
  const first=f.submit('fix/runtime-input',rust.sha),second=f.submit('fix/disk-notes',docs.sha);
  f.config.select=(_base,_tip,paths)=>paths.includes(input)
    ? {...choice(['tests']),rust:['tooling/bench/tests/integration.rs']} : choice(['old-paths']);
  const prepare=f.config.prepare,run=f.config.runSteps;
  const prepared:boolean[]=[],executed:string[][]=[];
  f.config.prepare=tip=>{prepared.push(f.s.snapshot(tip).files.has(input));prepare(tip);};
  f.config.runSteps=async options=>{executed.push([...options.steps]);return run(options);};
  f.effects.waitForDisk=async()=>{
    assert.deepEqual(prepared,[false],'only docs prepare below the floor');
    assert.deepEqual(executed,[['old-paths']]);
    assert.ok(f.queue.result(first.id)?.diskHold);
    assert.equal(f.queue.result(second.id)?.state,'landed');
    assert.equal(f.reservations.size,0);
    f.fixture.observe({freeBytes:40*GB,freeInodes:100});
  };
  const result=await drain(f.config);
  assert.deepEqual(result.answered.map(row=>[row.id,row.state]),[[first.id,'held'],[second.id,'landed'],[first.id,'landed']]);
  assert.deepEqual(prepared,[false,true]);
  assert.deepEqual(executed,[['old-paths'],['tests']]);
});

test("main moved during a check: the change is checked again on the new main", async t => {
  let moved = false;
  const f = service(t);
  f.config.retain=()=>{f.trace.push("retain");};
  f.config.restartAfter=()=>{f.trace.push("restart");return true;};
  const green = f.config.runSteps;
  f.config.runSteps = async options => {
    if (!moved) { moved = true; f.s.commit({ "docs/elsewhere.md": "someone wrote main\n" }, "direct"); }
    return green(options);
  };
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  const ea = f.submit("fix/a", a.sha);
  assert.equal((await drain(f.config)).state,"restart");
  assert.deepEqual(f.trace,["replay","prepare","check","CAS","replay","prepare","check","CAS","push","release tree","delete branch","answer landed","retain","restart","unlock"]);
  const r = f.queue.result(ea.id)!;
  assert.equal(r.state, "landed");
  assert.equal(f.checked.length, 2, "checked twice");
  assert.ok(f.logs.some(line => /main moved to [0-9a-f]{12} during the check/.test(line)), f.logs.join("\n"));
  assert.ok(existsSync(join(f.s.root, "docs/elsewhere.md")) && existsSync(join(f.s.root, "src/a.txt")));
});

for(const at of ['before','during','after'] as const)test(`landing keeps a worker's local branch when HEAD detaches ${at} release`,async t=>{
  const f=service(t),branch='1129',task=f.task(branch,{'src/a.txt':'a\n'});
  const file=workerPresenceFile(task.tree),presence=readFileSync(file,'utf8');
  const detach=()=>f.s.git(['switch','-q','--detach',task.sha],task.tree);
  if(at==='before')detach();
  if(at==='during'){
    const absent=f.pool.capacity.assertWorkerAbsent.bind(f.pool.capacity);
    t.mock.method(f.pool.capacity,'assertWorkerAbsent',(...args:Parameters<typeof absent>)=>{
      assert.equal(args[0],task.tree);
      detach();absent(...args);
    },{times:1});
  }
  if(at==='after'){
    const left=join(task.tree,'left.txt');
    writeFileSync(left,'keep at release');
    const migrate=f.pool.migratePresence.bind(f.pool);
    t.mock.method(f.pool,'migratePresence',()=>{
      f.files.rmSync(left);detach();return migrate();
    },{times:1});
  }
  const entry=f.submit(branch,task.sha);
  await drain(f.config);
  const result=f.queue.result(entry.id)!;
  assert.equal(result.state,'landed');
  assert.deepEqual(result.branch,[
    {where:'local',state:'kept',reason:`pool tree 1 still holds ${branch}`},
    {where:'remote',state:'deleted'},
  ],result.message);
  assert.equal(f.s.git(['branch','--show-current'],task.tree),'');
  assert.equal(f.s.git(['rev-parse','refs/heads/'+branch]),task.sha);
  assert.equal(readFileSync(file,'utf8'),presence);
  assert.equal(f.pool.landed().get(branch),task.sha);
  f.s.git(['switch','-q',branch],task.tree);
  assert.deepEqual(f.pool.prune().released.map(row=>row.branch),[branch]);
  assert.equal(f.s.git(['branch','--list',branch]),'');
});

test('a busy pool keeps the local branch and explains why in a green landing',async t=>{
  const f=service(t),branch='1129',task=f.task(branch,{'src/a.txt':'a\n'});
  f.s.git(['switch','-q','--detach',task.sha],task.tree);
  const entry=f.submit(branch,task.sha);
  const lock=f.fixture.held(join(f.pool.dir,'.operations.lock'));assert.ok(lock);
  try{
    await drain(f.config);
    const result=f.queue.result(entry.id)!;
    assert.equal(result.state,'landed');
    assert.equal(result.pushed,true);
    assert.deepEqual(result.branch,[
      {where:'local',state:'kept',reason:`pool operation lock is held for ${f.pool.dir}`},
      {where:'remote',state:'deleted'},
    ]);
    assert.match(result.message,/pool operation lock is held/);
    assert.ok(f.logs.some(line=>line.includes('local branch kept: pool operation lock is held')));
    assert.equal(f.s.git(['rev-parse','refs/heads/'+branch]),task.sha);
  }finally{lock.close();}
  f.s.git(['switch','-q',branch],task.tree);
  assert.deepEqual(f.pool.prune().released.map(row=>row.branch),[branch]);
});

test('landing and upkeep keep a detached local branch while its presence is unreadable',async t=>{
  const f=service(t),branch='1129',task=f.task(branch,{'src/a.txt':'a\n'});
  const file=workerPresenceFile(task.tree),attached=readFileSync(file,'utf8');
  const future=JSON.stringify({...JSON.parse(attached),version:99});
  writeFileSync(file,future);
  const diagnostic=f.pool.statusTrees()[0]!.presence!.diagnostic;
  assert.match(diagnostic!,/unsupported future state version 99/);
  f.s.git(['switch','-q','--detach',task.sha],task.tree);
  const entry=f.submit(branch,task.sha);
  await drain(f.config);
  const result=f.queue.result(entry.id)!;
  assert.equal(result.state,'landed');
  assert.deepEqual(result.branch,[
    {where:'local',state:'kept',reason:diagnostic},
    {where:'remote',state:'deleted'},
  ]);
  assert.deepEqual(f.pool.prune().released,[]);
  assert.equal(f.s.resolve('refs/heads/'+branch),task.sha);
  assert.equal(f.pool.landed().get(branch),task.sha);
  assert.equal(f.pool.statusTrees()[0]!.state,'held-detached');
  assert.equal(readFileSync(file,'utf8'),future);
  writeFileSync(file,attached);
  f.s.git(['switch','-q',branch],task.tree);
  assert.deepEqual(f.pool.prune().released.map(row=>row.branch),[branch]);
  assert.equal(f.s.resolve('refs/heads/'+branch),undefined);
});

for(const next of ['unchanged','advanced','absent','retaken','unreadable'] as const)test(`upkeep settles deferred local cleanup after reset with the branch ${next}`,async t=>{
  const f=service(t),branch='1129',ref='refs/heads/'+branch,task=f.task(branch,{'src/a.txt':'a\n'});
  const entry=f.submit(branch,task.sha),migrate=f.pool.migratePresence.bind(f.pool);
  let lock:ReturnType<typeof f.fixture.held>|undefined;
  t.mock.method(f.pool,'migratePresence',()=>{
    assert.equal(f.s.git(['branch','--show-current'],task.tree),'');
    assert.equal(existsSync(workerPresenceFile(task.tree)),false);
    const result=migrate();
    lock=f.fixture.held(join(f.pool.dir,'.operations.lock'));assert.ok(lock);
    return result;
  },{times:1});
  try{
    await drain(f.config);
    const result=f.queue.result(entry.id)!;
    assert.equal(result.state,'landed');
    assert.equal(result.pushed,true);
    assert.deepEqual(result.branch,[
      {where:'local',state:'kept',reason:`pool operation lock is held for ${f.pool.dir}`},
      {where:'remote',state:'deleted'},
    ]);
    assert.equal(f.s.resolve(ref),task.sha);
  }finally{lock?.close();}
  assert.equal(f.pool.landed().get(branch),task.sha);
  let newer:string|undefined;
  if(next==='advanced'){
    newer=f.s.create(task.sha,'task continues',new Map(f.s.snapshot(task.sha).files));
    f.s.git(['update-ref',ref,newer]);
  }
  if(next==='absent')f.s.git(['update-ref','-d',ref,task.sha]);
  if(next==='retaken'){
    assert.equal(f.pool.take(branch).state,'held');
    newer=task.sha;
  }
  if(next==='unreadable'){
    let sawTip=false;
    const run=f.fixture.effects.run;
    const tipRead=t.mock.method(f.fixture.effects,'run',(...args:Parameters<typeof run>)=>{
      const result=run(...args),command=args[1];
      if(command[0]==='for-each-ref'&&command.at(-1)===ref&&result.stdout.includes(task.sha))sawTip=true;
      return result;
    });
    const observe=f.s.gitView.observe!;
    f.s.gitView.observe=(...args)=>{
      const command=args[0];
      if(command[0]==='rev-parse'&&command.includes('--quiet')&&command.at(-1)===ref){
        assert.ok(sawTip,'upkeep saw the branch tip before attempting local cleanup');
        return {status:128,stdout:'',stderr:'supplied Git ref read failure'};
      }
      return observe(...args);
    };
    try{
      const held=f.pool.prune().branchCleanups;
      assert.equal(held.length,1);
      assert.equal(held[0]!.outcome.state,'kept');
      assert.match(held[0]!.outcome.reason!,/supplied Git ref read failure/);
      assert.equal(f.s.resolve(ref),task.sha);
      assert.equal(f.pool.landed().get(branch),task.sha);
    }finally{f.s.gitView.observe=observe;tipRead.mock.restore();}
  }
  assert.deepEqual(f.pool.prune().released,[]);
  assert.equal(f.s.resolve(ref),newer);
  assert.equal(f.pool.landed().has(branch),false);
});

test("a withdrawal asked during the check is answered, and the change does not land", async t => {
  const f = service(t);
  const green = f.config.runSteps;
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  const ea = f.submit("fix/a", a.sha);
  const before = f.main();
  f.config.runSteps = async options => { f.queue.withdraw(ea.id); return green(options); };
  await drain(f.config);
  assert.equal(f.queue.result(ea.id)!.state, "withdrawn");
  assert.equal(f.main(), before);
});

test('an unproved cancellation holds the service and resumes only when its retained closer certifies the drain',async t=>{
  const f=service(t),green=f.config.runSteps;
  const a=f.task('fix/a',{'src/a.txt':'a\n'}),b=f.task('fix/b',{'src/b.txt':'b\n'});
  const ea=f.submit('fix/a',a.sha),eb=f.submit('fix/b',b.sha),base=f.main();
  let entered!:()=>void,held!:()=>void;
  const started=new Promise<void>(resolve=>{entered=resolve;}),retained=new Promise<void>(resolve=>{held=resolve;});
  f.config.runSteps=async options=>{
    if(options.commit!==a.sha)return green(options);
    assert.ok(options.signal);assert.ok(options.drainRetry);assert.ok(options.cancellationHold);
    const aborted=new Promise<void>(resolve=>options.signal!.addEventListener('abort',()=>resolve(),{once:true}));
    entered();await aborted;
    options.cancellationHold('owned closer still has a populated scope');
    const retry=options.drainRetry();held();await retry;
    assert.equal(f.queue.checking()?.id,ea.id,'the same check still owns recovery');
    assert.equal(f.main(),base);
    return {state:'cancelled',message:'scope certified empty',run:options.run,wall_s:1,steps:[],pending:[],refresh:[]};
  };
  const pending=drain(f.config);await started;f.queue.withdraw(ea.id);await retained;
  const model=f.status(Date.parse('2026-11-16T00:00:00Z'));
  assert.equal(model.service.state,'held');assert.equal(model.service.running,true);
  assert.equal(model.service.run,f.queue.checking()?.run);
  assert.match(model.service.message!,new RegExp(`service held: cancellation of ${ea.id} could not prove its drain: owned closer`));
  assert.match(statusText(model),/retry certification with node tooling\/landing\/check.ts withdraw/);
  assert.equal(f.queue.result(ea.id)?.state,'held');assert.equal(f.queue.withdrawRequested(ea.id),true);
  assert.deepEqual(f.queue.waiting().map(entry=>entry.id),[eb.id],'no later entry starts while the drain is unproved');
  assert.equal(f.queue.withdraw(ea.id),'requested');
  const done=await pending;
  assert.deepEqual(done.answered.map(row=>row.state),['withdrawn','landed']);
  assert.equal(f.queue.withdrawRequested(ea.id),false);assert.equal(f.queue.held().length,0);
  assert.equal(f.queue.result(eb.id)?.state,'landed');
});

test('a retained closer with no proof stays held across service activity without answering withdrawn or starting another check',async t=>{
  const f=service(t),a=f.task('fix/a',{'src/a.txt':'a\n'}),b=f.task('fix/b',{'src/b.txt':'b\n'});
  const ea=f.submit('fix/a',a.sha),eb=f.submit('fix/b',b.sha),base=f.main();
  let entered!:()=>void,held!:()=>void,release!:()=>void;
  const started=new Promise<void>(resolve=>{entered=resolve;}),retained=new Promise<void>(resolve=>{held=resolve;}),closed=new Promise<void>(resolve=>{release=resolve;});
  f.config.runSteps=async options=>{
    const aborted=new Promise<void>(resolve=>options.signal!.addEventListener('abort',()=>resolve(),{once:true}));entered();await aborted;
    options.cancellationHold!('the real child has not exited');held();await closed;
    return {state:'cancelled',message:'fixture cleanup finally drained',run:options.run,wall_s:1,steps:[],pending:[],refresh:[]};
  };
  let answered=false;
  const pending=drain(f.config);pending.then(()=>{answered=true;});
  t.after(async()=>{release();await pending;});
  await started;f.queue.withdraw(ea.id);await retained;
  assert.equal(f.queue.withdraw(eb.id),'withdrawn','the queue remains responsive while its owned drain waits');
  await Promise.resolve();
  assert.equal(answered,false);assert.equal(f.main(),base);
  assert.equal(f.queue.result(ea.id)?.state,'held');assert.equal(f.queue.checking()?.id,ea.id);
  assert.equal(f.queue.status().state,'held');assert.equal(f.queue.withdrawRequested(ea.id),true);
  assert.deepEqual(f.slices,[PROTECTION],'a held check keeps its protection');
  release();assert.deepEqual((await pending).answered.map(row=>row.state),['withdrawn']);
});

test('a restarted service certifies a persisted held entry whose group is gone and resumes without a human',async t=>{
  const f=service(t),a=f.task('fix/a',{'src/a.txt':'a\n'}),b=f.task('fix/b',{'src/b.txt':'b\n'});
  const ea=f.submit('fix/a',a.sha),eb=f.submit('fix/b',b.sha),base=f.main(),entry=f.queue.take()!;
  const run=join(f.config.home,'runs','interrupted'),groups=join(run,'candidate-groups');mkdirSync(groups,{recursive:true});
  const nonce='11111111-1111-1111-1111-111111111111';
  const pendingFact=join(groups,nonce+'.json.123.unfinished');writeFileSync(pendingFact,'{"unfinished');
  const birth:ProcessGroupBirth={version:1,pid:42,started:99,boot:nonce};
  writeFileSync(join(groups,nonce+'.json'),JSON.stringify(birth));
  let live=true;
  const observations={boot:()=>nonce,pids:()=>live?[42]:[],stat:(pid:number)=>`${pid} (worker) `+['S','1','42','42',...Array<string>(15).fill('0'),'99'].join(' ')};
  const certify=(directory:string)=>certifyCandidateGroups(directory,{stat:f.files.lstatSync,list:f.files.readdirSync,read:f.files.readFileSync,
    assertEmpty:value=>assertObservedGroupEmpty(value,observations)});
  assert.throws(()=>certify(groups),/has not drained: live member/);
  live=false;
  f.effects.closeRecovered=options=>recoverLandingCancellation(options,{groups:certify,gate:async()=>{}});
  f.queue.update({base,tip:a.sha,run});f.queue.withdraw(ea.id);
  f.queue.answer(entry,{state:'held',run,message:'service interrupted with cancellation pending'},{retainChecking:true});
  const prepared:string[]=[],prepare=f.config.prepare;f.config.prepare=tip=>{prepared.push(tip);prepare(tip);};
  const result=await drain(f.config);
  assert.deepEqual(result.answered.map(row=>row.state),['withdrawn','landed']);
  assert.equal(f.queue.result(ea.id)?.state,'withdrawn');assert.equal(f.queue.result(eb.id)?.state,'landed');
  assert.deepEqual(prepared,[b.sha],'the cancelled tree was never prepared or replayed');
  assert.equal(readFileSync(pendingFact,'utf8'),'{"unfinished','recovery leaves unpublished durable-record bytes untouched');
  assert.equal(f.queue.held().length,0);assert.equal(f.queue.status().state,'idle');
  assert.deepEqual(f.slices,[PROTECTION,PROTECTION,0],'recovery runs protected before the next landing and the idle release');
});

test('a watcher fault leaves the current verdict intact, fences a later marker, and takes no next entry',async t=>{
  for(const arm of ['green','red','marker'] as const){
    const f=service(t),a=f.task('fix/a',{'src/a.txt':'a\n'}),b=f.task('fix/b',{'src/b.txt':'b\n'});
    const ea=f.submit('fix/a',a.sha),eb=f.submit('fix/b',b.sha),base=f.main();
    let entered!:()=>void,release!:()=>void,signal:AbortSignal|undefined,hold:RunOptions['hold'];
    const started=new Promise<void>(resolve=>{entered=resolve;}),closed=new Promise<void>(resolve=>{release=resolve;});
    f.config.runSteps=async options=>{
      signal=options.signal;hold=options.hold;entered();await closed;
      return {state:arm==='red'?'red':'green',message:'own verdict '+arm,run:options.run,steps:[],pending:[],refresh:[],wall_s:1};
    };
    const pending=drain(f.config);t.after(async()=>{release();await pending;});await started;
    hold!('memory: earlier healthy wait');
    f.watchFault(Error('controlled inotify failure'));
    assert.match(f.queue.status().message!,/current check held: memory: earlier healthy wait/);
    hold!('memory: later healthy wait');
    assert.match(f.queue.status().message!,/withdrawal watcher failed:.*controlled inotify failure.*current check held: memory: later healthy wait/);
    assert.equal(signal?.aborted,false,'a watch fault has no authority to cancel healthy work');
    if(arm==='marker')assert.equal(f.queue.withdraw(ea.id),'requested');
    release();const result=await pending;
    assert.equal(result.state,'held');assert.equal(result.answered.length,1);
    assert.equal(result.answered[0]!.state,arm==='red'?'refused':arm==='marker'?'withdrawn':'landed');
    assert.deepEqual(f.queue.waiting().map(entry=>entry.id),[eb.id]);
    assert.match(f.queue.status().message!,/service held: withdrawal watcher failed:.*controlled inotify failure.*restart nts-landing-check/);
    if(arm!=='green')assert.equal(f.main(),base);
    assert.equal(f.queue.checking(),null);
    assert.deepEqual(f.slices,[PROTECTION,0],'a held drain with nothing checking releases the protection');
  }
});

test('the production service entry binds only the source-owned real withdrawal watch',t=>{
  const f=service(t);
  assert.equal(machineConfig(f.s.root,f.config.select,f.config.log,()=>null).watchWithdrawals,createWithdrawalWatch);
});

test("a change already on main lands as nothing, and its branch and tree are still cleaned up", async t => {
  const f = service(t);
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  f.s.git(["merge", "-q", "--ff-only", a.sha]);
  const ea = f.submit("fix/a", a.sha);
  await drain(f.config);
  const r = f.queue.result(ea.id)!;
  assert.equal(r.state, "landed");
  assert.match(r.message, /is on main already/);
  assert.deepEqual(f.checked, [], "nothing to check");
  assert.equal(f.s.git(["branch", "--list", "fix/a"]), "",JSON.stringify({result:r,logs:f.logs}));
});

test("a service that stopped after moving main finishes the landing; one that stopped mid-check checks again", async t => {
  const f = service(t);
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  const ea = f.submit("fix/a", a.sha);
  const taken = f.queue.take()!;
  const base = f.main();
  f.queue.update({ base, tip: a.sha, phase: "landing" });
  f.s.git(["merge", "-q", "--ff-only", a.sha]); // the fast-forward happened, then the service died
  const drained = await drain(f.config);
  assert.equal(drained.answered[0]?.id, taken.id);
  assert.equal(f.queue.result(ea.id)!.state, "landed");
  assert.equal(f.s.git(["branch", "--list", "fix/a"]), "");
  const b = f.task("fix/b", { "src/b.txt": "b\n" });
  const eb = f.submit("fix/b", b.sha);
  f.queue.take();
  f.queue.update({ phase: "checking" });
  await drain(f.config);
  assert.equal(f.queue.result(eb.id)!.state, "landed");
  assert.ok(f.logs.some(line => /was being checked when the service stopped/.test(line)));
});

test("recovery holds an invalid inventory binding and leaves the remote at its base", async t => {
  const f = service(t), base = f.main();
  const { sha } = f.task("fix/inventory", { "src/a.txt": "a\n" });
  const entry = f.submit("fix/inventory", sha);
  f.queue.take();
  f.queue.update({ base, tip: sha, phase: "landing", inventoryPublication: {
    candidate: sha, tip: sha, digest: "wrong",
  } });
  f.s.git(["merge", "-q", "--ff-only", sha]);
  f.effects.inventories = {
    policy: async () => missingCall("inventory preparation on recovery"),
    publish: () => missingCall("inventory publication on recovery"),
    assert: () => { throw Error("unexpected tree"); },
  };
  const recovered = await drain(f.config);
  assert.equal(recovered.state, "held");
  assert.match(f.queue.result(entry.id)!.message, /cannot certify recovered inventory publication: unexpected tree/);
  assert.equal(f.queue.checking()?.id, entry.id);
  assert.equal(f.origin(), base);
  assert.equal(f.trace.includes("push"), false);
});

test("a landing of the landing check's own code stops the service so the new code runs", async t => {
  const f = service(t, { restartAfter: ownCode });
  const a = f.task("fix/a", { "tooling/landing/check.ts": "// new\n" });
  const b = f.task("fix/b", { "src/b.txt": "b\n" });
  f.submit("fix/a", a.sha); f.submit("fix/b", b.sha);
  // The deployed service publishes the old boot/pid/start format and removes
  // it with its old release. The replacement must respect that live owner.
  const path=join(f.config.home,'serve.lock');
  const oldOwner='11111111-1111-1111-1111-111111111111 42 17';
  const oldBytes=oldOwner+'\n';
  writeFileSync(path,oldBytes);
  const oldObservation={read:f.files.readFileSync,identity:(pid:number)=>pid===42?oldOwner:null};
  const acquire=f.effects.lock;
  f.effects.lock=home=>holder(path,oldObservation)?null:acquire(home);
  assert.equal(holder(path,oldObservation),42);assert.equal((await drain(f.config)).state,'busy');
  assert.equal(readFileSync(path,'utf8'),oldBytes,'the new reader never rewrites an old live owner');
  f.files.rmSync(path);assert.equal(existsSync(path),false);
  const first = await drain(f.config);
  assert.equal(first.state, "restart");
  assert.equal(first.answered.length, 1);
  assert.equal(holder(path,oldObservation),null,'self-restart releases the service lock before the replacement starts');
  assert.equal((await drain(f.config)).answered[0]?.state, "landed");
  assert.equal(holder(path,oldObservation),null);
});

test("a push origin refuses is reported, and the next landing pushes main", async t => {
  const f = service(t);
  const a = f.task("fix/a", { "src/a.txt": "a\n" }, { push: false });
  const ea = f.submit("fix/a", a.sha);
  f.s.git(["remote", "set-url", "origin", join(f.s.dir, "nowhere.git")]);
  await drain(f.config);
  const r = f.queue.result(ea.id)!;
  assert.equal(r.state, "landed");
  assert.equal(r.pushed, false);
  assert.match(r.message, /NOT pushed: .*the next landing pushes it/);
  f.s.git(["remote", "set-url", "origin", f.s.origin]);
  await drain(f.config);
  assert.equal(f.origin(), f.main());
  assert.ok(f.logs.includes("pushed main to origin"));
});

test("a check that throws holds its change for a person, and the queue goes on", async t => {
  const f = service(t);
  const green = f.config.runSteps;
  let first = true;
  f.config.runSteps = async options => { if (first) { first = false; throw new Error("cannot read gate capabilities: run.mjs exited 1"); } return green(options); };
  const a = f.task("fix/a", { "src/a.txt": "a\n" }), b = f.task("fix/b", { "src/b.txt": "b\n" });
  const ea = f.submit("fix/a", a.sha), eb = f.submit("fix/b", b.sha);
  const drained = await drain(f.config);
  assert.equal(drained.state, "drained");
  assert.equal(f.queue.result(ea.id)!.state, "held");
  assert.match(f.queue.result(ea.id)!.message, /the check could not finish: cannot read gate capabilities/);
  assert.equal(f.queue.result(eb.id)!.state, "landed");
  assert.equal(f.queue.checking(), null);
});

test("tidying up after main moved never un-lands a change", async t => {
  const f = service(t);
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  const ea = f.submit("fix/a", a.sha);
  t.mock.method(f.pool,"release",()=>{throw new Error("pool lock held by process 1");});
  await drain(f.config);
  const r = f.queue.result(ea.id)!;
  assert.equal(r.state, "landed");
  assert.equal(f.main(), a.sha);
  assert.match(r.message, /the pool tree was not released: pool lock held by process 1/);
});

test("a landing whose tree a process still uses keeps the tree on its branch and says why; the upkeep resets it once nothing does", async t => {
  const f = service(t);
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  const tests=observedProcess(f.fixture,42,"cat");
  f.files.symlinkSync(a.tree,join(tests.task,"cwd"));
  const pool=f.fixture.openPool(undefined,{processes:tests.options});
  f.config.pool=pool;
  const ea = f.submit("fix/a", a.sha);
  await drain(f.config);
  const r = f.queue.result(ea.id)!;
  assert.equal(r.state, "landed");
  assert.equal(f.main(), a.sha);
  assert.match(r.message, new RegExp(`pool tree 1 stays on its branch while pid ${tests.pid} cat \\(its working directory\\) still uses it `
    + `\\(a shell or editor with its working directory there counts too\\); the next upkeep resets it once nothing does`));
  assert.equal(f.s.git(["rev-parse", "--abbrev-ref", "HEAD"], a.tree), "fix/a", "nothing changed under the running tests");
  assert.equal(f.s.git(["ls-remote", "--heads", "origin", "fix/a"]), "", "its branch on origin is deleted as before");
  assert.deepEqual(pool.trees().map(t => `${t.name} ${t.state}`), ["1 landed", "2 free"]);
  f.files.rmSync(tests.task,{recursive:true});
  assert.deepEqual(pool.prune().released.map(released => `${released.tree.name} ${released.branch}`), ["1 fix/a"]);
  assert.deepEqual(pool.trees().map(t => `${t.name} ${t.state}`), ["1 free", "2 free"]);
  assert.equal(pool.trees()[0]!.head, f.main(), "at the main it landed as");
  assert.equal(f.s.git(["branch", "--list", "fix/a"]), "", "and its branch here goes with the reset");
});

test("a second service finds the first draining and leaves", async t => {
  const f = service(t);
  let inner: string | undefined;
  const green = f.config.runSteps;
  f.config.runSteps = async options => { inner = (await drain(f.config)).state; return green(options); };
  const a = f.task("fix/a", { "src/a.txt": "a\n" });
  f.submit("fix/a", a.sha);
  await drain(f.config);
  assert.equal(inner, "busy");
});

test("doctest preparation is recorded independently of execution, by kind and basis", () => {
  for (const kind of ["rust", "other"] as const) {
    const ran: Ran = { state: "red", message: "", run: "", pending: [], refresh: [], wall_s: 1, steps: [
      { name: "doctests", verdict: "FAIL", cpu: 999, cpu_measure: STEP_CPU_MEASURE,
        preparation: { verdict: "PASS", cpu: 80, cpu_measure: GNU_CPU_MEASURE, wall: 20 } },
    ] };
    const saved = updateLandingCosts(new Map(), ran, kind);
    assert.deepEqual(saved.steps, {
      [`doctest-preparation:${kind}`]: { cpu: 80, cpu_measure: GNU_CPU_MEASURE, wall: 20 },
    });
    const current = readLandingCosts("/observed/costs.json", assert.fail, () => JSON.stringify(saved));
    for (const preparation of [
      { verdict: "FAIL" as const, cpu: 900, cpu_measure: GNU_CPU_MEASURE, wall: 100 },
      { verdict: "PASS" as const, cpu: 900, cpu_measure: STEP_CPU_MEASURE, wall: 100 },
      { verdict: "PASS" as const, cpu: -1, cpu_measure: GNU_CPU_MEASURE, wall: 100 },
    ]) {
      ran.steps[0]!.preparation = preparation;
      assert.deepEqual(updateLandingCosts(current, ran, kind), saved);
    }
  }
});

test("the costs of passing steps are kept by kind of change, and old runs are pruned", t => {
  const f = service(t);
  const costs=updateLandingCosts(new Map(), { state: "green", message: "", run: "", pending: [], refresh: [], wall_s: 1, steps: [
    { name: "build", verdict: "PASS", cpu: 700,cpu_measure:GNU_CPU_MEASURE,wall: 120 }, { name: "tooling", verdict: "PASS", cpu: 500,cpu_measure:STEP_CPU_MEASURE,wall: 240 },
    { name: "tests", verdict: "FAIL", cpu: 9999 } ] }, "rust");
  assert.deepEqual(costs, { version: 2, steps: { "build:rust": { cpu: 700, cpu_measure:GNU_CPU_MEASURE,wall: 120 }, tooling: { cpu: 500,cpu_measure:STEP_CPU_MEASURE,wall: 240 } } });
  // A run is aged by its own time: kept at three days less a minute, deleted after three.
  const runs = join(f.s.dir, "runs"), old = join(runs, "a-run");
  mkdirSync(old, { recursive: true });
  const made = f.files.statSync(old).mtimeMs;
  const storage={list:f.files.readdirSync,modified:(path:string)=>f.files.statSync(path).mtimeMs,
    remove:(path:string)=>f.files.rmSync(path,{recursive:true})};
  assert.deepEqual(prune(runs, 3, made + 3 * 86_400_000 - 60_000,storage), []);
  // A red run kept read-only captured inputs (a sealed dependency tree) in its temporary directory.
  const sealed = join(old, "tmp/oracle-dependencies/node-24/tree");
  mkdirSync(join(sealed, "node_modules"), { recursive: true });
  writeFileSync(join(sealed, "node_modules/package.json"), "{}\n");
  f.files.chmodSync(join(sealed, "node_modules"), 0o555); f.files.chmodSync(sealed, 0o555);
  assert.deepEqual(prune(runs, 3, made + 3 * 86_400_000 + 60_000,storage), [old]);
  assert.equal(existsSync(old), false);
});

test("a change from an issue's branch lands saying Fixes #N, and one from a branch named for no issue lands as it is", async t => {
  const f = service(t);
  const issue = f.task("42-a-task", { "src/a.txt": "a\n" });
  const other = f.task("fix/b", { "src/b.txt": "b\n" });
  const ei = f.submit("42-a-task", issue.sha), eo = f.submit("fix/b", other.sha);
  assert.deepEqual((await drain(f.config)).answered.map(r => r.state), ["landed", "landed"]);
  const ri = f.queue.result(ei.id)!, ro = f.queue.result(eo.id)!;
  assert.notEqual(ri.tip, issue.sha, "a was on main's line, and lands with its issue named");
  assert.equal(f.s.git(["log", "-1", "--format=%B", ri.tip!]), "task 42-a-task\n\nFixes #42");
  assert.deepEqual(f.checked[0], ri.tip, "the commit checked is the commit that lands");
  assert.equal(f.s.git(["log", "-1", "--format=%B", ro.tip!]), "task fix/b");
  assert.equal(f.s.git(["branch", "--list", "42-a-task"]), "", "the task's branch is deleted: everything on it landed");
  assert.equal(f.s.git(["ls-remote", "--heads", "origin", "42-a-task"]), "");
});

test("the checked tip's portable receipt is durable before main is published and pool cleanup starts", async t => {
  const f = service(t), originalRun = f.config.runSteps, originalRelease = f.pool.release.bind(f.pool);
  f.config.runSteps = async options => {
    const ran = await originalRun(options);
    mkdirSync(ran.run, { recursive: true });
    for (const step of ran.steps) writeFileSync(join(ran.run, step.name + ".log"), "");
    return { ...ran, contract: fixtureContract() };
  };
  let observed = false;
  f.pool.release = (...args) => {
    const checked = f.checked.at(-1)!;
    assert.equal(f.main(), checked);
    const receipt = JSON.parse(readFileSync(verdictPath(f.config.home, checked), "utf8")) as LandingVerdict;
    assert.equal(receipt.commit, checked);
    assert.deepEqual(receipt.steps.map(step => step.outcome.name), ["build", "tests", "rustfmt"]);
    assert.deepEqual(receipt.deferred.map(step => step.step), ["integrity"]);
    observed = true;
    return originalRelease(...args);
  };
  const task = f.task("42-portable-verdict", { "src/new.txt": "checked\n" });
  f.submit("42-portable-verdict", task.sha);
  assert.equal((await drain(f.config)).answered[0]!.state, "landed");
  assert.equal(observed, true);
  assert.notEqual(f.checked[0], task.sha);
  assert.equal(existsSync(verdictPath(f.config.home, task.sha)), false);
});

test("the core reuses the portable receipt at the published diagnostics commit", async t => {
  const f = service(t), originalRun = f.config.runSteps, contract = fixtureContract();
  f.config.select = () => choice(["rustfmt", "tooling-types"]);
  f.config.runSteps = async options => {
    const ran = await originalRun(options);
    mkdirSync(ran.run, { recursive: true });
    for (const step of ran.steps) writeFileSync(join(ran.run, step.name + ".log"), "");
    return { ...ran, contract };
  };
  f.effects.inventories = {
    policy: async () => ({ baseline: {}, emit: true }),
    publish: (_git, candidate) => {
      const tip = f.s.commit({ "results/tooling-types/diagnostics.json": "writer bytes\n" }, "inventory output", f.config.tree);
      return { candidate, tip, digest: "fixture digest" };
    },
    assert: () => {},
  };
  // The fixture's committed output is detached, just like the private index in production.
  const task = f.task("portable-publication", { "src/new.txt": "checked\n" });
  f.submit("portable-publication", task.sha);
  assert.equal((await drain(f.config)).answered[0]!.state, "landed");
  const published = f.main(), git = f.s.gitView, candidate = f.checked[0]!;
  assert.notEqual(published, candidate);
  const requested = ["rustfmt", "tooling-types"];
  const plan = readLandingVerdict(f.config.home, published, treeOf(git, published), contract, requested, f.store);
  assert.deepEqual(plan.reused.map(step => step.outcome.name), ["rustfmt"]);
  assert.deepEqual(plan.execute, ["tooling-types"]);
  assert.match(readLandingVerdict(f.config.home, published, treeOf(git, candidate), contract, requested, f.store).reason!, /Git identity differs/);
});


test('the service lands a real memory retry, its build sampler drained before the gate starts',async t=>{
  const run=observedRun(),f=service(t),runner=run.candidate.runner;
  const events:string[]=[],terminal=newWorkerTerminal(),reports:string[]=[];
  const worker=Object.assign(new EventEmitter(),{
    postMessage(){
      queueMicrotask(()=>{
        worker.emit('message',{kind:'stopped',peak:0});
        Atomics.store(terminal,0,71n);events.push('sampler exit');
        worker.emit('exit',0);
      });
    },
    unref(){},async terminate(){return missingCall('sampler termination');},
  });
  const life=workerLifecycle(worker,'service build sampler',line=>reports.push(line),
    {wallNow:()=>101,arm:()=>()=>{}},terminal);
  run.effects.reserve=async (_request,options)=>{
    void life.closed.then(()=>reports.forEach(line=>options?.report?.(line)));
    return testReservation('build',{release:()=>life.stop(),closed:life.closed});
  };
  run.candidate.runner=request=>{
    events.push(request.run===run.run?'first gate':'retried gate');
    return runner(request,request.run===run.run?[{name:'rustfmt',verdict:'INSTRUMENT',instrument:{kind:'memory-pressure'}}]:undefined);
  };
  f.config.select=()=>choice(['build','rustfmt']);
  f.config.runSteps=()=>run.execute(['build','rustfmt'],{priority:'landing'});
  const task=f.task('fix/sampler-retry',{'src/retry.txt':'retry control\n'}),entry=f.submit('fix/sampler-retry',task.sha);
  const drained=await drain(f.config);assert.equal(drained.state,'drained');
  const result=f.queue.result(entry.id);assert.ok(result);assert.equal(result.state,'landed',result.message);
  assert.equal(JSON.parse(run.files.readFileSync(join(run.run,'landing.json'),'utf8')).state,'green');
  const retry=JSON.parse(run.files.readFileSync(join(run.run,'attempt-2/summary.json'),'utf8'));assert.equal(retry.steps.find((row:{name:string})=>row.name==='rustfmt').verdict,'PASS');
  const log=run.files.readFileSync(join(run.run,'build.log'),'utf8');
  assert.match(log,/worker drain: .*"stage":"exit"/);
  assert.doesNotMatch(log,/did not stop within/);
  assert.deepEqual(events,['sampler exit','first gate','retried gate'],'the build\'s job ends before the gate run starts');
  assert.ok(f.logs.some(line=>line.includes('LANDED')),'service printed its final landing report');
});
