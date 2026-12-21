import { startTestUnit, testUserManager } from "./test-unit.ts";
import {assignTestValues, fixtureEnvironment} from "./test-environment.ts";
// The CPU and OOM ranks (ranks.ts): what each placement owner asks systemd
// for and what the kernel holds. CPU weight controls move the real placement
// arguments into a private tooling slice so their idle units stay there.
// OOM controls briefly enter the actual rank slices to check the destination
// and its score together. Each admission fixture owns its memory ledger and
// scheduling history.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { gateEnvironment } from "./canonical-environment.ts";
import { CPU_WEIGHT, OOM_HOLDERS, oomRank, oomScoreProperty, OOM_SCORE, OOM_SCORES, placeScopedOom, PRIORITIES, PRIORITY_ENV, RANK_SLICE, RANK_SLICES, rankOfSlice, type Priority } from "./ranks.ts";
import { rankedScopeArgs, rankProperties, rankRoot, requireOwnUnit, startBoundSlice, underRankSlice } from "./scopes/bound-slice.ts";
import { cpuControls } from "./scopes/cpu-limits.ts";
import { scopeArgs } from "./affinity.ts";
import { GateScopes } from "./scopes/step-scope.ts";
import { lineView } from "./live-admission.ts";
import { historyFile, readCostHistory } from "./step-scheduling.ts";
import { removable } from "./run-temporary.ts";
import { ownMemory } from "./test-memory.ts";
import { newTestScratch } from "./test-scratch.ts";
import { waitFor } from "./test-wait.ts";
import { childSlice, newToolingSlice, stopToolingSlice, toolingSlice, toolingSliceArgs, unitComponent } from "./tooling-slice.ts";
import { generatedJavaScript } from "./generated-javascript.ts";
import { serviceArgs } from "../landing/queue.ts";
import { lowPriority } from "../full-check/unit.ts";

const ADMIT = fileURLToPath(new URL("./admit.ts", import.meta.url));
const MiB = 2 ** 20;
const AGENT_SHELL = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-1.scope\n";
const IN_A_RUN = "0::/user.slice/user-1000.slice/user@1000.service/nts.slice/nts-r12345678.slice/nts-r12345678-s23456789.slice/nts-s34567890.scope\n";

test("the ranks are ordered the same way for memory, the OOM killer and the CPU", () => {
  assert.deepEqual([...PRIORITIES], ["landing", "culprit-search", "agent", "full-check"]);
  const weights = PRIORITIES.map(rank => CPU_WEIGHT[rank]), scores = PRIORITIES.map(rank => OOM_SCORE[rank]);
  assert.deepEqual(weights, [...weights].sort((a, b) => b - a), "a higher rank never weighs less");
  assert.deepEqual(scores, [...scores].sort((a, b) => a - b), "a higher rank is never killed first");
  assert.equal(CPU_WEIGHT.agent, 100, "an agent's weight is the kernel's default: unranked work ties with agents, never with a landing");
  for (const weight of weights) assert.ok(Number.isInteger(weight) && weight >= 1 && weight <= 10000, "cgroup v2 cpu.weight's range");
});

// The kernel kills the process of highest badness: resident and swapped
// pages plus page tables, plus oom_score_adj x (RAM + swap) / 1000. Here RAM +
// swap is 65,591,752 kB, so one score point weighs about 64 MB. Adjacent
// holders keep their order unless the earlier-killed one is that much smaller:
// full-check work (700) is taken before an agent's (500) while it is under
// about 12.8 GB; agent work before a culprit search's (350) under 9.6 GB; a
// culprit search's before the controller (250) under 6.4 GB (the controller
// has peaked near 185 MB); the controller before a 200 session under 3.2 GB
// (1-2 GB sessions stay below it); a session before a landing's work (100)
// under 6.4 GB. Sessions outside app.slice sit at 0 and outlast a landing.
test("the OOM killer takes holders in their fixed order, each from one table", () => {
  assert.deepEqual([...OOM_HOLDERS], ["full-check", "agent", "culprit-search", "controller", "session", "landing"]);
  const scores = OOM_HOLDERS.map(holder => OOM_SCORES[holder]);
  for (let i = 1; i < scores.length; i++) assert.ok(scores[i - 1]! > scores[i]!, `${OOM_HOLDERS[i - 1]} is killed before ${OOM_HOLDERS[i]}`);
  assert.equal(OOM_SCORES.session, 200, "the user manager's DefaultOOMScoreAdjust: nts sets no session's score");
  assert.equal(OOM_SCORES.landing, 100, "the user manager's floor: a user unit cannot ask lower");
  for (const rank of PRIORITIES) assert.equal(OOM_SCORE[rank], OOM_SCORES[rank]);
  for (const score of scores) assert.ok(Number.isInteger(score) && score >= 0 && score <= 1000);
});

