// What refuses in `runtime/node`, ranked by **cause** rather than by occurrence.
//
//   node tooling/census/node-refusals.ts [--sites N] [--module M]
//   node tooling/census/node-refusals.ts --from <dir> [--sites N]
//   node tooling/census/node-refusals.ts --from <dir> --record --ceiling N --commit SHA [--source-root <dir>]
//
// `--from <dir>` counts a *previous* emission's diagnostics instead of running
// one: `<dir>/<module>.sites`, one `path:line:col: NTS1001 message` per line.
// `tooling/gate/all.sh`'s `profile` step writes exactly those files and then
// reads this, so **the gate's ceiling and this ranking are one count** rather
// than two derivations of it -- the defect that has cost this repository more
// than any other. It also means the gate pays for one emission rather than two,
// and `profile` is already its slowest step.
//
// The numbers a `--from` run reports are the producer's: `profile` emits with
// `--napi`, and the check in the note below (the distinct-site count is 1738
// either way) is what says that does not change them.
//
// # Why this exists
//
// `tooling/gate/all.sh`'s `profile` step counts refusals across the 26
// `runtime/node` modules and prints one number -- 17,106 on 2026-09-21 -- with
// a ceiling to lower toward. Its own comment explains the bargain: "a feature
// that lands is supposed to move this number down". That is the right idea and
// the number is the wrong unit.
//
// It counts **occurrences**. Three source lines in
// `runtime/web-platform/src/streams/fifo.ts` -- a generic `Fifo<T>` whose
// `value` parameter is `closeSentinel | W | undefined` -- account for 882 of
// them, because each line is reported 21 times per module (once per generic
// instantiation) across 14 modules that import the file. That is a 294x
// multiplier on one construct, and it was the single largest item in the
// census.
//
// Deduplicated by `file:line:column` and message, the same run is **1,777
// sites**, and the closeSentinel union is **3**. The ranking is not similar:
//
//     by occurrence                        by unique site
//     882  closeSentinel | W | undefined     3  closeSentinel | W | undefined
//     812  an array of WeakRef              49  an array of WeakRef
//
// A number that rewards clearing whichever construct happens to sit in a
// widely-imported dependency, 21 times per instantiation, is not a work
// signal. Both are reported here, side by side, so neither can be mistaken for
// the other.
//
// # What it does not do
//
// **Three counts are defensible here and they are not interchangeable.** On
// the 2026-09-21 run:
//
//     1738   distinct sites                 `file:line:column`
//     1741   (site, generalised cause)      what this file sums
//     1777   (site, verbatim message)       distinct complaints
//
// 1738 -> 1741 is exactly **three** sites that carry two different causes each
// --- `stream/src/add-abort-signal.ts:39:32`, `buffer/src/main.ts:623:54`,
// `stream/src/iter/utils.ts:235:2` --- and 1741 -> 1777 is one cause reported
// in several spellings at one place.
//
// This file ranks *causes*, so it sums the second and says so: a site blocked
// two ways is two pieces of work. The gate prints the first, because a single
// headline number should be a count of places. `--napi` makes no difference to
// any of them, which was checked rather than assumed --- with and without it
// the distinct-site count is 1738.
//
// Quote whichever you mean, with its key, and never one number under the
// other's name.
//
// **The gate ceilings the second, (site, cause).** It held occurrences until
// 2026-09-30, and the argument for changing it is in `profile`'s own comment:
// `assert` went 799 -> 839 occurrences while its distinct sites went 492 -> 489,
// so the ceiling's number rose while the thing it exists to watch fell. A unit
// that can move in the opposite direction to its subject is not a bound.
//
// (site, cause) rather than the bare position, because a position deduplicates
// two *different* refusals that land on one line and column -- three such sites
// on the run above -- and a ceiling must not be blind to a new cause appearing
// at an old place. It is the narrower unit of the two that do not inflate.
//
// It does not follow cascades. `NTS1003` is a refusal *caused by* another
// refusal, and this counts `NTS1001` roots only -- see
// `tooling/conformance/blockers-check.mjs` for why a root and its cascade are
// different questions. A root cleared here may reveal another behind it, which
// is the compiler reporting one blocker at a time and not a defect in this.

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { durableBytes } from "../gate/durable-record.ts";
import {
  formatProfileBaseline, profilePair, profilePairKey, readProfileBaseline, refusalCeilingReport, type ProfilePair,
} from "./profile-refusal-pairs.ts";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));
const BASELINE = new URL("../../results/profile/node-refusal-pairs.tsv", import.meta.url);

