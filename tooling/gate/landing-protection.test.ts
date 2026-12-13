import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test, type TestContext } from "node:test";
import { hostObservations } from "./host-observations.ts";
import { describeLayer, landingProtectionLayers, type ManagerShow } from "./landing-protection.ts";
import { landingKernelProtection, protectedGroups, rankGroup, rankParentGroup } from "./live-admission.ts";
import { RANK_SLICE, RANK_SLICES } from "./ranks.ts";
import { ownMemory } from "./test-memory.ts";
import { testScratch } from "./test-scratch.ts";
import { releaseWaker } from "../landing/release-wake.ts";

// 2026-12-13: tooling from 927c10eec4d8 raised 16775118848 with no landing
// running. Before a landing's first run on a manager, a lower rank's scope
// has activated nts.slice but not the landing's slice: the raise lands on the
// parent (manager and kernel) and on the child's runtime drop-in, while the
// child's cgroup, the one admission reads for its room, does not exist.
const STALE = 16775118848;
const runner = { ownCgroup: () => "/user.slice/user-1000.slice/user@1000.service/app.slice/runner.service" };
const parent = rankParentGroup(runner), landing = rankGroup(runner, "landing"), groups = protectedGroups(runner);

function layout(t: TestContext, name: string, bytes: number) {
  const root = testScratch(t, name);
  const env = { XDG_CONFIG_HOME: join(root, "config"), XDG_RUNTIME_DIR: join(root, "runtime") };
  const dropIn = (unit: string, value: number) => {
    const dir = join(env.XDG_RUNTIME_DIR, "systemd/user.control", `${unit}.d`);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "50-MemoryLow.conf"), `[Slice]\nMemoryLow=${value}\n`);
  };
  dropIn(RANK_SLICE, bytes);
  dropIn(RANK_SLICES.landing, bytes);
  // A lower rank's job keeps nts.slice active; the landing's slice was never started.
  const memory = ownMemory(join(root, "memory"), {
    resident: { kind: "fixed", defaultBytes: 0, cgroups: { [parent]: 0, [`${parent}/${RANK_SLICES.agent}`]: 0 } },
    protection: { default: 0, cgroups: { [parent]: bytes } },
  });
  const host = { ...hostObservations(memory), ownCgroup: runner.ownCgroup };
  const show: ManagerShow = units => new Map(units.map(unit => [unit, new Map([["Id", unit], ["MemoryLow", String(bytes)]])]));
  return { env, host, show };
}

test("a raise on the active parent and the inactive landing slice's drop-in is named in every layer, where the landing's kernel reading is zero", t => {
  const { env, host, show } = layout(t, "landing-protection-parent", STALE);
  assert.ok(!host.cgroupChildren(parent).includes(landing), "the landing slice has no cgroup");
  assert.equal(landingKernelProtection(host), 0, "so the room's kernel reading of it is zero");
  const { raised, unread } = landingProtectionLayers(host, env, groups, show);
  assert.deepEqual(unread, []);
  assert.deepEqual(raised.map(({ unit, layer, value }) => `${layer} ${unit} ${value}`).sort(), [
    `kernel ${RANK_SLICE} ${STALE}`, `manager ${RANK_SLICE} ${STALE}`, `manager ${RANK_SLICES.landing} ${STALE}`,
    `runtime ${RANK_SLICE} ${STALE}`, `runtime ${RANK_SLICES.landing} ${STALE}`,
  ].sort());
  assert.ok(raised.map(describeLayer).includes(`kernel ${parent}/memory.low=${STALE}`));

  const woken: string[] = [];
  const check = releaseWaker(join(env.XDG_RUNTIME_DIR, "landing"), 60_000, what => { woken.push(what); });
  check("an agent's build", 0, () => landingProtectionLayers(host, env, groups, show).raised.length > 0);
  assert.deepEqual(woken, ["an agent's build"], "the stale parent wakes the release owner");
});

test("every layer at zero names nothing and wakes nothing", t => {
  const { env, host, show } = layout(t, "landing-protection-zero", 0);
  assert.deepEqual(landingProtectionLayers(host, env, groups, show), { raised: [], unread: [] });
  const woken: string[] = [];
  releaseWaker(join(env.XDG_RUNTIME_DIR, "landing"), 60_000, what => { woken.push(what); })
    ("an agent's build", 0, () => landingProtectionLayers(host, env, groups, show).raised.length > 0);
  assert.deepEqual(woken, []);
});

test("an unanswered manager is named, and the layers that read still count", t => {
  const { env, host } = layout(t, "landing-protection-unread", STALE);
  const { raised, unread } = landingProtectionLayers(host, env, groups, () => { throw new Error("systemd user bus unreachable"); });
  assert.deepEqual(unread, ["manager: systemd user bus unreachable"]);
  assert.deepEqual(raised.map(({ unit, layer }) => `${layer} ${unit}`).sort(),
    [`kernel ${RANK_SLICE}`, `runtime ${RANK_SLICE}`, `runtime ${RANK_SLICES.landing}`].sort());
});

test("without a manager reading, the files alone name the raise: the line's reading", t => {
  const { env, host } = layout(t, "landing-protection-files", STALE);
  const { raised, unread } = landingProtectionLayers(host, env, groups);
  assert.deepEqual(unread, []);
  assert.deepEqual(raised.map(({ unit, layer }) => `${layer} ${unit}`).sort(),
    [`kernel ${RANK_SLICE}`, `runtime ${RANK_SLICE}`, `runtime ${RANK_SLICES.landing}`].sort());
});

test("with no rank slice's cgroup yet, the drop-ins alone name the raise and nothing is unread", t => {
  const { env } = layout(t, "landing-protection-no-cgroup", STALE);
  const host = { ...hostObservations(ownMemory(join(testScratch(t, "landing-protection-no-cgroup-host"), "memory"), {
    resident: { kind: "fixed", defaultBytes: 0, cgroups: { [`${dirname(parent)}/app.slice`]: 0 } },
  })), ownCgroup: runner.ownCgroup };
  const { raised, unread } = landingProtectionLayers(host, env, groups);
  assert.deepEqual(unread, []);
  assert.deepEqual(raised.map(({ unit, layer }) => `${layer} ${unit}`).sort(), [`runtime ${RANK_SLICE}`, `runtime ${RANK_SLICES.landing}`].sort());
});
