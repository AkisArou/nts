import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { promisify } from "node:util";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { ownMemory } from "../gate/test-host-observations.ts";
import { newTestScratch, removeTestScratch } from "../gate/test-scratch.ts";
import { prepareProject, prioritized, type Subject } from "./emission-inputs.ts";
import { workload, type Context, type Result } from "./emission-observe.ts";
import { classifyC, compareGroups, type Settings } from "./emitted-diff.ts";

const execute = promisify(execFile);

function fixture(t: TestContext) {
  const root = newTestScratch("emitted-diff");
  t.after(() => removeTestScratch(root));
  const trace = join(root, "trace");
  writeFileSync(trace, "");
  const compiler = (arm: string) => {
    const bin = join(root, arm);
    writeFileSync(bin, `#!${process.execPath}
import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
const [verb, project, ...flags] = process.argv.slice(2);
const after = ${arm === "after"};
if (verb === "--help") {
  console.log("  check compile and compare");
} else if (verb === "bench-workload") {
  console.log(JSON.stringify({callee:"measure"}));
} else {
  const name = basename(dirname(project));
  const shape = readFileSync(join(dirname(project), "scenario"), "utf8");
  appendFileSync(${JSON.stringify(trace)}, name + " " + verb + " " + after + "\\n");
  if (verb === "check") {
    console.log("checked 1 cases across 1 function");
    if (after && ["wrong", "runtime-wrong"].includes(shape)) {
      console.log("disagree between the compiled program and node\\n  nts  1\\n  node 0");
      process.exitCode = 1;
    } else console.log("agreed on every case");
  } else {
    const out = flags[flags.indexOf("--out") + 1];
    mkdirSync(out, { recursive: true });
    if (shape === "refused") {
      console.error(after ? "NTS1002 second blocker" : "NTS1001 first blocker");
      process.exitCode = 1;
    } else if (verb === "emit-c") {
      if (after && shape === "crash") {
        console.error("thread 'main' panicked at fixture");
        process.exitCode = 101;
      } else {
        const name = after && shape === "renumbered" ? "f19" : "f12";
        const value = after && ["body", "wrong"].includes(shape) ? 2 : 1;
        writeFileSync(join(out, "program.c"), after && shape === "lost"
          ? "int other;\\n" : "int " + name + "(void) {\\n  return " + value + ";\\n}\\n");
      }
    } else writeFileSync(join(out, verb === "emit-jvm" ? "One.class" : "program.ll"), "same");
    if (verb !== "emit-jvm" && shape !== "refused") {
      writeFileSync(join(out, "nts_runtime_part_array_storage.h"), after && shape.startsWith("runtime-") ? "changed" : "original");
    }
  }
}
`, { mode: 0o755 });
    return { bin, identity: arm };
  };
  const observations = ownMemory(join(root, "observations"), { clock: { kind: "fixed", now: 0 } });
  const env = fixtureEnvironment(t, { ...observations, NTS_ORACLE_TYPESCRIPT: root });
  const ctx: Context = { root, env, command: async (bin, args, options) => {
    const elapsedMs = 0;
    if (args[0] === "emit-c" && args[1]?.includes("/timeout/")) {
      return { status: null, signal: "SIGTERM", stdout: "", stderr: "", out: "", elapsedMs, timeout: "CPU budget exceeded" };
    }
    try {
      const result = await execute(bin, [...args], { cwd: options.cwd, env: options.env });
      return { ...result, status: 0, signal: null, out: result.stdout + result.stderr, elapsedMs };
    } catch (error) {
      const result = error as { code: number; signal: NodeJS.Signals | null; stdout: string; stderr: string };
      return { status: result.code, signal: result.signal, stdout: result.stdout, stderr: result.stderr,
        out: result.stdout + result.stderr, elapsedMs } satisfies Result;
    }
  } };
  const settings: Settings = { ...ctx, before: compiler("before"), after: compiler("after"),
    cache: join(root, "kept"), shared: "recipe" };
  function subject(name: string, shape = name): Subject {
    const path = "tests/programs/" + name, dir = join(root, path);
    mkdirSync(dir, { recursive: true });
    const files = [join(dir, "tsconfig.json"), join(dir, "scenario")];
    writeFileSync(files[0]!, "{}");
    writeFileSync(files[1]!, shape);
    return { name: path, corpus: "programs", spread: "programs", size: 2, files };
  }
  const lines: string[] = [];
  return { root, settings, subject, lines, measure: (rows: Subject[], first = false) => compareGroups(settings, rows, first, line => lines.push(line)),
    calls: () => readFileSync(trace, "utf8").trim().split("\n") };
}

