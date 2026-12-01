import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { gateEnvironment } from "../gate/canonical-environment.ts";
import { durableRecord } from "../gate/durable-record.ts";
import { gateFixtureMemory, writeGateFixtureScript } from "../gate/fixed-members-fixture.ts";
import { hostObservations, type HostObservationFixture } from "../gate/host-observations.ts";
import { hostEnvironment } from "../gate/host-environment.ts";
import { alive, ledgerStatus, readLedger, reserve, SYSTEM_FLOOR_BYTES, type Decision } from "../gate/memory-ledger.ts";
import { userManager } from "../gate/memory-holders.ts";
import { copyModuleClosure } from "../gate/module-closure-fixture.ts";
import { readRunLifecycle } from "../gate/run-lifecycle.ts";
import { declareOwnMembers, fixedMembersUnitCommand, fixtureCgroup } from "../gate/test-cgroup-members.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { ownMemory } from "../gate/test-memory.ts";
import { startTestUnit, testUserManager } from "../gate/test-unit.ts";
import { hangDeadline, spawnTest, waitFor } from "../gate/test-wait.ts";
import { newToolingSlice } from "../gate/tooling-slice.ts";
import { fixtureToolingSlice } from "../gate/tooling-slice-fixture.ts";
import { scratchRepo } from "../landing/scratch-repo.ts";
import { readMeasurementProgress } from "./measure-command.ts";
import { readMeasuredRun } from "./measure.ts";

const MiB = 2 ** 20;
const steps = ["format", "old-paths"];
const controllerMiB = 192;
const runnerMiB = 320;
const afterControllerMiB = 4288;