/** Strip the parts that make two reports of one cause look like two causes. */
function generalise(message: string): string {
  return message
    .replace(/ is not supported by this lowering yet$/, "")
    .replace(/`[^`]*`/g, "`X`")
    .replace(/\([^)]*\)/g, "(...)");
}

function runtimeModules(root: string): string[] {
  return readdirSync(join(root, "runtime/node"))
    .filter(name => existsSync(join(root, "runtime/node", name, "tsconfig.json")))
    .sort();
}

function comparePairs(a: ProfilePair, b: ProfilePair): number {
  const left = profilePairKey(a), right = profilePairKey(b);
  return left < right ? -1 : left > right ? 1 : 0;
}

function completedEmission(from: string, modules: readonly string[], expected: readonly string[]): boolean {
  return modules.length === expected.length && modules.every((name, index) => {
    const status = join(from, `${name}.status`);
    return name === expected[index] && existsSync(status) && readFileSync(status, "utf8").trim() === "0";
  });
}

runAsCommand(import.meta.url, () => {
  const { values } = parseArgs({ options: {
    from: { type: "string" }, sites: { type: "string" }, module: { type: "string" },
    gate: { type: "boolean" }, record: { type: "boolean" }, ceiling: { type: "string" },
    commit: { type: "string" }, "source-root": { type: "string" },
  } });
  const { from, module: only, gate, record, ceiling, commit } = values;
  const root = resolve(values["source-root"] ?? ROOT), limit = Number(values.sites) || 20;
  if ((gate || record) && (!from || only || (gate && record)))
    throw Error("profile gate and recording require --from for the complete module census");
  if (!record && (ceiling !== undefined || commit !== undefined || values["source-root"] !== undefined))
    throw Error("--ceiling, --commit and --source-root belong to --record");
  const modules = (from
    ? readdirSync(from).filter(name => name.endsWith(".sites")).map(name => name.slice(0, -".sites".length)).sort()
    : runtimeModules(root)).filter(name => !only || name === only);
  if (modules.length === 0)
    throw Error(from ? `no <module>.sites files under ${from}; this measured nothing` : "no runtime/node modules found; this measured nothing");

  const occurrences = new Map<string, number>();
  const sites = new Map<string, Set<string>>();
  const perModule = new Map<string, { occurrences: number; pairs: number }>();
  for (const name of modules) {
    const output = from ? readFileSync(join(from, `${name}.sites`), "utf8") : spawnSync(
      process.env.NTS_BIN ?? join(root, "target/release/nts"),
      ["emit-c", join(root, "runtime/node", name, "tsconfig.json"), "--out", join(root, "target/census-refusals", name)],
      { encoding: "utf8" },
    ).stderr ?? "";
    const lines = output.split("\n").filter(line => line.includes("NTS1001"));
    const pairs = new Set<string>();
    for (const line of lines) {
      const at = /^(.*?):(\d+):(\d+): NTS1001 (.*)$/.exec(line);
      if (!at) continue;
      const [, file, row, col, message] = at;
      const path = gate || record ? relative(root, resolve(root, file!)) : file;
      const cause = generalise(message!);
      const pair: ProfilePair = [`${path}:${row}:${col}`, cause];
      if ((gate || record) && !profilePair(pair))
        throw Error(`refusal site is not a canonical coordinate under the profile source root: ${line}`);
      occurrences.set(cause, (occurrences.get(cause) ?? 0) + 1);
      const locations = sites.get(cause) ?? new Set<string>();
      locations.add(pair[0]);
      sites.set(cause, locations);
      pairs.add(profilePairKey(pair));
    }
    perModule.set(name, { occurrences: lines.length, pairs: pairs.size });
  }

  const totalOccurrences = [...occurrences.values()].reduce((a, b) => a + b, 0);
  const totalPairs = [...sites.values()].reduce((a, set) => a + set.size, 0);
  const distinctSites = new Set([...sites.values()].flatMap(set => [...set])).size;
  const baseline = gate ? readProfileBaseline(readFileSync(BASELINE, "utf8")) : undefined;
  const overCeiling = baseline !== undefined && totalPairs > baseline.ceiling;
  if (record || overCeiling) {
    const complete = completedEmission(from!, modules, runtimeModules(root));
    if (record && !complete) throw Error("profile baseline recording needs a completed emission for every runtime/node module");
    if (complete) {
      const pairs = [...sites.entries()].flatMap(([cause, set]) => [...set].map((site): ProfilePair => [site, cause])).sort(comparePairs);
      if (record) {
        const limit = /^(0|[1-9]\d*)$/.test(ceiling ?? "") ? Number(ceiling) : NaN;
        durableBytes(fileURLToPath(BASELINE), formatProfileBaseline({ commit: commit ?? "", ceiling: limit, pairs }));
      } else if (baseline) {
        process.stdout.write(refusalCeilingReport(baseline, pairs) + "\n");
      }
    }
  }

  console.log(
    `${modules.length} module(s): ${totalOccurrences} refusal occurrence(s) at ` +
    `${distinctSites} site(s), ${totalPairs} (site, cause) pair(s) -- ` +
    `${(totalOccurrences / Math.max(distinctSites, 1)).toFixed(1)}x`,
  );
  // The shell reads these keys independently of the human-readable tally.
  process.stdout.write(
    `gate: modules=${modules.length} occurrences=${totalOccurrences} places=${distinctSites} pairs=${totalPairs}` +
    (baseline ? ` ceiling=${baseline.ceiling}` : "") + "\n",
  );
  console.log("\n  pairs  occurs  module");
  for (const [name, tally] of perModule)
    console.log(`  ${String(tally.pairs).padStart(5)}  ${String(tally.occurrences).padStart(6)}  ${name}`);

  console.log("\n  sites  occurs  cause");
  const ranked = [...sites].sort((a, b) => b[1].size - a[1].size);
  for (const [cause, set] of ranked.slice(0, limit))
    console.log(`  ${String(set.size).padStart(5)}  ${String(occurrences.get(cause)).padStart(6)}  ${cause.slice(0, 96)}`);

  const skewed = ranked.map(([cause, set]) => {
    const count = occurrences.get(cause)!;
    return { cause, count, ratio: count / set.size, size: set.size };
  }).filter(row => row.ratio > 20).sort((a, b) => b.ratio - a.ratio).slice(0, 5);
  if (skewed.length > 0) {
    console.log("\n  most repeated per site (a by-occurrence ranking would lead with these):");
    for (const { cause, count, ratio, size } of skewed)
      console.log(`    ${count} occurrence(s) over ${size} site(s), ${ratio.toFixed(0)}x  ${cause.slice(0, 74)}`);
  }
});