test("OOM rank follows a recognised enclosing slice and reports an unknown rank slice", () => {
  const diagnostics: string[] = [], report = (line: string) => diagnostics.push(line);
  assert.equal(oomRank("agent", report, AGENT_SHELL), "agent");
  assert.equal(oomRank("full-check", report, `0::/${RANK_SLICE}/${RANK_SLICES.landing}/${childSlice(RANK_SLICES.landing, "r12345678")}/worker.scope\n`), "landing");
  assert.deepEqual(diagnostics, []);
  const unknown = "nts-runknowns.slice";
  assert.equal(oomRank("full-check", report, `0::/${RANK_SLICE}/${unknown}/worker.scope\n`), "full-check");
  assert.deepEqual(diagnostics, [`memory: unrecognised OOM rank slice ${unknown}; using requested rank full-check`]);
});

test("a unit outside any run goes into its rank's slice at the rank its launcher names, and one inside a run joins the run", () => {
  for (const rank of PRIORITIES) assert.deepEqual(toolingSliceArgs({}, rank), [`--slice=${RANK_SLICES[rank]}`, `--property=CPUWeight=${CPU_WEIGHT[rank]}`]);
  assert.deepEqual(toolingSliceArgs({ NTS_MEMORY_PRIORITY: "full-check" }, "landing"), [`--slice=${RANK_SLICES.landing}`, "--property=CPUWeight=1000"],
    "the named rank decides, never a variable the process happens to carry");
  assert.deepEqual(toolingSliceArgs({ NTS_TOOLING_SLICE: "nts-r12345678.slice" }, "landing"), ["--slice=nts-r12345678.slice"], "a run's root already carries its rank");
});

test("a gate command's cpuset scope goes where its launcher places it, at the launcher's rank", () => {
  // The delegated-cpuset path: the landing's build and runner keep the landing's weight, the full check's its own.
  const owner="nts-affinity-test.service";
  assert.deepEqual(scopeArgs("0-3,6-31", { rank: "landing", env: {} },owner).slice(0, 4), ["--user", "--scope", `--slice=${RANK_SLICES.landing}`, `--property=CPUWeight=${CPU_WEIGHT.landing}`]);
  assert.deepEqual(scopeArgs("0-3,6-31", { rank: "agent", env: {} },owner).slice(2, 4), ["--slice=nts-ragentjob.slice", "--property=CPUWeight=100"]);
  assert.deepEqual(scopeArgs("0-3,6-31", { rank: "full-check", env: {} },owner).slice(2, 4), [`--slice=${RANK_SLICES["full-check"]}`, `--property=CPUWeight=${CPU_WEIGHT["full-check"]}`]);
  assert.deepEqual(scopeArgs("0-3,6-31", { rank: "landing", env: { NTS_TOOLING_SLICE: "nts-r12345678.slice" } },owner).slice(2, 4), ["--slice=nts-r12345678.slice", "--quiet"]);
});

test("every run's root carries its rank's weight, and a slice nested in a run carries none", () => {
  assert.ok(rankRoot("nts-r12345678.slice") && rankRoot("nts-c0123456789abcdef.slice"), "an older launcher's root directly under nts.slice");
  for (const rank of PRIORITIES) {
    const root = `${RANK_SLICES[rank].slice(0, -6)}-r12345678.slice`;
    assert.ok(rankRoot(root), root);
    assert.ok(!rankRoot(RANK_SLICES[rank]), "a rank's own slice is not a run's root");
    assert.equal(rankOfSlice(root), rank);
    assert.ok(!rankRoot(`${root.slice(0, -6)}-s23456789.slice`));
  }
  assert.ok(!rankRoot("nts-r12345678-s23456789.slice") && !rankRoot("nts.slice"));
  for (const rank of PRIORITIES) assert.deepEqual(rankProperties("nts-r12345678.slice", rank), ["CPUWeight", "t", String(CPU_WEIGHT[rank])]);
  assert.deepEqual(rankProperties("nts-r12345678-s23456789.slice", "landing"), []);
});

