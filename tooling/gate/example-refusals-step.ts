import {globSync} from "node:fs";
import {dirname, join, relative} from "node:path";
import {fileURLToPath} from "node:url";
import {runAsCommand} from "../differential/command-entry/main.ts";
import {limiter} from "./costs.mjs";
import {observeExampleRefusals, readExampleRefusals} from "./example-refusals.ts";
import {failureIdentityFrame, type FailureRow} from "./failure-identity.ts";
import {projectMembers} from "./reader-inputs/main.ts";

const programs = projectMembers(new URL("../../tests/programs/", import.meta.url), "", "compiled-program");

async function check(jobs: number): Promise<number> {
  if (!Number.isSafeInteger(jobs) || jobs < 1) throw Error("example-refusals needs a positive worker count");
  const limits = readExampleRefusals();
  const directory = relative(process.cwd(), fileURLToPath(programs.url));
  const projects = globSync("*/tsconfig.json", {cwd: directory}).sort()
    .filter(path => !["invalid", "unsupported"].includes(dirname(path)));
  if (!projects.length) throw Error("example-refusals found no projects");
  const binary = process.env.NTS_BIN || "./target/release/nts";
  const run = limiter(jobs);
  const observations = await Promise.all(projects.map(path => run(() => observeExampleRefusals(join(directory, path), binary))));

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
  for (const name of limits.keys()) {
    bad.push(`${name}: no measured project for this refusal limit -- remove it from the table`);
    rows.push(["missing-refusal-project", name]);
  }
  console.log(`  ${listed} example(s) carry a refusal${bad.length ? "" : ", all accounted for"}`);
  if (notes.length) console.log(`  progress, and the table is stale:\n    ${notes.join("\n    ")}`);
  if (bad.length) console.log(`  a fixture is measuring less than it says:\n    ${bad.join("\n    ")}`);
  if (complete && rows.length) process.stdout.write(failureIdentityFrame("example-refusals", rows));
  return bad.length ? 1 : 0;
}

runAsCommand(import.meta.url, () => check(Number(process.argv[2])));