test("C classification keeps literals and operand identity while ignoring identifier numbers", () => {
  const before = "int f12(int v1, int v2) {\n  log(v1, v2);\n  return v1 + \"value1\"[0];\n}";
  const renumbered = before.replaceAll("f12", "f9").replaceAll("v1", "v4").replaceAll("v2", "v3");
  assert.deepEqual(classifyC(before, renumbered, "", "").changes, ["renumbering only"]);
  assert.deepEqual(classifyC(before, renumbered.replace("return v4", "return v3"), "", "").changes, ["bodies"]);
  assert.deepEqual(classifyC(before, renumbered.replace("value1", "value2"), "", "").changes, ["bodies"]);
  assert.deepEqual(classifyC(before, renumbered, "int field;", "long field;").changes, ["layout"]);
  const cold = "int __nts_fn___cold_module__init__3(void) {\n  return 0;\n}";
  assert.deepEqual(classifyC(cold, "", "", "").lost, []);
});

test("runs changed emission, keeps both arms for failures, and holds timeouts", async t => {
  const f = fixture(t);
  const rows = ["equal", "renumbered", "body", "wrong", "crash", "lost", "timeout"].map(name => f.subject(name));
  assert.equal(await f.measure(rows), 1);
  assert.match(f.lines.join("\n"), /CHANGED tests\/programs\/renumbered \[c\] renumbering only/);
  assert.match(f.lines.join("\n"), /CHANGED tests\/programs\/body \[c\] bodies/);
  assert.match(f.lines.join("\n"), /REGRESSED tests\/programs\/wrong \[c\].*node 0.*before.*after/);
  assert.match(f.lines.join("\n"), /REGRESSED tests\/programs\/crash \[c\] crash/);
  assert.match(f.lines.join("\n"), /REGRESSED tests\/programs\/lost \[c\] lost function/);
  assert.match(f.lines.join("\n"), /UNMEASURED tests\/programs\/timeout \[c\].*CPU budget exceeded/);
  assert.ok(f.calls().includes("body check true"));
  assert.ok(f.calls().includes("wrong check false"));
  assert.ok(!f.calls().some(call => call.startsWith("equal check")));
  assert.equal(await f.measure([rows.at(-1)!]), 2);
});

test("changed runtime files trigger checks for identical generated code without a link command", async t => {
  const f = fixture(t);
  assert.equal(await f.measure([f.subject("runtime-agrees")]), 0);
  assert.equal(await f.measure([f.subject("runtime-wrong")]), 1);
  for (const backend of ["c", "llvm"]) {
    assert.ok(f.lines.some(line => line.startsWith(`CHANGED tests/programs/runtime-agrees [${backend}] native support changed`)));
    const wrong = f.lines.find(line => line.startsWith(`REGRESSED tests/programs/runtime-wrong [${backend}] native support changed`));
    assert.ok(wrong);
    assert.match(wrong, /node 0/);
    const [, before, after] = / \| before (\S+) \| after (\S+)$/.exec(wrong)!;
    const file = "nts_runtime_part_array_storage.h";
    assert.equal(readFileSync(join(before!, file), "utf8"), "original");
    assert.equal(readFileSync(join(after!, file), "utf8"), "changed");
  }
  assert.equal(f.calls().filter(call => call === "runtime-agrees check true").length, 2);
  assert.equal(f.calls().filter(call => call === "runtime-wrong check false").length, 2);
});

