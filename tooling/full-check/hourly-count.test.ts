import assert from "node:assert/strict";
import { appendFileSync, lstatSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { gateEnvironment } from "../gate/canonical-environment.ts";
import { versionedRecord } from "../gate/state-file.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { admitLive, enterLine, leaveLine, lineDir, readLine } from "../gate/live-admission.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { ownMemory } from "../gate/test-memory.ts";
import { testScratch } from "../gate/test-scratch.ts";
import { readOutcome } from "./background.ts";
import { count, type CountInput, type Keep } from "./count.ts";
import { dispatchCountCommand, type CountCommandEffects } from "./service.ts";
import { layout, readCount } from "./state.ts";
import { UPKEEP_PASS_UNIT } from "./upkeep.ts";
import { COUNT_DISPATCH_UNIT, COUNT_MAINTENANCE_UNIT, countMaintenanceServiceText, countServiceText, countTimerText } from "./unit.ts";

const HOUR = 60 * 60_000, EPOCH = Date.UTC(2026, 11, 20, 2);

function commandFromUnit(text: string): string[] {
  const flag = /^ExecStart=.* "(--count(?:-[a-z]+)?)"$/m.exec(text)?.[1];
  assert.ok(flag, text);
  return [flag];
}

function fixture(t: TestContext, held = false, fault?: "count" | "survey" | "node-cache") {
  const root = testScratch(t, "hourly-count"), cache = join(root, "cache"), paths = layout(cache), clock = join(root, "clock");
  const healthy = join(cache, "nts-landing");
  mkdirSync(healthy, { recursive: true });
  const keep: Record<string, Keep> = {
    "nts-landing": { kind: "folders", why: "private count control" },
    "nts-full-check": { kind: "kept", why: "private count reports" },
  };
  let time = 0, wake: (() => void) | undefined;
  const now = () => new Date(EPOCH + time);
  const input = (failRead = false): CountInput => ({
    cache, now: +now(), plan: "", local: [], remote: [], pulls: [], issues: [], worktrees: [],
    shared: root, slices: [], activeUnits: [],
    folderStat: path => {
      if (failRead && path === healthy) throw Object.assign(Error(`EIO: lstat ${path}`), { code: "EIO" });
      return lstatSync(path);
    },
  });
  const lines: string[] = [], log = (line: string) => lines.push(line);
  writeFileSync(clock, "0");
  const { env } = gateEnvironment(fixtureEnvironment(t), { run: join(root, "run"), owned: ownMemory(join(root, "memory"), {
    wallClock: { kind: "fixed", now: EPOCH }, clock: { kind: "file", file: clock },
  }) });
  const host = hostObservations(env), dir = lineDir(env);
  const agent = held ? enterLine(dir, { rank: "agent", what: "agent compiler control", id: "agent", arrived: 0,
    pid: 41, boot: "private-boot", start: "1" }) : undefined;
  if (agent) t.after(() => leaveLine(agent));

  const options = { node: process.execPath, flock: "/usr/bin/flock", layout: paths, env };
  const hourly = countServiceText(options), maintenance = countMaintenanceServiceText(options);
  const separate = hourly.includes(`Wants=${COUNT_MAINTENANCE_UNIT}.service`);
  const startMinutes = Number(/^TimeoutStartSec=(\d+)min$/m.exec(hourly)?.[1]);
  const oldUnitStop = new AbortController();
  const ready = Promise.withResolvers<void>();
  const children = new Map<string, Promise<number>>();
  const state = { admits: 0, releases: 0, dispatches: 0, requests: 0, unlocks: 0, scopeClosed: 0, cleanups: 0, cacheTrims: 0 };
  const measured = "/private/count-maintenance.slice";
  const fx: CountCommandEffects = {
    root: paths.controller, layout: paths, env, now, log,
    surveyInput: now => {
      if (fault === "survey") throw Error("accepted main plan unavailable");
      return { ...input(), now };
    },
    full: () => ({
      file: paths.count, now, log, stopSlices: () => [],
      count: () => count(input(fault === "count"), keep),
    }),
    upkeep: () => ({
      log,
      prunePool: () => [],
      pruneNodeCache: () => {
        state.cacheTrims++;
        if (fault === "node-cache") throw Error("retention lock unavailable");
        return {root, state: "missing", removed: 0, removedBytes: 0, kept: 0, keptBytes: 0, changed: 0, skipped: 0, errors: []};
      },
      cleanup: () => { state.cleanups++; return { lines: [], removed: [], complete: true }; },
    }),
    owners: {
      clock: host.now,
      print: text => lines.push(...text.trim().split("\n").filter(Boolean)),
      wait: async () => { await Promise.all([...children].flatMap(([name, child]) => name === UPKEEP_PASS_UNIT ? [] : [child])); },
      units: {
        start: spec => {
          const output = (line: string) => appendFileSync(spec.log, line + "\n");
          const owner = dispatchCountCommand(spec.command.slice(spec.command.findIndex(argument => argument.endsWith("/service.ts")) + 1), {
            ...fx, log: output,
            upkeep: () => ({ ...fx.upkeep(), log: output }),
            full: () => ({ ...fx.full(), log: output }),
          }).finally(() => { children.delete(spec.name); });
          children.set(spec.name, owner);
          return null;
        },
        running: name => children.has(name),
      },
    },
    followController: () => null,
    flock: () => "/usr/bin/flock",
    releaseBootstrapLock: () => { state.unlocks++; },
    admit: async (job, options) => {
      if (separate) {
        assert.deepEqual(options?.measure, { cgroup: measured });
        assert.equal(state.unlocks, 1, "the bootstrap released the tree lock before admission");
      }
      const start = await admitLive({
        rank: "full-check", what: job.what, dir, host, report: options?.report,
        signal: options?.signal ?? oldUnitStop.signal,
        self: { pid: 43, boot: "private-boot", start: "1" }, alive: () => true,
        wait: () => new Promise<void>(resolve => { wake = resolve; ready.resolve(); }),
      });
      state.admits++;
      return { id: start.id, inherited: false, env: {}, release: () => { state.releases++; }, closed: Promise.resolve() };
    },
    scope: () => ({
      cgroup: measured,
      async run(spec) {
        assert.equal(state.admits, 1);
        assert.equal(spec.name, COUNT_DISPATCH_UNIT);
        assert.equal(spec.cwd, paths.controller);
        assert.deepEqual(spec.command.slice(0, 5), ["/usr/bin/flock", "--shared", "--wait", "60", paths.controllerLock]);
        state.dispatches++;
        try {
          const status = await dispatchCountCommand(spec.command.slice(7), fx);
          return status === 0 ? null : `exit ${status}`;
        } catch (error) {
          return String(error);
        }
      },
      close: () => { state.scopeClosed++; },
    }),
  };

  let job: Promise<number | Error> | undefined;
  const capture = (error: unknown) => error instanceof Error ? error : Error(String(error));
  const surveyOnly = () => dispatchCountCommand(commandFromUnit(hourly), fx).catch(capture);
  const tick = () => {
    if (separate && !job) {
      state.requests++;
      job = dispatchCountCommand(commandFromUnit(maintenance), fx).catch(capture);
    }
    return surveyOnly();
  };
  const advance = (to: number) => {
    time = to;
    writeFileSync(clock, String(time));
    if (!separate && time >= startMinutes * 60_000) oldUnitStop.abort(Error("start operation timed out"));
    wake?.();
  };
  return { paths, separate, lines, now, state, dir, tick, surveyOnly, advance, ready: ready.promise,
    pass: () => children.get(UPKEEP_PASS_UNIT), job: () => job, releaseLine: () => { if (agent) leaveLine(agent); } };
}

for (const held of [true, false]) test(held
  ? "hourly activations publish through a seven-hour hold and name starvation"
  : "an empty line admits the generated maintenance command and both counts publish", async t => {
  const f = fixture(t, held);
  assert.match(countTimerText(), /^OnCalendar=hourly$/m);
  const activation = f.tick();
  if (held) {
    // Let the old command complete its bounded upkeep and actually enter the line.
    if (!f.separate) await f.ready;
    f.advance(31 * 60_000);
    await activation;
    assert.ok(f.lines.some(line => /^count: (?:(?:PASS|FAIL|INSTRUMENT) -- \d+ red line\(s\)|SKIP -- .+)/.test(line)),
      "the first hourly activation must publish a verdict or a named skip while the line is held");
    for (let hour = 1; hour <= 7; hour++) {
      f.advance(hour * HOUR);
      await Promise.resolve();
      await f.pass();
      assert.equal(await f.tick(), 0);
      const light = readCount(f.paths.lightCount);
      assert.equal(light?.at, f.now().toISOString());
      assert.equal(light?.verdict, hour > 6 ? "FAIL" : "PASS");
      assert.match(light!.lines.join("\n"), new RegExp(`waiting in the machine line for ${hour * 60} min.*agent compiler control`));
    }
    assert.deepEqual(readLine(f.dir, () => true).map(row => row.what), ["agent compiler control", "hourly count maintenance"]);
    assert.equal(f.state.admits, 0);
    assert.equal(f.state.dispatches, 0);
    await f.pass();
    assert.equal(f.state.cleanups, 8, "every hour's pass cleans up while the machine is short of memory and the count waits in the line");
    assert.equal(f.state.cacheTrims, 8);
    assert.equal(readCount(f.paths.count), null);
    f.releaseLine();
    f.advance(7 * HOUR + 1);
  }
  assert.equal(await activation, 0);
  assert.equal(await f.job(), 0);
  await f.pass();
  assert.deepEqual(f.state, { admits: 1, releases: 1, dispatches: 1, requests: 1, unlocks: 1, scopeClosed: 1, cleanups: held ? 8 : 1, cacheTrims: held ? 8 : 1 });
  assert.equal(readCount(f.paths.lightCount)?.verdict, held ? "FAIL" : "PASS");
  assert.equal(readCount(f.paths.count)?.verdict, "PASS");
  assert.ok(f.lines.includes("maintenance: PASS"));
});

test("a failed count keeps the prior maintenance completion time", async t => {
  const f = fixture(t, false, "count"), previous = new Date(EPOCH - HOUR).toISOString();
  versionedRecord(f.paths.countMaintenance, 1, { version: 1, first: previous, since: previous,
    completed: previous, phase: "finished", reason: "previous maintenance pass" });
  assert.equal(await f.tick(), 0);
  assert.match(String(await f.job()), /count exited 1/);
  const report = readCount(f.paths.count);
  assert.equal(report?.verdict, "INSTRUMENT");
  assert.match(report!.lines.join("\n"), /not counted: EIO: lstat .*nts-landing/);
  assert.equal(readOutcome(join(f.paths.upkeep, "count.outcome.json"))?.status, 1);
  assert.deepEqual(JSON.parse(readFileSync(f.paths.countMaintenance, "utf8")).completed, previous);
  assert.ok(!f.lines.includes("maintenance: PASS"));
});

test("an unavailable generated survey publishes a named skip", async t => {
  const f = fixture(t, false, "survey");
  assert.equal(await f.tick(), 0);
  assert.ok(f.lines.includes("count: SKIP -- accepted main plan unavailable"));
  assert.equal(readCount(f.paths.lightCount)?.verdict, "SKIP");
  assert.equal(await f.job(), 0);
});

test("a pass whose cache trim fails still cleans up, and is red in the next survey", async t => {
  const f = fixture(t, false, "node-cache");
  assert.equal(await f.tick(), 0);
  assert.equal(await f.pass(), 1);
  assert.equal(f.state.cleanups, 1);
  assert.equal(readCount(f.paths.lightCount)?.verdict, "PASS");
  assert.equal(await f.surveyOnly(), 0);
  const report = readCount(f.paths.lightCount);
  assert.equal(report?.verdict, "FAIL");
  assert.match(report!.lines.join("\n"), /^upkeep: node-cache exited 1$/m);
  assert.ok(f.lines.some(line => /^last upkeep pass: upkeep cleanup: PASS/.test(line)));
  assert.equal(await f.job(), 0);
});

test("a maintenance service that never reports an attempt becomes a named failure", async t => {
  const f = fixture(t);
  // The timer's survey command still runs if its Wants dependency cannot start.
  for (const hours of [0, 6, 7]) {
    f.advance(hours * HOUR);
    assert.equal(await f.surveyOnly(), 0);
    const report = readCount(f.paths.lightCount);
    assert.equal(report?.verdict, hours > 6 ? "FAIL" : "PASS");
    if (hours > 6) assert.match(report!.lines.join("\n"), /no completed pass for 420 min; no attempt reported; last full count never$/m);
  }
});
