import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { activeCommand, COMPILE_CPU_BOUND_SECONDS } from "../gate/active-command.ts";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { assertCensusFrameSlots } from "./census-frames.ts";

export const MEMORY_CENSUS_BENCHMARKS = [
  "array-copying-methods", "cyclic-churn", "immutable-update",
  "record-word-counts", "release-acyclic", "sort-objects", "tree-teardown",
] as const;
const nodeHarness = fileInput(new URL("../../benchmarks/common/bench.mjs", import.meta.url));
export const CENSUS_DRIVER_INPUTS = [
  fileInput(new URL("./memory-census.ts", import.meta.url)),
  fileInput(new URL("./census-frames.ts", import.meta.url)),
  fileInput(new URL("../bench-workload/src/lib.rs", import.meta.url)),
  nodeHarness,
];
const COUNTERS = [
  "allocations", "allocated_bytes", "live_bytes", "peak_live_bytes",
  "reset_bytes", "reserved_bytes", "peak_reserved_bytes",
] as const;
type Counter = Record<typeof COUNTERS[number], string>;
type SiteId = { function: string; value: number; storage: string };
type Backend = "c" | "llvm";
export type MeasuredCensus = {
  manifest: unknown;
  seed: number;
  checksum: string;
  total: Counter;
  unattributed: Counter;
  shared_region_reserved_bytes: string;
  region_resets: string;
  pair_deaths?: string;
  sites: { id: SiteId; counts: Counter }[];
};

function object(value: unknown, label: string): Record<string, unknown> {
  assert.ok(value !== null && typeof value === "object" && !Array.isArray(value), `${label}: expected object`);
  return value as Record<string, unknown>;
}

function fields(row: Record<string, unknown>, names: readonly string[], label: string) {
  assert.deepEqual(Object.keys(row).sort(), [...names].sort(), `${label}: unexpected fields`);
}

function pairDeaths(row: Record<string, unknown>, names: string[], label: string): { pair_deaths?: string } {
  if (!Object.hasOwn(row, "pair_deaths")) return {};
  names.push("pair_deaths");
  return { pair_deaths: decimal(row.pair_deaths, `${label} pair deaths`) };
}

function decimal(value: unknown, label: string): string {
  assert.ok(typeof value === "string" && /^(?:0|[1-9][0-9]{0,19})$/.test(value), `${label}: expected decimal counter`);
  assert.ok(BigInt(value) <= 0xffffffffffffffffn, `${label}: counter overflow`);
  return value;
}

function counts(value: unknown, label: string): Counter {
  const row = object(value, label);
  fields(row, COUNTERS, label);
  const counter = Object.fromEntries(COUNTERS.map(key => [key, decimal(row[key], `${label} ${key}`)])) as Counter;
  const n = (key: keyof Counter) => BigInt(counter[key]);
  assert.ok(n("peak_live_bytes") >= n("live_bytes"), `${label}: peak live bytes below live bytes`);
  assert.ok(n("reserved_bytes") >= n("live_bytes"), `${label}: reserved bytes below live bytes`);
  assert.ok(n("peak_reserved_bytes") >= n("reserved_bytes") && n("peak_reserved_bytes") >= n("peak_live_bytes"),
    `${label}: peak reserved bytes below current reserved or peak live bytes`);
  assert.ok(n("allocated_bytes") >= n("peak_live_bytes") && n("allocated_bytes") >= n("reset_bytes") + n("live_bytes"),
    `${label}: observed bytes exceed allocation volume`);
  return counter;
}

function siteName(id: SiteId): string {
  return `${id.function}:%${id.value}:${id.storage}`;
}

function siteId(value: unknown, label: string): SiteId {
  const id = object(value, label);
  fields(id, ["function", "value", "storage"], label);
  assert.ok(typeof id.function === "string" && typeof id.storage === "string" &&
    typeof id.value === "number" && Number.isSafeInteger(id.value) && id.value >= 0, `${label}: invalid SiteId`);
  return { function: id.function, value: id.value, storage: id.storage };
}

function manifestIds(value: unknown): SiteId[] {
  const label = "allocation census manifest";
  const manifest = object(value, label);
  const census = object(manifest.census, label);
  assert.equal(census.failure, null, `${label} is incomplete`);
  assert.ok(Array.isArray(census.sites), `${label} has no sites`);
  const seen = new Set<string>();
  return census.sites.map((value, at) => {
    const id = siteId(object(value, label).id, `${label} site ${at + 1}`);
    const key = JSON.stringify(id);
    assert.ok(!seen.has(key), `${label}: duplicate ${siteName(id)}`);
    seen.add(key);
    return id;
  });
}