test("each rank's slice is one component every slice grammar since #633 accepts, so an old commit can name its run inside it", () => {
  // The grammar at verified and before 11-20 was this same one (nts-scratch/1144/slice-grammar.txt).
  for (const rank of PRIORITIES) {
    assert.equal(toolingSlice({ NTS_TOOLING_SLICE: RANK_SLICES[rank] }), RANK_SLICES[rank]);
    const run = newToolingSlice(false, { NTS_TOOLING_SLICE: RANK_SLICES[rank] });
    assert.match(run, new RegExp(`^${RANK_SLICES[rank].slice(0, -6)}-r[a-z0-9]{8}\\.slice$`));
    assert.equal(rankOfSlice(run), rank);
    assert.match(newToolingSlice(false, {}, rank), new RegExp(`^${RANK_SLICES[rank].slice(0, -6)}-r`), "a run outside any run goes into its rank's slice");
  }
  assert.equal(new Set(Object.values(RANK_SLICES)).size, PRIORITIES.length);
  assert.equal(rankOfSlice("nts-r12345678.slice"), undefined);
});

test("a root slice that names no rank is refused by name before anything is created", () => {
  // Refused before busctl runs: an unranked root would silently compete at the default weight.
  assert.throws(() => startBoundSlice("nts-r12345678.slice", "nts-test-owner.scope"), /root slice nts-r12345678\.slice names no rank/);
  assert.throws(() => startBoundSlice("nts-r12345678.slice", "nts-test-owner.scope", { max: 2 ** 30 }), /names no rank/);
  assert.throws(() => startBoundSlice(`${RANK_SLICES.landing.slice(0, -6)}-r12345678.slice`, "nts-test-owner.scope", { rank: "agent" }),
    /lies in the landing rank's slice, but its launcher names the agent rank/, "a root in another rank's slice");
});

test("a job started outside nts.slice gets a scope of its own there, bound to the unit it was started in; one inside a run stays", () => {
  assert.equal(rankedScopeArgs("agent", {}, { cgroup: IN_A_RUN }), null);
  assert.ok(underRankSlice(IN_A_RUN) && !underRankSlice(AGENT_SHELL));
  const withoutUnit=(argv:string[]|null)=>argv?.filter(arg=>!arg.startsWith('--unit='));
  const entered=rankedScopeArgs("agent", {}, { cgroup: AGENT_SHELL });
  assert.ok(entered?.some(arg=>/^--unit=nts-r[a-z0-9]{8}\.scope$/.test(arg)));
  assert.deepEqual(withoutUnit(entered), ["--user", "--scope", "--quiet", "--collect", "--expand-environment=no",
    `--slice=${RANK_SLICES.agent}`, "--property=CPUWeight=100", "--property=BindsTo=tmux-spawn-1.scope", "--property=After=tmux-spawn-1.scope", "--"]);
  assert.deepEqual(withoutUnit(rankedScopeArgs("landing", { NTS_TOOLING_SLICE: "nts-r12345678.slice" }, { cgroup: IN_A_RUN, memoryMax: "1073741824" })),
    ["--user", "--scope", "--quiet", "--collect", "--expand-environment=no", "--slice=nts-r12345678.slice", "--property=BindsTo=nts-s34567890.scope",
      "--property=After=nts-s34567890.scope", "--property=MemoryMax=1073741824", "--property=MemorySwapMax=0", "--"], "a memory cap always takes a scope");
  assert.throws(() => rankedScopeArgs("agent", {}, { cgroup: "0::/user.slice/user-1000.slice/session-3.scope\n" }), /systemd-run --user --scope/,
    "a shell outside any user-manager unit is told the command to run instead");
});

test("the landing service and the full check's units ask for their rank's weight", () => {
  const args = serviceArgs("/srv/main", { PATH: "/usr/bin", HOME: "/home/u" });
  assert.ok(args.includes(`--slice=${RANK_SLICES.landing}`), args.join(" "));
  assert.equal(args[args.indexOf(`CPUWeight=${CPU_WEIGHT.landing}`) - 1], "-p", args.join(" "));
  assert.ok(lowPriority().includes(`CPUWeight=${CPU_WEIGHT["full-check"]}`));
});

function fixture(t: TestContext) {
  const root = newTestScratch("ranks"), units: string[] = [];
  const memory = ownMemory(join(root, "memory"), { availableKiB: 8 * 2 ** 20, totalKiB: 32 * 2 ** 20, resident: { kind: "live" } });
  const env = gateEnvironment(fixtureEnvironment(t, { NTS_MACHINE_JOB: undefined }), { run: join(root, "canonical"), standalone: true, owned: memory }).env;
  const scopes = new GateScopes(env,{rank:"agent"});
  t.after(() => {
    for (const unit of units) testUserManager("systemctl", ["stop", unit], { env: fixtureEnvironment(t) });
    stopToolingSlice(scopes.slice);
    removable(root); rmSync(root, { recursive: true, force: true });
  });
  /** A unit with these systemd-run placement arguments, moved into this test's slice. */
  const start = (placement: string[], command: string[], options: { owned?: NodeJS.ProcessEnv; service?: boolean } = {}) => {
    const unit = `nts-test-ranks-${randomUUID()}`; units.push(`${unit}.${options.service ? "service" : "scope"}`);
    const local = placement.map(arg => arg.startsWith("--slice=") ? `--slice=${scopes.slice}` : arg);
    const setenv = Object.entries({ ...env, ...options.owned }).filter((pair): pair is [string, string] => pair[1] !== undefined).map(([key, value]) => `--setenv=${key}=${value}`);
    const {child,ended:done,stopped}=startTestUnit([...(options.service ? [] : ["--scope"]), `--unit=${unit}`, "--collect", "--quiet",
      ...(options.service ? ["--wait", "--pipe", "--property=LimitCORE=0", "--property=TimeoutStopSec=5s", ...setenv] : []),
      ...local, "--", ...command], { env: { ...env, ...options.owned }});
    let out = "", err = "";
    child.stdout.setEncoding("utf8").on("data", data => { out += data; }); child.stderr.setEncoding("utf8").on("data", data => { err += data; });
    return { unit, done, ended:stopped,
      get stdout() { return out; }, get stderr() { return err; } };
  };
  return { root, memory, env, slice: scopes.slice, group: scopes.group, start };
}

/** The cpu.weight the kernel holds a unit's cgroup at, once the unit has one (cpu-limits.ts's identity-fenced reader). */
const weightOf = (unit: string): number | undefined => {
  const group = testUserManager("systemctl", ["show", unit, "--property=ControlGroup", "--value"]).stdout.trim();
  return group ? cpuControls(group).read().weight : undefined;
};
const IDLE = ["tail", "-f", "/dev/null"];

test("the kernel holds each rank's unit at its weight: a job's scope at its rank, and the landing service's unit at the landing's", async t => {
  const f = fixture(t);
  const ranked = (Object.fromEntries(PRIORITIES.map(rank => [rank, f.start(toolingSliceArgs({}, rank), IDLE)])) as Record<Priority, ReturnType<typeof f.start>>);
  // The landing service's own unit properties; its command a stand-in that waits.
  const service = serviceArgs(f.root, f.env), properties = service.flatMap((arg, at) => service[at - 1] === "-p" ? [`--property=${arg}`] : []);
  const landing = f.start([`--slice=${RANK_SLICE}`, ...properties], IDLE, { service: true });
  for (const rank of PRIORITIES) await waitFor(`the ${rank} scope`, () => weightOf(`${ranked[rank].unit}.scope`) !== undefined, { stopped: ranked[rank].ended });
  await waitFor("the landing service's stand-in", () => weightOf(`${landing.unit}.service`) !== undefined, { stopped: landing.ended });
  for (const rank of PRIORITIES) assert.equal(weightOf(`${ranked[rank].unit}.scope`), CPU_WEIGHT[rank], rank);
  assert.equal(weightOf(`${landing.unit}.service`), CPU_WEIGHT.landing);
});

const OBSERVATIONS = new URL("./host-observations.ts", import.meta.url).href, LIMITS = new URL("./scopes/memory-limits.ts", import.meta.url).href;

const TEST_UNIT = new URL("./test-unit.ts", import.meta.url).href, JOB_ADMISSION = new URL("./job-admission.ts", import.meta.url).href;
const RANKS = new URL("./ranks.ts", import.meta.url).href;
const CGROUP_MEMBERS = new URL("./test-cgroup-members.ts", import.meta.url).href;
const READ_OOM_SCORE = generatedJavaScript(`import {readOomScore as score} from ${JSON.stringify(RANKS)};`);
const READ_PLACEMENT = generatedJavaScript(`${READ_OOM_SCORE}
import {fixtureCgroup} from ${JSON.stringify(CGROUP_MEMBERS)};`);
const SCOPE_PROBE = generatedJavaScript(`${READ_PLACEMENT}
process.stdout.write(JSON.stringify({pid: process.pid, score: score(), parent: score(process.ppid),
  cgroup: fixtureCgroup(), argv: process.argv.slice(1)}));
process.exitCode = 17;`);

function oomUnit(t: TestContext, caller: Priority) {
  const root = newTestScratch("ranks-transition"), units: string[] = [];
  const slices = new Map<Priority, string>(), owner = requireOwnUnit();
  const memory = ownMemory(join(root, "memory"), {
    availableKiB: 8 * 2 ** 20, totalKiB: 32 * 2 ** 20, resident: { kind: "live" },
  });
  // Revoke the enclosing worker's placement in both the process values and
  // its canonical packet before this fixture names any slices of its own.
  const source = fixtureEnvironment(t, { NTS_TOOLING_SLICE: undefined, NTS_MACHINE_JOB: undefined, [PRIORITY_ENV]: undefined });
  const { env } = gateEnvironment(source, { run: join(root, "canonical"), standalone: true, owned: memory });
  t.after(() => {
    try {
      for (const unit of units) testUserManager("systemctl", ["stop", unit], { env });
      for (const slice of slices.values()) stopToolingSlice(slice);
    } finally { removable(root); rmSync(root, { recursive: true, force: true }); }
  });
  const sliceFor = (rank: Priority): string => {
    const existing = slices.get(rank);
    if (existing !== undefined) return existing;
    const slice = childSlice(RANK_SLICES[rank], unitComponent("t"));
    startBoundSlice(slice, owner, { rank });
    slices.set(rank, slice);
    return slice;
  };
  const unitArgs = (rank: Priority, command: string[], extra: NodeJS.ProcessEnv = {}) => {
    const unit = `nts-test-ranks-transition-${randomUUID()}`;
    units.push(unit);
    const child = { ...env };
    assignTestValues(child, extra);
    const setenv = Object.entries(child).flatMap(([key, value]) => value === undefined ? [] : [`--setenv=${key}=${value}`]);
    return [`--slice=${sliceFor(rank)}`, `--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet", "--expand-environment=no",
      "--property=LimitCORE=0", "--property=CPUAffinity=0-3 6-31",
      ...setenv, "--", ...command];
  };
  const launch = async (code: string, extra?: NodeJS.ProcessEnv) =>
    await startTestUnit(unitArgs(caller, [process.execPath, "--input-type=module", "-e", code], extra), { env }).ended;
  return { root, sliceFor, unitArgs, launch };
}

for (const [caller, destination] of [["landing", "full-check"], ["full-check", "landing"]] as const) {
  test(`a test service started by ${caller} takes its explicit ${destination} slice's OOM score`, async t => {
    const f = oomUnit(t, caller);
    const payload = generatedJavaScript(`${READ_PLACEMENT}
process.stdout.write(JSON.stringify({score: score(), cgroup: fixtureCgroup()}));`);
    const args = f.unitArgs(destination, [process.execPath, "--input-type=module", "-e", payload]);
    if (caller === "full-check") args.splice(0, 1, "--slice", f.sliceFor(destination));
    const result = await f.launch(generatedJavaScript(`${READ_PLACEMENT}
import {spawnTestUnit} from ${JSON.stringify(TEST_UNIT)};
import assert from "node:assert/strict";
const service = spawnTestUnit(${JSON.stringify(args)});
assert.equal(service.status, 0, service.stderr);
process.stdout.write(JSON.stringify({caller: score(), callerGroup: fixtureCgroup(), service: JSON.parse(service.stdout)}));`));
    assert.equal(result.status, 0, result.stderr);
    const seen = JSON.parse(result.stdout) as { caller: number; callerGroup: string; service: { score: number; cgroup: string } };
    t.diagnostic(result.stdout);
    assert.ok(seen.callerGroup.includes(`/${f.sliceFor(caller)}/`), seen.callerGroup);
    assert.ok(seen.service.cgroup.includes(`/${f.sliceFor(destination)}/`), seen.service.cgroup);
    assert.deepEqual([seen.caller, seen.service.score], [OOM_SCORE[caller], OOM_SCORE[destination]]);
  });
}

for (const [caller, destination, route] of [
  ["landing", "full-check", "new"], ["full-check", "landing", "new"],
  ["full-check", "landing", "capped"], ["landing", "landing", "new"], ["full-check", "landing", "refused"],
] as const) {
  test(`a ${route} admitted ${destination} scope from ${caller} places its payload's OOM score`, async t => {
    const f = oomUnit(t, caller);
    // The nightly-style route deliberately omits the slice grant so admit
    // creates its own root at the explicitly requested full-check rank.
    const destinationSlice = caller === "landing" && destination === "full-check" ? undefined : f.sliceFor(destination);
    const preload = join(f.root, "observe-shim.mjs"), marker = join(f.root, "shim-pid");
    // Node loads the preload in the scope before the shim can exec. A same-rank
    // route must leave no marker, and a cross-rank route must keep this PID.
    writeFileSync(preload, generatedJavaScript(`import fs from "node:fs";
import {basename} from "node:path";
import {syncBuiltinESMExports} from "node:module";
if (process.argv[1] === ${JSON.stringify(ADMIT)} && process.argv[2] === "--exec-in-rank") {
  fs.writeFileSync(${JSON.stringify(marker)}, String(process.pid));
  if (${route === "refused"}) {
    const write = fs.writeFileSync;
    fs.writeFileSync = (path, ...args) => {
      if (typeof path === "string" && basename(path) === "oom_score_adj") throw Error("EACCES: fixture OOM ceiling");
      return write(path, ...args);
    };
    syncBuiltinESMExports();
  }
}`));
    const args = [ADMIT, "--key", "ranks-oom-transition", ...(route === "capped" ? ["--memory-max", "256M"] : []),
      "--", process.execPath, "--input-type=module", "-e", SCOPE_PROBE, "spaced argument", "$literal"];
    const result = await f.launch(generatedJavaScript(`${READ_PLACEMENT}
import {spawnSync} from "node:child_process";
import {JOB_ENV,leaveStarted,lineDir,newJobId,processIdentity,STARTED_VERSION,writeStarted} from ${JSON.stringify(new URL("./live-admission.ts",import.meta.url).href)};
const dir=lineDir(), outer=${route==="capped"} ? newJobId(dir) : undefined;
if(outer){
  writeStarted(dir,{version:STARTED_VERSION,id:outer,rank:${JSON.stringify(caller)},what:"ranks outer",key:null,
    owner:processIdentity(process.pid),measure:{tree:process.pid},peakBytes:null,toCome:null,since:new Date().toISOString()});
  process.env[JOB_ENV]=outer;
}
const result = spawnSync(process.execPath, ${JSON.stringify(args)}, {encoding: "utf8"});
if(outer)leaveStarted(dir,outer);
process.stdout.write(JSON.stringify({caller: score(), callerGroup: fixtureCgroup(), slice: process.env.NTS_TOOLING_SLICE ?? null,
  status: result.status, stdout: result.stdout, stderr: result.stderr}));`),
      { [PRIORITY_ENV]: destination, NTS_TOOLING_SLICE: destinationSlice, NODE_OPTIONS: `--import=${pathToFileURL(preload).href}` });
    assert.equal(result.status, 0, result.stderr);
    const seen = JSON.parse(result.stdout) as { caller: number; callerGroup: string; slice: string | null; status: number; stdout: string; stderr: string };
    t.diagnostic(result.stdout);
    assert.equal(seen.caller, OOM_SCORE[caller]);
    assert.ok(seen.callerGroup.includes(`/${f.sliceFor(caller)}/`), seen.callerGroup);
    assert.equal(seen.slice, destinationSlice ?? null);
    if (route === "refused") {
      assert.equal(seen.status, 125);
      assert.equal(seen.stdout, "", "the refused shim did not run the payload");
      assert.match(seen.stderr, /cannot place scope OOM score from full-check to landing: wanted 100, actual 700: write refused: Error: EACCES/);
      assert.ok(existsSync(marker), "the refusal came from the scope's shim");
      return;
    }
    assert.equal(seen.status, 17, seen.stderr);
    const probe = JSON.parse(seen.stdout) as { pid: number; score: number; parent: number; cgroup: string; argv: string[] };
    assert.ok(probe.cgroup.includes(`/${destinationSlice ?? RANK_SLICES[destination]}/`), probe.cgroup);
    assert.deepEqual(probe.argv, ["spaced argument", "$literal"]);
    assert.deepEqual([probe.parent, probe.score], [OOM_SCORE[caller], OOM_SCORE[destination]]);
    if (caller === destination) assert.equal(existsSync(marker), false, "same-rank admission has no exec shim");
    else assert.equal(Number(readFileSync(marker, "utf8")), probe.pid, "the payload keeps the shim's PID");
  });
}

test("scope OOM placement refuses a write that reads back the caller's score", () => {
  assert.throws(() => placeScopedOom("landing", "full-check", { write: () => {}, read: () => "100\n" }),
    /cannot place scope OOM score from landing to full-check: wanted 700, actual 100/);
});

for (const rank of PRIORITIES) test(`a ${rank} parent passes its OOM score to a test service and an admitted job scope`, async t => {
  const root = newTestScratch("ranks-oom");
  let stop = () => {};
  t.after(() => {
    try { stop(); }
    finally { removable(root); rmSync(root, { recursive: true, force: true }); }
  });
  // The incident's service was seven slices below its rank slice.
  // Each started from the top, bound to the one above it, as the gate starts them.
  const components = [unitComponent("r"), unitComponent("r"), "w", unitComponent("c"), "w5", unitComponent("r"), unitComponent("t")];
  const chain = components.reduce<string[]>((slices, component) => [...slices, childSlice(slices.at(-1) ?? RANK_SLICES[rank], component)], []);
  const slice = chain.at(-1)!;
  const parent = `nts-test-ranks-parent-${randomUUID()}`, service = `nts-test-bench-session-${randomUUID()}`;
  const memory = ownMemory(join(root, "memory"), {
    availableKiB: 8 * 2 ** 20, totalKiB: 32 * 2 ** 20, resident: { kind: "live" },
  });
  const plan = gateEnvironment(fixtureEnvironment(t), { run: join(root, "canonical"), standalone: true, owned: {
    ...memory, NTS_TOOLING_SLICE: slice, [PRIORITY_ENV]: rank,
  } });
  const env = plan.env;
  stop = () => {
    for (const unit of [service, parent]) testUserManager("systemctl", ["stop", unit], { env });
    stopToolingSlice(chain[0]!);
  };
  chain.forEach((at, index) => startBoundSlice(at, index ? chain[index - 1]! : requireOwnUnit(), { rank }));
  const privateEnv = { ...env };
  assignTestValues(privateEnv, { [PRIORITY_ENV]: "full-check" });
  const setenv = (values: NodeJS.ProcessEnv) => Object.entries(values).flatMap(([key, value]) => value === undefined ? [] : [`--setenv=${key}=${value}`]);
  const direct = generatedJavaScript(`${READ_OOM_SCORE}
import {admitJob} from ${JSON.stringify(JOB_ADMISSION)};
import {spawnSync} from "node:child_process";
import assert from "node:assert/strict";
const before = score();
const admission = await admitJob({key: "ranks-oom-service", what: "test service with a private admission role"});
const admitted = score();
admission.release();
await admission.closed;
const scoped = spawnSync(process.execPath, ${JSON.stringify([ADMIT, "--key", "ranks-oom-scope", "--", process.execPath, "--input-type=module", "-e",
  `${READ_OOM_SCORE}
import {fixtureCgroup} from ${JSON.stringify(CGROUP_MEMBERS)};
process.stdout.write(JSON.stringify({score: score(), cgroup: fixtureCgroup()}));`])}, {encoding: "utf8"});
assert.equal(scoped.status, 0, scoped.stderr);
process.stdout.write(JSON.stringify({before, admitted, scoped: JSON.parse(scoped.stdout)}));`);
  const launch = generatedJavaScript(`${READ_OOM_SCORE}
import {spawnTestUnit} from ${JSON.stringify(TEST_UNIT)};
import assert from "node:assert/strict";
const service = spawnTestUnit(${JSON.stringify([
  `--slice=${slice}`, `--unit=${service}`, "--collect", "--wait", "--pipe", "--quiet", "--expand-environment=no",
  "--property=LimitCORE=0", "--property=CPUAffinity=0-3 6-31",
  ...setenv(privateEnv),
  "--", process.execPath, "--input-type=module", "-e", direct,
])});
assert.equal(service.status, 0, service.stderr);
process.stdout.write(JSON.stringify({parent: score(), service: JSON.parse(service.stdout)}));`);
  const { ended } = startTestUnit([
    `--slice=${slice}`, `--unit=${parent}`, "--collect", "--wait", "--pipe", "--quiet", "--expand-environment=no",
    "--property=LimitCORE=0", "--property=CPUAffinity=0-3 6-31",
    `--property=${oomScoreProperty(rank)}`, ...setenv(env), "--", process.execPath, "--input-type=module", "-e", launch,
  ], { env });
  const result = await ended;
  assert.equal(result.status, 0, result.stderr);
  const seen = JSON.parse(result.stdout) as { parent: number; service: { before: number; admitted: number; scoped: { score: number; cgroup: string } } };
  t.diagnostic(result.stdout);
  assert.ok(seen.service.scoped.cgroup.includes(`/${slice}/`), seen.service.scoped.cgroup);
  assert.match(seen.service.scoped.cgroup, /\/nts-job-[^/]+\.scope$/);
  const expected = OOM_SCORE[rank];
  assert.deepEqual([seen.parent, seen.service.before, seen.service.admitted, seen.service.scoped.score], [expected, expected, expected, expected]);
});

test("an admitted job runs in a slice of its own inside its run's slice, under its cap, and the peak it records is its slice's", async t => {
  const f = fixture(t), report = join(f.root, "report.json"), release = join(f.root, "release");
  writeFileSync(release, "");
  // The job: hold 256 MiB; say where it runs, its slice's limits and the peak its scope saw; wait to be released.
  const body = "const fs=require('node:fs'),held=Buffer.alloc(256*2**20,1);(async()=>{"
    + "const {hostObservations}=await import(process.argv[3]),{readLimits}=await import(process.argv[4]);"
    + "const host=hostObservations({}),group=host.ownCgroup(),meter=host.ownScopeMemoryPeak(),slice=group.slice(0,group.lastIndexOf('/'));"
    + "const watcher=fs.watch(process.argv[2],()=>{watcher.close();fs.writeFileSync(process.argv[1],JSON.stringify({pid:process.pid,group,limits:readLimits(slice),peak:meter.read(),held:held.length}));});"
    + "fs.writeFileSync(process.argv[1]+'.ready',String(process.pid));})();";
  // Started outside nts.slice, as from an agent's shell; admit.ts is the unit's main
  // process, and it supervises the job, which runs in a scope of a slice of its own.
  const job = f.start([], [process.execPath, ADMIT, "--key", "ranks-move", "--memory-max", "1G", "--", process.execPath, "-e", body, report, release, OBSERVATIONS, LIMITS],
    { service: true, owned: { NTS_TOOLING_SLICE: f.slice } });
  await waitFor("the job and its sampler to observe its allocation", () => existsSync(report + ".ready")
    && (lineView(f.memory.NTS_MEMORY_LEDGER).started[0]?.sampledPeak ?? 0) >= 256 * MiB, { stopped: job.ended });
  const mainPid = testUserManager("systemctl", ["show", `${job.unit}.service`, "--property=MainPID", "--value"]).stdout.trim();
  assert.notEqual(readFileSync(report + ".ready", "utf8"), mainPid, "admit.ts stays beside its command to supervise it");
  writeFileSync(release, "finish");
  assert.equal((await job.done).status,0,job.stderr);
  const seen = JSON.parse(readFileSync(report, "utf8")) as { pid: number; group: string; limits: { max: number; swap: number }; peak: number; held: number };
  assert.match(seen.group, new RegExp(`/${f.slice.slice(0, -6).replaceAll(".", "\\.")}-r[a-z0-9]{8}\\.slice/nts-job-[^/]+\\.scope$`), "a slice of its own, inside its run's slice");
  assert.deepEqual([seen.limits.max, seen.limits.swap], [2 ** 30, 0], "the slice holds its --memory-max, without swap");
  const recorded = readCostHistory(historyFile(f.memory)).jobs.get("ranks-move")!.observations.at(-1)!.peak;
  assert.ok(recorded >= 256 * MiB, `the recorded peak ${recorded} holds the job's allocation`);
  assert.ok(Math.abs(recorded - seen.peak) <= seen.peak / 4,
    `the recorded peak (${(recorded / MiB).toFixed(0)} MiB) follows the job's own scope (${(seen.peak / MiB).toFixed(0)} MiB)`);
  assert.deepEqual(lineView(f.memory.NTS_MEMORY_LEDGER), { waiting: [], started: [] }, "the job left the register");
});
