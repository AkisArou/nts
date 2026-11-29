import {spawn} from "node:child_process";
import {globSync, readFileSync} from "node:fs";
import {dirname, join, relative} from "node:path";
import {createInterface} from "node:readline";
import {fileURLToPath} from "node:url";
import {compilerStop} from "../conformance/compile-diagnostics.ts";
import {runAsCommand} from "../differential/command-entry/main.ts";
import {limiter} from "./costs.mjs";
import {failureIdentityFrame, type FailureRow} from "./failure-identity.ts";
import {fileInput, projectMembers} from "./reader-inputs/main.ts";

const programs = projectMembers(new URL("../../tests/programs/", import.meta.url), "", "compiled-program");
const table = fileInput(new URL("./example-refusals", import.meta.url));
const token = new URL("./token.sh", import.meta.url);

type Observation = {count: number} | {panic: string} | {unmeasured: string};

function observe(project: string, binary: string): Promise<Observation> {
  return new Promise(resolve => {
    const child = spawn(fileURLToPath(token), ["--case", project, "--backend", "c", "--", binary, "hir", project],
      {stdio: ["ignore", "pipe", "pipe"]});
    let count = 0, diagnostic = "", spawnError: Error | undefined, panic: string[] | undefined;
    const tally = (line: string) => { if (/NTS100[0-9]/.test(line)) count++; };
    // The raw HIR can be large. Keep only the tally and the diagnostic needed on a stop.
    createInterface({input: child.stdout}).on("line", tally);
    createInterface({input: child.stderr}).on("line", line => {
      tally(line);
      diagnostic ||= line.trim();
      if (!panic && /^thread '[^']*'(?: \(\d+\))? panicked at /.test(line)) panic = [line];
      else if (panic?.length === 1 && line.trim()) panic.push(line);
    });
    child.once("error", error => { spawnError = error; });
    child.once("close", (status, signal) => {
      if (spawnError) resolve({unmeasured: spawnError.message});
      else if (status === 0) resolve({count});
      else if (status === 101 && panic) resolve({panic: compilerStop(panic.join("\n"), status, null)});
      else resolve({unmeasured: [signal ?? `exit ${status}`, diagnostic].filter(Boolean).join(": ")});
    });
  });
}

async function check(jobs: number): Promise<number> {
  if (!Number.isSafeInteger(jobs) || jobs < 1) throw Error("example-refusals needs a positive worker count");
  const limits = new Map<string, number>();
  for (const line of readFileSync(table, "utf8").split("\n")) {
    const [name, count] = line.trim().split(/\s+/);
    if (!name || name.startsWith("#")) continue;
    if (!count || !/^\d+$/.test(count) || !Number.isSafeInteger(Number(count)) || limits.has(name)) {
      throw Error(`malformed refusal limit for ${name}`);
    }
    limits.set(name, Number(count));
  }
  const directory = relative(process.cwd(), fileURLToPath(programs.url));
  const projects = globSync("*/tsconfig.json", {cwd: directory}).sort()
    .filter(path => !["invalid", "unsupported"].includes(dirname(path)));
  if (!projects.length) throw Error("example-refusals found no projects");
  const binary = process.env.NTS_BIN || "./target/release/nts";
  const run = limiter(jobs);
  const observations: Observation[] = await Promise.all(projects.map(path => run(() => observe(join(directory, path), binary))));

  const rows: FailureRow[] = [], bad: string[] = [], notes: string[] = [];
  let listed = 0, complete = true;
  for (const [index, project] of projects.entries()) {
    const name = dirname(project), want = limits.get(name), observation = observations[index]!;
    limits.delete(name);
    if ("unmeasured" in observation) {
      complete = false;
      bad.push(`${name}: nts hir NOT MEASURED: ${observation.unmeasured}`);
      continue;
    }
    if ("panic" in observation) {
      bad.push(`nts hir crashed on: ${name}: ${observation.panic}`);
      rows.push(["compiler-panic", name, observation.panic]);
      continue;
    }
    const {count} = observation;
    if (count) listed++;
    if (count > (want ?? 0)) {
      bad.push(want === undefined ? `${name} refuses ${count} and is not in tooling/gate/example-refusals`
        : `${name} refuses ${count}, up from ${want}`);
      rows.push(want === undefined ? ["unlisted-refusal", name, String(count)]
        : ["above-refusal-limit", name, String(want), String(count)]);
    } else if (!count && want !== undefined) {
      notes.push(`${name} refuses nothing now, was ${want} -- remove it from the table`);
    } else if (want !== undefined && count < want) {
      notes.push(`${name} refuses ${count}, down from ${want} -- edit the table`);
    }
  }
  for (const [name, want] of limits) notes.push(`${name} refuses nothing now, was ${want} -- remove it from the table`);
  console.log(`  ${listed} example(s) carry a refusal${bad.length ? "" : ", all accounted for"}`);
  if (notes.length) console.log(`  progress, and the table is stale:\n    ${notes.join("\n    ")}`);
  if (bad.length) console.log(`  a fixture is measuring less than it says:\n    ${bad.join("\n    ")}`);
  if (complete && rows.length) process.stdout.write(failureIdentityFrame("example-refusals", rows));
  return bad.length ? 1 : 0;
}

runAsCommand(import.meta.url, () => check(Number(process.argv[2])));
