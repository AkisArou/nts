import {execFile} from "node:child_process";
import {accessSync, constants, globSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync} from "node:fs";
import {tmpdir} from "node:os";
import {dirname, join, relative, resolve} from "node:path";
import {fileURLToPath} from "node:url";
import {promisify} from "node:util";
import {copyFixtureDirectory, fixtureWorkspace} from "../conformance/fixture-workspace.ts";
import {runAsCommand} from "../differential/command-entry/main.ts";
import {limiter} from "./costs.mjs";
import {dataDirectory, fileInput, projectMembers} from "./reader-inputs/main.ts";
import expected from "./gjs-c-expectations.json" with {type: "json"};

const root = fileURLToPath(new URL("../..", import.meta.url));
const ports = dataDirectory(new URL("../../tests/gjs/", import.meta.url));
const projects = projectMembers(new URL("../../tests/gjs/", import.meta.url), "", "compiled-program", {optional: true});
const configPackage = fileInput(new URL("../config/package.json", import.meta.url));
const configSource = dataDirectory(new URL("../config/src/", import.meta.url));
const token = fileURLToPath(new URL("./token.sh", import.meta.url));
const exec = promisify(execFile);
// Refusal counts ratchet like example-refusals. Checker gaps require an exact
// diagnostic and an issue whose fix removes the row.
const refusalLimits = new Map(Object.entries(expected.refusals));
const checkerGaps = new Map(Object.entries(expected.checker));
type Outcome = "built" | "refused" | "checker gap" | "failed";

async function compile(name: string, workspace: string, output: string, binary: string): Promise<Outcome> {
  const project = join(name, "tsconfig.json");
  const out = join(output, name);
  const gap = checkerGaps.get(name);
  const limit = refusalLimits.get(name);
  try {
    await exec(token, ["--case", join(fileURLToPath(projects.url), project), "--backend", "c", "--",
      binary, "build", join(workspace, project), "--product", "demo", "--out", out],
    {maxBuffer: 16 << 20});
    const artifacts = globSync("demo/linux-gnu-*/demo", {cwd: out});
    if (artifacts.length !== 1) throw Error("expected one native demo executable");
    const artifact = join(out, artifacts[0]!);
    accessSync(artifact, constants.X_OK);
    const manifest = JSON.parse(readFileSync(join(dirname(artifact), "build-manifest.json"), "utf8"));
    if (manifest.backend !== "c" || manifest.partial !== false)
      throw Error("expected a complete C build");
    if (gap) throw Error(`now builds; remove the checker expectation for #${gap.issue}`);
    console.log(`  ${name}: built${limit === undefined ? "" : "; remove the stale refusal ceiling"}`);
    return "built";
  } catch (error) {
    const failure = error as Error & {code?: number; stdout?: string; stderr?: string};
    const stderr = failure.stderr ?? "";
    if (failure.code === 1) {
      const diagnostics = [...stderr.matchAll(/^(?:.*?:\d+:\d+: )?(TS\d+ .+)$/gm)].map(match => match[1]);
      if (gap && /^Error: the program does not typecheck$/m.test(stderr)
        && diagnostics.length === 1 && diagnostics[0] === gap.diagnostic) {
        console.log(`  ${name}: checker gap #${gap.issue}: ${gap.diagnostic}`);
        return "checker gap";
      }
      const refusal = /^Error: refusing to build a partial program: (\d+) refusal record\(s\)$/m.exec(stderr);
      if (!gap && limit !== undefined && refusal && diagnostics.length === 0 && Number(refusal[1]) <= limit) {
        console.log(`  ${name}: refused (${refusal[1]} records)\n${stderr.trim()}`);
        return "refused";
      }
    }
    const diagnostics = [failure.stdout, stderr].filter(Boolean).join("").trim();
    console.error(`  ${name}: build failed\n${diagnostics || failure.message}`);
    return "failed";
  }
}

async function check(jobs: number): Promise<number> {
  if (!Number.isSafeInteger(jobs) || jobs < 1) throw Error("gjs-c needs a positive worker count");
  const suite = relative(root, fileURLToPath(ports));
  const directory = mkdtempSync(join(tmpdir(), "nts-gjs-c-"));
  try {
    const workspace = join(directory, "workspace");
    // The compiler generates its target declarations beside each project.
    fixtureWorkspace(root, workspace, [
      "node_modules", "package.json", "runtime", "tsconfig.base.json", "tsconfig.fixtures.json",
      ...[configPackage, configSource].map(input => relative(root, fileURLToPath(input))),
    ]);
    const source = copyFixtureDirectory(root, workspace, suite);
    const packages = join(source, "node_modules", "@nts");
    mkdirSync(packages, {recursive: true});
    const config = join(workspace, relative(root, dirname(fileURLToPath(configPackage))));
    symlinkSync(config, join(packages, "config"));
    const entries = [...new Set(globSync("*/{nts.config.ts,tsconfig.json}", {cwd: source}).map(path => dirname(path)))].sort();
    if (!entries.length) throw Error("gjs-c found no port projects");
    const binary = resolve(root, process.env.NTS_BIN || "target/release/nts");
    accessSync(binary, constants.X_OK);
    const run = limiter(jobs);
    const results = await Promise.all(entries.map(project => run(() => compile(project, source, join(directory, "build"), binary))));
    const missing = [...checkerGaps.keys()].filter(name => !entries.includes(name));
    for (const name of missing) console.error(`  ${name}: missing port with a recorded checker gap`);
    const count = (outcome: Outcome) => results.filter(result => result === outcome).length;
    console.log(`  GTK ports on C: ${entries.length} checked, ${count("built")} built, ${count("refused")} refused, ${count("checker gap")} checker gaps, ${count("failed")} failed`);
    return count("failed") || missing.length ? 1 : 0;
  } finally {
    rmSync(directory, {recursive: true, force: true});
  }
}

runAsCommand(import.meta.url, () => check(Number(process.argv[2])));