export function validateMeasuredCensus(value: unknown): MeasuredCensus {
  const label = "allocation census measurement";
  const row = object(value, label);
  const names = ["manifest", "seed", "checksum", "total", "unattributed", "shared_region_reserved_bytes", "region_resets", "sites"];
  const pairs = pairDeaths(row, names, label);
  fields(row, names, label);
  assert.ok(typeof row.seed === "number" && Number.isFinite(row.seed), `${label}: invalid seed`);
  assert.ok(typeof row.checksum === "string" && /^[0-9a-f]{16}$/.test(row.checksum), `${label}: invalid checksum`);
  const ids = manifestIds(row.manifest);
  const total = counts(row.total, "allocator total");
  const measure = (value: unknown, name: string) => {
    const counter = counts(value, name);
    for (const key of ["peak_live_bytes", "peak_reserved_bytes"] as const) {
      assert.ok(BigInt(counter[key]) <= BigInt(total[key]), `${name}: ${key} exceeds allocator peak`);
    }
    assert.ok(counter.allocations !== "0" || COUNTERS.every(key => counter[key] === "0"),
      `${name}: byte activity with zero allocations`);
    return counter;
  };
  const measuredSites = row.sites;
  assert.ok(Array.isArray(measuredSites) && measuredSites.length === ids.length, `${label}: incomplete sites`);
  const sites = ids.map((id, at) => {
    const name = siteName(id);
    const site = object(measuredSites[at], name);
    fields(site, ["id", "counts"], name);
    assert.deepEqual(siteId(site.id, name), id, `${name}: runtime site differs from manifest`);
    return { id, counts: measure(site.counts, name) };
  });
  const unattributed = measure(row.unattributed, "unattributed allocations");
  const componentLivePeak = sites.reduce(
    (sum, site) => sum + BigInt(site.counts.peak_live_bytes), BigInt(unattributed.peak_live_bytes),
  );
  assert.ok(BigInt(total.peak_live_bytes) <= componentLivePeak,
    "allocator peak_live_bytes exceeds the sum of site and unattributed live peaks");
  const shared = decimal(row.shared_region_reserved_bytes, "shared region reserved bytes");
  const resets = decimal(row.region_resets, "region resets");
  assert.ok(resets !== "0" || total.reset_bytes === "0", "reset bytes with no region reset");
  for (const key of ["allocations", "allocated_bytes", "live_bytes", "reset_bytes", "reserved_bytes"] as const) {
    let sum = BigInt(unattributed[key]);
    if (key === "reserved_bytes") sum += BigInt(shared);
    for (const site of sites) {
      sum += BigInt(site.counts[key]);
      assert.ok(sum <= BigInt(total[key]), `${siteName(site.id)}: ${key} exceeds allocator total`);
    }
    assert.equal(sum, BigInt(total[key]), `${key}: sites plus unattributed and shared bytes differ from allocator total`);
  }
  return { manifest: row.manifest, seed: row.seed, checksum: row.checksum, total,
    unattributed, shared_region_reserved_bytes: shared, region_resets: resets, ...pairs, sites };
}

export function joinMeasuredCensus(manifest: unknown, result: unknown, seed: number, checksum: string): MeasuredCensus {
  const runtime = object(result, "runtime allocation census");
  const names = ["schema", "total", "unattributed", "shared_region_reserved_bytes", "region_resets", "sites"];
  const pairs = pairDeaths(runtime, names, "runtime allocation census");
  fields(runtime, names, "runtime allocation census");
  assert.equal(runtime.schema, 1, "unknown runtime allocation census schema");
  const ids = manifestIds(manifest);
  const sites = runtime.sites;
  assert.ok(Array.isArray(sites) && sites.length === ids.length, "runtime allocation census did not report every site");
  return validateMeasuredCensus({
    manifest, seed, checksum, total: runtime.total, unattributed: runtime.unattributed,
    shared_region_reserved_bytes: runtime.shared_region_reserved_bytes, region_resets: runtime.region_resets, ...pairs,
    sites: ids.map((id, at) => {
      const name = siteName(id);
      const row = object(sites[at], name);
      fields(row, ["ordinal", "counts"], name);
      assert.equal(row.ordinal, at + 1, `${name}: runtime ordinal differs from manifest`);
      return { id, counts: row.counts };
    }),
  });
}