for (const landingNeedsRunner of [true, false]) test(
  landingNeedsRunner ? "a landing waiting on idle runner base memory lets the measured gate finish"
    : "a landing that fits on controller exit is admitted before the measured gate starts its next step",
  async t => {
    const repo = scratchRepo(t, "runner-base-memory");
    const commit = repo.git(["rev-parse", "HEAD"]);
    const gate = join(repo.root, "tooling/gate"), run = join(repo.dir, "run");
    const stepStarted = join(repo.dir, "controller-started"), stepCanExit = join(repo.dir, "controller-can-exit");
    const successorStarted = join(repo.dir, "successor-started"), successorCanExit = join(repo.dir, "successor-can-exit");
    copyModuleClosure(["tooling/gate/run.mjs"], repo.root);
    const table = join(gate, "step-table.mjs"), row = 'name: "old-paths",';
    const original = readFileSync(table, "utf8");
    assert.ok(original.includes(row));
    writeFileSync(table, original.replace(row, row + ' needs: ["format"],'));
    const listed = spawnTest("sh", [fileURLToPath(new URL("../gate/all.sh", import.meta.url)), "--list"], { encoding: "utf8" });
    assert.equal(listed.status, 0, listed.stderr);
    writeGateFixtureScript(join(gate, "all.sh"), `#!/bin/sh
if [ "$1" = --list ]; then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
elif [ "$2" = format ]; then
  exec node "${gate}/step.mjs" "${stepStarted}" "${stepCanExit}"
elif [ "$2" = old-paths ]; then
  exec node "${gate}/step.mjs" "${successorStarted}" "${successorCanExit}"
fi
`);
    writeFileSync(join(gate, "step.mjs"), `
import { existsSync, watch, writeFileSync } from "node:fs";
const [started, release] = process.argv.slice(2);
await new Promise(resolve => {
  const check = () => { if (existsSync(release)) { watcher.close(); resolve(); } };
  const watcher = watch(${JSON.stringify(repo.dir)}, check);
  writeFileSync(started, "ready");
  check();
});
`);

    const { slice: parent } = fixtureToolingSlice(t);
    const slice = newToolingSlice(true, { NTS_TOOLING_SLICE: parent });
    const directory = join(repo.dir, "machine");
    const clock = join(repo.dir, "measurement-clock");
    const stallSeconds = 20;
    durableRecord(clock, 0);
    const availableKiB = (roomMiB: number) => (SYSTEM_FLOOR_BYTES + roomMiB * MiB) / 1024;
    const memory = gateFixtureMemory(directory, repo.root, {
      availableKiB: availableKiB(afterControllerMiB - controllerMiB), clock: { kind: "file", file: clock },
    });
    const ownGroup = fixtureCgroup(), { manager } = userManager(ownGroup);
    const { pressure } = JSON.parse(readFileSync(memory.NTS_HOST_OBSERVATIONS, "utf8")) as HostObservationFixture;
    assert.equal(pressure.kind, "fixed");
    gateFixtureMemory(directory, repo.root, {
      availableKiB: availableKiB(afterControllerMiB - controllerMiB), pressure: { ...pressure, ownGroup },
    });
    // Measure the replay's elapsed time independently of its bound clock.
    const elapsed = hostObservations(ownMemory(join(repo.dir, "elapsed")));
    declareOwnMembers(memory, [process.pid]);
    mkdirSync(run);
    const planned = gateEnvironment({ ...hostEnvironment(repo.env), HOME: repo.dir }, { run, owned: {
      ...memory, NTS_GATE_STEPS: steps.join(" "), NTS_MEMORY_PRIORITY: "full-check", NTS_TOOLING_SLICE: slice,
    } });
    const launcher = fixtureEnvironment(t);
    const unit = "nts-test-runner-base-" + randomUUID();
    const measurement = fileURLToPath(new URL("./measure-command.ts", import.meta.url));
    const { child, ended, stopped } = startTestUnit([
      "--unit=" + unit, "--slice=" + parent, "--wait", "--pipe", "--collect", "--quiet",
      "--property=Nice=19", "--property=CPUWeight=20", "--property=LimitCORE=0", "--property=RuntimeMaxSec=100s",
      "--working-directory=" + repo.root,
      ...Object.entries(planned.env).flatMap(([key, value]) => value === undefined ? [] : ["--setenv=" + key + "=" + value]),
      "--", "taskset", "-c", "0-3,6-31", process.execPath, measurement, String(stallSeconds), "20", "none", run, slice, "full-check",
      ...fixedMembersUnitCommand([process.execPath, join(gate, "run.mjs")]),
    ], { env: launcher });
    let output = "";
    child.stdout.on("data", bytes => { output += bytes; });
    const cancel = new AbortController();
    let landing: ReturnType<typeof reserve> | undefined;
    const deadline = hangDeadline(90_000);
    const wait = (event: string, ready: () => boolean) => waitFor(event, ready, { stopped, deadline });
    const ledger = () => readLedger(memory.NTS_MEMORY_LEDGER);
    try {
      await wait("the first step and its measurement to start", () => existsSync(stepStarted) && readMeasurementProgress(run) !== null);
      const gateRun = ledger().admitted.find(row => row.what === "gate run " + run);
      assert.ok(gateRun?.measure.cgroup);
      const scope = gateRun.measure.cgroup.path;
      const measured = readMeasurementProgress(run)!;
      const observeMemory = (roomMiB: number, controller: number, runner: number) => {
        const cgroups: Record<string, number> = { [scope]: controller * MiB };
        for (let group = measured.group; group.startsWith(manager + "/"); group = group.slice(0, group.lastIndexOf("/"))) {
          cgroups[group] = (controller + runner) * MiB;
        }
        gateFixtureMemory(directory, repo.root, { availableKiB: availableKiB(roomMiB), resident: {
          kind: "fixed", defaultBytes: 0, processes: { [gateRun.owner.pid]: runner * MiB }, cgroups,
        } });
      };
      observeMemory(afterControllerMiB - controllerMiB, controllerMiB, runnerMiB);

      const bytes = (landingNeedsRunner ? afterControllerMiB + 64 : afterControllerMiB - 64) * MiB;
      const what = "fixture landing";
      const waiting = () => ledger().waiting.find(row => row.what === what);
      let decision: Decision | undefined;
      landing = reserve({ bytes, priority: "landing", what }, {
        env: memory, signal: cancel.signal, everyMs: 20,
        observe: next => { decision = next; },
        report: line => t.diagnostic(line),
      });
      void landing.catch(() => {});
      await wait("the landing to queue", () => waiting() !== undefined);
      // In the old runner, even the larger request was marked fitting. Let
      // the scheduler observe that decision before the controller exits.
      if (!landingNeedsRunner || waiting()?.fits) {
        await wait("the runner to yield to the fitting landing", () => output.includes("the run starts no new steps"));
      }

      const holders = ledgerStatus({ env: memory }).holders;
      writeFileSync(stepCanExit, "exit");
      await wait("the controller to exit", () => (readRunLifecycle(run)?.events ?? 0) >= 2);
      const exited = elapsed.now();
      observeMemory(afterControllerMiB, 0, runnerMiB);
      if (landingNeedsRunner) {
        const sampled = () => decision?.availableBytes === SYSTEM_FLOOR_BYTES + afterControllerMiB * MiB
          && !decision.admitted && waiting()?.fits === decision.fits;
        await wait("the landing to remain queued against the controller-exit snapshot", sampled);
        assert.equal(alive(gateRun.owner), true, "the runner still holds its base charge");
        const creditedRunner = decision!.fits;
        if (creditedRunner) {
          // The old gate yields with no steps running. Let its unused grant
          // return before charging time to the blocked interval.
          await wait("the yielding runner to return its unused grant", () => sampled() && decision!.roomBytes === afterControllerMiB * MiB);
          assert.deepEqual(readRunLifecycle(run)?.running, []);
        } else {
          await wait("the successor to start and the landing to stay queued", () => existsSync(successorStarted) && sampled());
          assert.equal(decision!.capacityBytes, afterControllerMiB * MiB);
          assert.equal(alive(gateRun.owner), true, "the snapshot was sampled before the runner could exit");
        }

        // Setup, the fixture's handshakes and drain spend no simulated time.
        // First let the supervisor observe this interval at its receipt tick.
        durableRecord(clock, 5000);
        await wait("the supervisor to sample the controller-exit interval", () => readMeasurementProgress(run)?.wall_s === 5);
        assert.equal(readMeasurementProgress(run)?.waiting, null);
        assert.equal(readMeasurementProgress(run)?.stalled_s, 5);
        if (creditedRunner) {
          durableRecord(clock, stallSeconds * 1000);
        } else {
          assert.ok(sampled());
          assert.equal(alive(gateRun.owner), true);
          writeFileSync(successorCanExit, "exit");
        }

        const result = await ended;
        const verdict = readMeasuredRun(run, commit, steps, result);
        t.diagnostic(`with the controller gone, the landing needed ${bytes / MiB} MiB in the ${afterControllerMiB} MiB snapshot and the full check was ${verdict.verdict}`);
        assert.equal(result.status, 0, result.stdout + result.stderr);
        assert.equal(alive(gateRun.owner), false);
        assert.equal(existsSync(successorStarted), true);
        assert.equal(decision?.admitted, false, "the runner's base stays charged until exit");
        observeMemory(afterControllerMiB + runnerMiB, 0, 0);
      }
      await waitFor("the landing to be admitted", () => decision?.admitted === true, { deadline });
      const admitted = await landing;
      t.diagnostic(`landing admitted ${Math.round(elapsed.now() - exited)} ms after the controller exited`);
      if (!landingNeedsRunner) {
        assert.equal(alive(gateRun.owner), true, "controller charge alone made room");
        assert.equal(existsSync(successorStarted), false, "pending work stayed behind the landing");
      }
      admitted.release();
      await admitted.closed;
      if (!landingNeedsRunner) {
        await wait("the successor to start after the landing", () => existsSync(successorStarted));
        writeFileSync(successorCanExit, "exit");
      }

      const result = await ended, verdict = readMeasuredRun(run, commit, steps, result);
      assert.equal(result.status, 0, result.stdout + result.stderr);
      assert.deepEqual(verdict.steps, { format: "PASS", "old-paths": "PASS" }, JSON.stringify(verdict));
      assert.equal(verdict.verdict, "green");
      assert.equal(existsSync(successorStarted), true);
      if (landingNeedsRunner) {
        assert.ok("rows" in holders, JSON.stringify(holders));
        assert.ok(holders.rows.some(row => row.ledgered_bytes === controllerMiB * MiB && row.unledgered_bytes === runnerMiB * MiB),
          JSON.stringify(holders));
      }
    } finally {
      cancel.abort();
      const admitted = await landing?.catch(() => undefined);
      admitted?.release();
      await admitted?.closed;
      if (!stopped()) testUserManager("systemctl", ["stop", unit], { env: launcher });
      await ended;
    }
  },
);
