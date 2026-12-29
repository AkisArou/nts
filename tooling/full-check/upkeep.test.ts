import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { spawnSync } from "node:child_process";
import { appendFileSync, closeSync, constants, openSync, readSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { gateCpus, inheritedCpus } from "../gate/affinity.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { ownMemory } from "../gate/test-memory.ts";
import { generatedJavaScript } from "../gate/generated-javascript.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { testScratch } from "../gate/test-scratch.ts";
import { testUserManager } from "../gate/test-unit.ts";
import { TEST_HANG_MS } from "../gate/test-wait.ts";
import { systemdUnits, writeOutcome, type Units } from "./background.ts";
import { stubUnits } from "./repository-fixture.ts";
import { lowPriority } from "./unit.ts";
import { MAINTENANCE_OWNERS, runUpkeepOwners, startUpkeepPass, UPKEEP_BOUNDS_S, UPKEEP_OWNERS, UPKEEP_PASS_UNIT, upkeepUnit, type MaintenanceOwner, type OwnerRun, type UpkeepOwner } from "./upkeep.ts";

test("each owner runs once, cheap bounded owners first, and one owner's failure or timeout never stops the next", async () => {
  const ran: [UpkeepOwner, number][] = [], lines: string[] = [];
  let clock = 0;
  const outcomes: Record<UpkeepOwner, () => OwnerRun> = {
    "node-cache": () => ({ state: "PASS" }),
    cleanup: () => ({ state: "INSTRUMENT", why: "timed out after 1500 s, its unit stopped" }),
    pool: () => { throw Error("tree resource lock is held"); },
  };
  await assert.rejects(runUpkeepOwners(async (owner, bound) => {
    assert.ok(owner !== "count");
    ran.push([owner, bound]);
    clock += bound * 1000;
    return outcomes[owner]();
  }, line => lines.push(line), () => clock), {
    message: "cleanup timed out after 1500 s, its unit stopped; pool tree resource lock is held",
  });
  assert.deepEqual(ran, UPKEEP_OWNERS.map(owner => [owner, UPKEEP_BOUNDS_S[owner]]));
  assert.deepEqual(ran.map(([owner]) => owner), ["node-cache", "cleanup", "pool"]);
  assert.equal(Object.values(UPKEEP_BOUNDS_S).reduce((sum, bound) => sum + bound, 0), 60 * 60, "the hour's upkeep minutes, divided");
  assert.deepEqual(lines, [
    "upkeep node-cache: starts, bound 600 s", "upkeep node-cache: PASS in 600.0 s",
    "upkeep cleanup: starts, bound 1500 s", "upkeep cleanup: INSTRUMENT -- timed out after 1500 s, its unit stopped, after 1500.0 s",
    "upkeep pool: starts, bound 1500 s", "upkeep pool: INSTRUMENT -- tree resource lock is held, after 1500.0 s",
  ]);
});

test("the full count alone waits for the machine line, with its own bound", async () => {
  const ran: [MaintenanceOwner, number][] = [];
  await runUpkeepOwners(async (owner, bound) => { ran.push([owner, bound]); return { state: "PASS" }; }, () => {}, () => 0, MAINTENANCE_OWNERS);
  assert.deepEqual(ran, [["count", 1800]]);
});

test("one upkeep pass runs at a time, and the next survey says how the last one ended", t => {
  const units = stubUnits(), dir = testScratch(t, "upkeep-pass"), printed: string[] = [];
  const hour = () => startUpkeepPass({ units, command: ["pass"], cwd: dir, dir, print: text => printed.push(text), now: new Date(0) });
  const end = (outcome?: { status: number; why?: string }) => units.finish(UPKEEP_PASS_UNIT, spec => {
    appendFileSync(spec.log, "upkeep pool: PASS\n");
    if (outcome) writeOutcome(spec.command.at(-1)!.replace("--outcome=", ""), outcome);
  });
  assert.deepEqual(hour(), {});
  assert.deepEqual(hour(), { notice: "the last pass still runs" });
  assert.equal(units.specs.length, 1);
  assert.deepEqual(units.specs[0]!.properties, ["IOSchedulingClass=idle"]);
  end({ status: 0 });
  assert.deepEqual(hour(), {});
  assert.deepEqual(printed, ["upkeep pool: PASS\n"]);
  end({ status: 1, why: "cleanup exited 1" });
  assert.deepEqual(hour(), { red: "cleanup exited 1" });
  end();
  assert.deepEqual(hour(), { red: "the last pass ended without an outcome" });
  end({ status: 0 });
  units.start = () => "no user manager";
  assert.deepEqual(hour(), { red: "this hour's pass did not start: no user manager" });
});

function ownedPrefix(t: TestContext): string {
  const prefix = `nts-test-upkeep-${randomUUID().slice(0, 8)}`;
  // A unit whose stop spared a process (the control this test is) is failed,
  // not running: its leftovers are signalled by the unit's name, then it goes.
  t.after(() => {
    for (const owner of UPKEEP_OWNERS) for (const verb of ["kill", "stop", "reset-failed"])
      testUserManager("systemctl", [verb, `${prefix}-${owner}.service`], { env: fixtureEnvironment(t), phase: "tooling-cleanup" });
  });
  return prefix;
}

// An owner's work, as its unit runs it: it says what it is doing, then
// either writes its outcome as its last act, or blocks with a child of its
// own. The child holds the write end of a FIFO the test reads, and stays
// alive on a listening socket of its own, whatever becomes of its parent.
// The blocked owner tells systemd it is ready once that child runs.
const OUTCOME = new URL("./background.ts", import.meta.url).href;
const CHILD = "const fs=require('node:fs');const fd=fs.openSync(process.argv[1],'w');fs.writeSync(fd,'alive\\n');"
  // An abstract socket: a run's scratch path can pass the 108-byte socket path limit.
  + "require('node:net').createServer().listen('\\0'+process.argv[2],()=>process.stdout.write('ready\\n'));";
const work = (blocks: boolean, fifo: string, socketName: string) => generatedJavaScript(`
const {spawn,spawnSync}=require("node:child_process");
const outcome=process.argv.find(arg=>arg.startsWith("--outcome=")).slice(10);
console.log("cleanup: reading summaries");
if(${blocks}){
  const child=spawn(process.execPath,["-e",${JSON.stringify(CHILD)},${JSON.stringify(fifo)},${JSON.stringify(socketName)}],{stdio:["ignore","pipe","inherit"]});
  child.stdout.once("data",()=>{
    console.log("cleanup: a child of its own runs");
    if(spawnSync("systemd-notify",["--ready"],{stdio:"inherit"}).status!==0)process.exit(1);
  });
}else import(${JSON.stringify(OUTCOME)}).then(({writeOutcome})=>writeOutcome(outcome,{status:0}));`);

test("an owner blocked past its bound is stopped with its whole cgroup and named, and the owners after it still run", async t => {
  const dir = testScratch(t, "upkeep-units"), prefix = ownedPrefix(t), fifo = join(dir, "child-holds");
  const made = spawnSync("mkfifo", [fifo], { encoding: "utf8" });
  assert.equal(made.status, 0, made.stderr);
  // Opened before the owner starts, so the child's open for writing never waits.
  const reader = openSync(fifo, constants.O_RDONLY | constants.O_NONBLOCK);
  t.after(() => closeSync(reader));
  const real = systemdUnits(rank => lowPriority(gateCpus(inheritedCpus()), rank));
  // systemd counts RuntimeMaxSec from a notify unit's readiness, so the bound
  // starts at the event this control needs, however slowly the machine gets there.
  const readiness = ["Type=notify", "NotifyAccess=all", `TimeoutStartSec=${TEST_HANG_MS}ms`];
  const units: Units = { ...real, start: spec => real.start(spec.name === `${prefix}-cleanup`
    ? { ...spec, properties: [...spec.properties ?? [], ...readiness] } : spec) };
  // This control's subject is a unit's real lifetime, so its clock is live.
  const clock = hostObservations(ownMemory(join(dir, "observations"), { clock: { kind: "live" } })).now;
  const printed: string[] = [], lines: string[] = [];
  await assert.rejects(runUpkeepOwners((owner, bound) => upkeepUnit(owner, owner === "cleanup" ? 5 : bound, {
    units, prefix, dir: join(dir, "upkeep"), cwd: dir, clock, print: text => printed.push(text),
    command: [process.execPath, "-e", work(owner === "cleanup", fifo, `${prefix}-child`), "--"],
  }), line => lines.push(line), clock), { message: "cleanup timed out after 5 s, its unit stopped" });
  assert.deepEqual(lines.filter(line => !line.includes("starts")).map(line => line.replace(/ in [\d.]+ s$|, after [\d.]+ s$/, "")), [
    "upkeep node-cache: PASS",
    "upkeep cleanup: INSTRUMENT -- timed out after 5 s, its unit stopped",
    "upkeep pool: PASS",
  ]);
  assert.deepEqual(printed.map(text => text.trim()), ["cleanup: reading summaries",
    "cleanup: reading summaries\ncleanup: a child of its own runs", "cleanup: reading summaries"],
    "each owner's own lines reach the journal, the stopped one's too");
  // The child wrote once; end of file then says no writer is left: the
  // unit's stop took its child too. A surviving child reads as EAGAIN.
  const buffer = Buffer.alloc(64);
  assert.equal(buffer.toString("utf8", 0, readSync(reader, buffer)), "alive\n");
  assert.equal(readSync(reader, buffer), 0, "no process of the stopped unit survives it");
});