export async function observeBenchmarkMemory(
  root: string, name: string, project: string, binary: string, scratch: string, env: NodeJS.ProcessEnv,
): Promise<Record<Backend, MeasuredCensus>> {
  const casePath = join(root, "benchmarks/cases", name, "case.ts");
  const caseSource = pathToFileURL(casePath).href;
  const command = async (label: string, tool: string, args: string[], owned = env, bound = COMPILE_CPU_BOUND_SECONDS) => {
    const result = await activeCommand(tool, args, { cwd: root, env: owned, ownCpuSeconds: bound });
    assert.equal(result.status, 0, `${name} ${label}: ${result.stderr || result.stdout || result.signal}`);
    return result;
  };
  const selected = await command("workload", binary, ["bench-workload", casePath, project, "--json"]);
  const workload = object(JSON.parse(selected.stdout), `${name} benchmark workload`);
  const { callee, seed: input, answer } = workload;
  assert.ok(typeof callee === "string" && callee.length > 0 && typeof input === "number" &&
    Number.isFinite(input) && answer === "Returned", `${name}: memory census requires a synchronous numeric workload`);
  const oracle = await command("Node", process.execPath, ["--input-type=module", "--eval", `
    import { ${JSON.stringify(callee)} as run, seed } from ${JSON.stringify(caseSource)};
    import { opaqueInput } from ${JSON.stringify(nodeHarness.href)};
    if (typeof seed !== "number" || !Number.isFinite(seed)) throw Error("invalid benchmark seed");
    const answer = run(opaqueInput(seed));
    if (typeof answer !== "number" || !Number.isFinite(answer)) throw Error("invalid benchmark answer");
    const bits = Buffer.alloc(8);
    bits.writeDoubleBE(answer);
    console.log(JSON.stringify({seed: Object.is(seed, -0) ? "-0" : String(seed), checksum: bits.toString("hex")}));
  `], env, 120);
  const expected = object(JSON.parse(oracle.stdout), `${name} Node answer`);
  assert.ok(typeof expected.seed === "string" && typeof expected.checksum === "string", `${name} Node answer is incomplete`);
  const seed = expected.seed;
  const checksum = expected.checksum;
  assert.ok(Object.is(Number(seed), input), `${name}: benchmark seed differs from Node`);
  const native = async (backend: Backend): Promise<MeasuredCensus> => {
    const directory = join(scratch, `${name}-${backend}`);
    mkdirSync(directory);
    const emitted = await command(`emit ${backend}`, binary,
      [`emit-${backend}`, project, "--out", directory, "--rc", "--entry", callee, "--main", "--memory-census", "--checkers", "1"]);
    assert.doesNotMatch(emitted.stderr, /declined:|\b(?:NTS|TS)\d{4,}\b/, `${name} ${backend} refused`);
    const manifest: unknown = JSON.parse(readFileSync(join(directory, "memory-census.json"), "utf8"));
    const driver = join(directory, "census-driver.c");
    const source = readFileSync(join(directory, "program.c"), "utf8");
    const program = join(directory, backend === "c" ? "program.c" : "program.ll");
    assertCensusFrameSlots(backend === "c" ? source : readFileSync(program, "utf8"), backend);
    const initialize = source.includes("void module__init(void)") ? "module__init();" : "";
    writeFileSync(driver, `#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "program.h"
extern void module__init(void);
int main(int argc, char **argv) {
  if (argc != 2) return 2;
  nts_process_start();
  ${initialize}
  volatile double seed = strtod(argv[1], NULL);
  const double answer = ${callee}(seed);
  uint64_t bits;
  memcpy(&bits, &answer, sizeof bits);
  printf("%016llx\\n", (unsigned long long)bits);
  return 0;
}
`);
    const runtime = ["nts_runtime.c", "nts_unicode.c", "nts_normalize.c", "nts_json.c", "nts_table_prototype.c"]
      .map(file => join(directory, file)).filter(existsSync);
    const executable = join(directory, "census");
    const [cc, ...prefix] = (env.NTS_LLVM_CC ?? env.CC ?? "clang").trim().split(/\s+/);
    assert.ok(cc, "allocation census C compiler is empty");
    await command(`link ${backend}`, cc, [...prefix, "-O2", "-Wno-override-module",
      "-DNTS_PROVIDER_RC", "-DNTS_MEMORY_CENSUS", `-I${directory}`, program,
      ...runtime, driver, "-lm", "-o", executable]);
    const output = join(directory, "counters.json");
    const executed = await command(`run ${backend}`, executable, [seed], { ...env, NTS_MEMORY_CENSUS_OUTPUT: output }, 120);
    assert.equal(executed.stdout.trim(), checksum, `${name} ${backend} answer differs from Node`);
    return joinMeasuredCensus(manifest, JSON.parse(readFileSync(output, "utf8")), Number(seed), checksum);
  };
  return { c: await native("c"), llvm: await native("llvm") };
}
