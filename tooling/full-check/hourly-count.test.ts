import assert from "node:assert/strict";
import { appendFileSync, existsSync, lstatSync, mkdirSync, readFileSync, utimesSync, writeFileSync } from "node:fs";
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
import { count, sweep, type CountInput, type Keep } from "./count.ts";
import { dispatchCountCommand, type CountCommandEffects } from "./service.ts";
import { layout, readCount } from "./state.ts";
import { COUNT_DISPATCH_UNIT, COUNT_MAINTENANCE_UNIT, countMaintenanceServiceText, countServiceText, countTimerText } from "./unit.ts";

const HOUR = 60 * 60_000, EPOCH = Date.UTC(2026, 11, 20, 2);

function commandFromUnit(text: string): string[] {
  const flag = /^ExecStart=.* "(--count(?:-[a-z]+)?)"$/m.exec(text)?.[1];
  assert.ok(flag, text);
  return [flag];
}

function fixture(t: TestContext, held = false, fault?: "recount" | "survey") {
  const root = testScratch(t, "hourly-count"), cache = join(root, "cache"), paths = layout(cache), clock = join(root, "clock");
  const logs = join(cache, "nts-landing"), expired = join(logs, "expired"), healthy = join(logs, "healthy");
  mkdirSync(expired, { recursive: true });
  mkdirSync(healthy);
  const aged = new Date(EPOCH - 4 * 24 * HOUR), recent = new Date(EPOCH);
  utimesSync(expired, aged, aged);
  utimesSync(healthy, recent, recent);
  const keep: Record<string, Keep> = {
    "nts-landing": { kind: "logs", who: "private count control", why: "test logs" },
    "nts-full-check": { kind: "kept", why: "private count reports" },
  };
  let time = 0, wake: (() => void) | undefined, fullReads = 0;
  const now = () => new Date(EPOCH + time);
  const input = (failRead = false): CountInput => ({
    cache, root, now: +now(), plan: "", local: [], remote: [], pulls: [], issues: [], worktrees: [],
    shared: root, main: null, verified: null, slices: [], activeUnits: [],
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
  const state = { admits: 0, releases: 0, dispatches: 0, requests: 0, unlocks: 0, scopeClosed: 0 };
  const measured = "/private/count-maintenance.slice";
  const fx: CountCommandEffects = {
    root: paths.controller, layout: paths, env, now, log,
    surveyInput: now => {
      if (fault === "survey") throw Error("accepted main plan unavailable");
      return { ...input(), now };
    },
    full: () => ({
      file: paths.count, now, log, stopSlices: () => [],
      count: () => count(input(++fullReads === 2 && fault === "recount"), keep),
      sweep: removable => sweep(removable, cache, { wallNow: () => now().getTime() }),
      swept: () => versionedRecord(paths.countSweep, 1, { version: 1, at: now().toISOString() }),
    }),
    upkeep: () => ({
      log,
      prunePool: () => [],
      pruneNodeCache: () => ({root, state: "missing", removed: 0, removedBytes: 0, kept: 0, keptBytes: 0, changed: 0, skipped: 0, errors: []}),
      pruneCosts: () => ({ removed: [], eligible: [], kept: [], inventory: [] }),
    }),
    owners: {
      clock: host.now,
      print: text => lines.push(...text.trim().split("\n").filter(Boolean)),
      wait: async () => { await Promise.all(children.values()); },
      units: {
        start: spec => {
          const output = (line: string) => appendFileSync(spec.log, line + "\n");
          const owner = dispatchCountCommand(spec.command.slice(2), {
            ...fx, log: output,
            upkeep: inventory => ({ ...fx.upkeep(inventory), log: output }),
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
  return { paths, expired, separate, lines, now, state, dir, tick, surveyOnly, advance, ready: ready.promise,
    job: () => job, releaseLine: () => { if (agent) leaveLine(agent); } };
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
    if (!f.separate) await activation;
    assert.ok(f.lines.some(line => /^count: (?:(?:PASS|FAIL|INSTRUMENT) -- \d+ red line\(s\)|SKIP -- .+)/.test(line)),
      "the first hourly activation must publish a verdict or a named skip while the line is held");
    for (let hour = 1; hour <= 7; hour++) {
      f.advance(hour * HOUR);
      await Promise.resolve();
      assert.equal(await f.tick(), 0);
      const light = readCount(f.paths.lightCount);
      assert.equal(light?.at, f.now().toISOString());
      assert.equal(light?.verdict, hour > 6 ? "FAIL" : "PASS");
      assert.match(light!.lines.join("\n"), new RegExp(`waiting in the machine line for ${hour * 60} min.*agent compiler control`));
    }
    assert.deepEqual(readLine(f.dir, () => true).map(row => row.what), ["agent compiler control", "hourly count maintenance"]);
    assert.equal(f.state.admits, 0);
    assert.equal(f.state.dispatches, 0);
    assert.ok(existsSync(f.expired));
    assert.equal(readCount(f.paths.count), null);
    f.releaseLine();
    f.advance(7 * HOUR + 1);
  }
  assert.equal(await activation, 0);
  assert.equal(await f.job(), 0);
  assert.deepEqual(f.state, { admits: 1, releases: 1, dispatches: 1, requests: 1, unlocks: 1, scopeClosed: 1 });
  assert.equal(existsSync(f.expired), false);
  assert.equal(readCount(f.paths.lightCount)?.verdict, held ? "FAIL" : "PASS");
  assert.equal(readCount(f.paths.count)?.verdict, "PASS");
  assert.ok(f.lines.includes("maintenance: PASS"));
});

test("a completed sweep with a failed recount keeps the prior maintenance completion time", async t => {
  const f = fixture(t, false, "recount"), previous = new Date(EPOCH - HOUR).toISOString();
  versionedRecord(f.paths.countMaintenance, 1, { version: 1, first: previous, since: previous,
    completed: previous, phase: "finished", reason: "previous maintenance pass" });
  assert.equal(await f.tick(), 0);
  assert.match(String(await f.job()), /leftovers exited 1/);
  assert.equal(existsSync(f.expired), false, "the first report found and swept expired logs");
  assert.equal(JSON.parse(readFileSync(f.paths.countSweep, "utf8")).at, f.now().toISOString());
  const report = readCount(f.paths.count);
  assert.equal(report?.verdict, "INSTRUMENT");
  assert.match(report!.lines.join("\n"), /not counted: EIO: lstat .*healthy/);
  assert.equal(readOutcome(join(f.paths.upkeep, "leftovers.outcome.json"))?.status, 1);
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

test("a maintenance service that never reports an attempt becomes a named failure", async t => {
  const f = fixture(t);
  // The timer's survey command still runs if its Wants dependency cannot start.
  for (const hours of [0, 6, 7]) {
    f.advance(hours * HOUR);
    assert.equal(await f.surveyOnly(), 0);
    const report = readCount(f.paths.lightCount);
    assert.equal(report?.verdict, hours > 6 ? "FAIL" : "PASS");
    if (hours > 6) assert.match(report!.lines.join("\n"), /no completed pass for 420 min; no attempt reported; last full count never; last sweep never/);
  }
});