test("a new diagnostic between two refusals is a changed result", async t => {
  const f = fixture(t);
  assert.equal(await f.measure([f.subject("refused")], true), 0);
  assert.match(f.lines.join("\n"), /CHANGED .*refusal gained \(NTS1002 second blocker\), refusal lost \(NTS1001 first blocker\)/);
  assert.ok(!f.calls().some(call => call.includes(" check ")));
});

test("kept comparisons skip work and changing a source invalidates only its subject", async t => {
  const f = fixture(t), equal = f.subject("equal"), body = f.subject("body");
  assert.equal(await f.measure([equal, body]), 0);
  const count = f.calls().length;
  assert.equal(await f.measure([equal, body]), 0);
  assert.equal(f.calls().length, count);
  assert.match(f.lines.at(-1)!, /6 kept/);
  writeFileSync(body.files[1]!, "renumbered");
  assert.equal(await f.measure([equal, body]), 0);
  assert.ok(f.calls().length > count);
  assert.ok(f.calls().slice(count).every(call => call.startsWith("body ")));
});

test("one compiler compared with itself reports identical emission", async t => {
  const f = fixture(t);
  f.settings.after = f.settings.before;
  assert.equal(await f.measure([f.subject("body"), f.subject("wrong")]), 0);
  assert.match(f.lines.at(-1)!, /6 equal, 0 changed, 0 regressed, 0 unmeasured/);
  assert.equal(f.calls().length, 6);
});

test("first finishes its group and does not start the next group", async t => {
  const f = fixture(t);
  const first = [f.subject("wrong"), ...Array.from({ length: 17 }, (_, index) => f.subject(`equal-${index}`, "equal"))];
  assert.equal(await f.measure([...first, f.subject("later", "body")], true), 1);
  assert.equal(f.lines.filter(line => line.startsWith("group ")).length, 1);
  assert.ok(!f.calls().some(call => call.startsWith("later ")));
});

test("the first cases cover each corpus and suite folders keep their representatives together", () => {
  const row = (name: string, size: number, spread: string, corpus: Subject["corpus"] = "typescript"): Subject =>
    ({ name, size, spread, corpus, files: [] });
  const rows = [
    row("large", 15_000, "a"), row("alternate", 50, "a"), row("detail", 80, "a"), row("small", 1, "a"),
    row("next", 2, "b"), row("detail-b", 90, "b"), row("benchmark", 10_000, "benchmarks", "benchmarks"),
  ];
  assert.deepEqual(prioritized(rows).map(subject => subject.name),
    ["small", "benchmark", "detail", "next", "detail-b", "alternate", "large"]);
});

test("a benchmark without a config uses its workload entry and full fixture directory", async t => {
  const f = fixture(t), name = "benchmarks/cases/sample", dir = join(f.root, name);
  mkdirSync(dir, { recursive: true });
  const source = join(dir, "case.ts");
  writeFileSync(source, "export function measure(n: number) { return n; }");
  const project = prepareProject(f.root, { name, corpus: "benchmarks", files: [source], spread: "benchmarks", size: 1 }, join(f.root, "input"));
  assert.deepEqual(JSON.parse(readFileSync(project.config, "utf8")).include, [dir + "/"]);
  assert.equal(await workload(f.settings, project, f.settings.after), "measure");
  assert.ok(!existsSync(join(dir, "tsconfig.json")));
  writeFileSync(join(dir, "launch.json"), JSON.stringify({ metric: "launch-to-exit" }));
  const launch = prepareProject(f.root, { name, corpus: "benchmarks", files: [source], spread: "benchmarks", size: 1 }, join(f.root, "input"));
  assert.equal(launch.mode, "whole");
  assert.equal(launch.source, source);
  assert.equal(await workload(f.settings, launch, f.settings.after), undefined);
});
