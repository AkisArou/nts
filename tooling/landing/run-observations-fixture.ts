import assert from "node:assert/strict";
import { join } from "node:path";
import { observedFiles } from "./observed-files-fixture.ts";
import { type Reservation } from "../gate/memory-ledger.ts";
import { PROFILE, runLanding, type LandingRunEffects, type RunOptions, type StepResult } from "./run.ts";

type Launch = Parameters<LandingRunEffects["candidate"]>[1];
type Child = Awaited<ReturnType<LandingRunEffects["candidate"]>>;
type RunFiles = LandingRunEffects["files"];

export function missingCall(effect: string): never {
  assert.fail(`unexpected effect: ${effect}`);
}

export function testReservation(id: string, overrides: Partial<Reservation> = {}): Reservation {
  let active = true;
  return {
    id, ledger: "/observed-ledger", inherited: false, env: { NTS_MEMORY_RESERVATION: id }, bytes: 1, drained: 0,
    active: () => active, release: () => { active = false; }, closed: Promise.resolve(),
    grow: async () => missingCall("reservation growth"), shrink: async () => missingCall("reservation shrink"),
    outranked: () => missingCall("reservation rank probe"), noteOver: async () => missingCall("reservation overage"),
    toCome: async () => missingCall("reservation growth still to come"),
    ...overrides,
  };
}

export function observedRun(root = "/observed") {
  const tree = join(root, "tree"), target = join(root, "target"), run = join(root, "run");
  const commit = "ac".repeat(20);
  const files: RunFiles = observedFiles();
  const trace: Launch[] = [];
  let time = 0;
  let landingPeakTick: (() => void) | undefined;
  for (const dir of [tree, target, run, "/usr/bin"]) files.mkdirSync(dir, { recursive: true });
  files.writeFileSync("/usr/bin/time", "observed executable");
  const candidate = {
    build(request: Launch): Child {
      const env = request.owned;
      assert.equal(env.NTS_TEST_PROFILE, PROFILE);
      assert.equal(env.CARGO_INCREMENTAL, "1");
      if (!request.command.includes("--no-compiler")) {
        files.mkdirSync(join(target, PROFILE), { recursive: true });
        files.writeFileSync(env.NTS_BIN!, "nts 1\n");
      }
      if (env.NTS_BUILD_DOCTESTS === "1") files.writeFileSync(env.NTS_DOCTEST_PREPARATION!, "completed preparation");
      const timeOutput = request.command.indexOf("-o");
      assert.ok(timeOutput >= 0, "the build uses the timing owner");
      files.writeFileSync(request.command[timeOutput + 1]!, "0.125 0.10 0.025 1000\n");
      return { status: 0, signal: null, stdout: "Compiling nts-core\n", stderr: "" };
    },
    runner(request: Launch, rows?: StepResult[], summary: object = {}, child: Partial<Child> = {}): Child {
      const requested = request.owned.NTS_GATE_STEPS!.split(" ");
      files.writeFileSync(join(request.run, "summary.json"), JSON.stringify({
        identities: { commit }, environment: { canonical: true }, requested,
        memory: { priority: request.owned.NTS_MEMORY_PRIORITY },
        steps: rows ?? requested.map(name => ({ name, verdict: "PASS" })), ...summary,
      }));
      return { status: 0, signal: null, stdout: "", stderr: "", ...child };
    },
    contract: (_request: Launch): Child => missingCall("candidate contract"),
  };
  const effects: LandingRunEffects = {
    host: () => ({ wallNow: () => time }),
    scheduleLandingPeak(sample) {
      assert.equal(landingPeakTick, undefined, "one peak clock per landing");
      landingPeakTick = sample;
      return () => { landingPeakTick = undefined; };
    },
    machineWidth: () => 32,
    files,
    toolchain: (_tree, launcher) => ({ node: "/observed-node", env: launcher }),
    environment: () => null,
    reserve: async () => testReservation("build"),
    disk: () => ({ admit: async () => {} }),
    userManagerAnswers: async () => missingCall("user manager liveness"),
    command: (command, args) => ({ command, args, cpus: null, mechanism: "observed" }),
    async candidate(_node, request) {
      trace.push(request);
      if (request.command[0] === "sh") return candidate.runner(request);
      if (request.command.some(part => part.endsWith("/verdict-contract.ts"))) return candidate.contract(request);
      if (request.command[0] === "/usr/bin/time") return candidate.build(request);
      return missingCall(`candidate launch ${request.command.join(" ")}`);
    },
    instrument: path => files.existsSync(path) ? missingCall(`unexpected instrument at ${path}`) : undefined,
    certifyGateDrain: () => missingCall("live gate drain"),
  };
  const options = (steps: string[], overrides: Partial<RunOptions> = {}): RunOptions =>
    ({ tree, target, run, commit, steps, env: {}, ...overrides });
  return {
    root, tree, target, run, commit, files, candidate, effects, trace, options,
    advance: (milliseconds: number) => { time += milliseconds; return time; },
    tickLandingPeak() {
      if (!landingPeakTick) missingCall("landing peak tick");
      landingPeakTick();
    },
    get building() { return trace.filter(call => call.command[0] === "/usr/bin/time"); },
    get runners() { return trace.filter(call => call.command[0] === "sh"); },
    execute: (steps: string[], overrides?: Partial<RunOptions>) => runLanding(options(steps, overrides), effects),
  };
}
