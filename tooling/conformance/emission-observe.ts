import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { BACKENDS, CENSUS_EXECUTION_CPU_SECONDS, linkCommand } from "../census/attempt262.ts";
import { oracle as suiteOracle } from "../census/suites/typescript-oracle.ts";
import { runCheck } from "../differential/check-command.ts";
import { Outcome, completedCompilationRefusal } from "../differential/check-report.ts";
import { prepareOracle } from "../differential/oracle-emit.ts";
import { removeOracleSnapshot } from "../differential/oracle-snapshot.ts";
import { activeCommand, COMPILE_CPU_BOUND_SECONDS, type ActiveOptions } from "../gate/active-command.ts";
import { readAxis } from "./compiled-axis-rows.mjs";
import { filesUnder, type Project, type Subject } from "./emission-inputs.ts";
import { observeOutcomeNode } from "./outcomes-oracle.ts";
import { OUTCOME_ORACLE_PRELOADS, outcomeSourceAssets } from "./outcomes-project.ts";
import { beforeTerminalDiagnostic } from "./output-prefix.ts";

export const BACKEND_NAMES = ["c", "llvm", "jvm"] as const;
export type Backend = typeof BACKEND_NAMES[number];
export type Arm = { bin: string; identity: string };
export type Context = { root: string; env: NodeJS.ProcessEnv; command?: typeof activeCommand };
export type Result = Awaited<ReturnType<typeof activeCommand>>;
export type Emitted = {
  out: string; stdout: string; diagnostics: string; files: string[]; support: string[];
  executable?: string; linked?: boolean;
  status: "emitted" | "refused" | "crash" | "unmeasured"; detail: string;
};
type Printed = { stdout: string; stderr: string };
export type Answer = { kind: "agrees" | "wrong" | "unmeasured"; detail: string; observation?: string;
  coverage?: { compared: number; expected: number; unavailable: number; declined: number } };

export const nativeSource = (file: string) => /\.(?:c|h|inc)$/.test(file);

export function command(ctx: Context, cmd: string, args: readonly string[], options: Partial<ActiveOptions> = {}) {
  return (ctx.command ?? activeCommand)(cmd, args, { cwd: ctx.root, env: ctx.env,
    ownCpuSeconds: COMPILE_CPU_BOUND_SECONDS, eachProcessCpuSeconds: COMPILE_CPU_BOUND_SECONDS,
    maxBuffer: 32 * 1024 ** 2, reportLiveness: false, ...options });
}

function stopped(result: Result): string | undefined {
  return result.timeout ?? result.hung ?? result.runaway ?? result.error?.message ??
    (result.signal === "SIGKILL" || result.signal === "SIGTERM" ? result.signal : undefined);
}

export async function workload(ctx: Context, project: Project, after: Arm): Promise<string | undefined> {
  const file = project.workload;
  if (!file) return undefined;
  const dir = dirname(file), text = readFileSync(file, "utf8");
  const exports = [...text.matchAll(/^export\s+(?:async\s+)?function\s+(\w+)\s*\(/gm)].map(match => match[1]!);
  if (["driver.cpp", "driver.java", "driver.mjs"].every(name => existsSync(join(dir, name))) && exports.length) {
    return exports.join(",");
  }
  if (exports.includes("work")) return "work";
  const result = await command(ctx, after.bin, ["bench-workload", file, project.config, "--json"]);
  if (stopped(result) || result.status !== 0) throw Error(`bench-workload: ${stopped(result) ?? result.stderr.trim()}`);
  const { callee } = JSON.parse(result.stdout);
  if (typeof callee !== "string" || !callee) throw Error("bench-workload did not name an entry");
  return callee;
}

export async function emit(ctx: Context, subject: Subject, project: Project, backend: Backend,
  arm: Arm, out: string, entry?: string): Promise<Emitted> {
  mkdirSync(out, { recursive: true });
  const addon = project.mode === "axis" && subject.name.startsWith("runtime/node/") && backend !== "jvm";
  const main = project.mode === "whole" || subject.corpus === "benchmarks";
  const flags = [...(backend === "jvm" ? [] : ["--rc"]), ...(addon ? ["--napi"] : main ? ["--main"] : []),
    ...(entry ? ["--entry", entry] : [])];
  const result = await command(ctx, arm.bin, [`emit-${backend}`, project.config, "--out", out, ...flags]);
  save(out, "emit", result);
  const outputs = filesUnder(out).map(file => relative(out, file));
  const files = outputs.filter(file =>
    /^(program\.(c|h|ll)|nts-runtime\.jar)$/.test(file) || (file.endsWith(".class") && !file.startsWith("nts/rt/")));
  const support = backend === "jvm" ? [] : outputs.filter(file => nativeSource(file) && !files.includes(file));
  const linkArgs: string[] | null = backend === "jvm" ? null : linkCommand(result.stdout);
  const executable = linkArgs?.[linkArgs.indexOf("-o") + 1];
  const code = files.some(file => backend === "jvm" ? file.endsWith(".class") : file === (backend === "llvm" ? "program.ll" : "program.c"));
  const diagnostics = (result.stdout + "\n" + result.stderr).replaceAll(out, "<out>");
  const hold = stopped(result);
  const crashed = result.signal || /panicked at|stack overflow|invalid HIR/i.test(diagnostics);
  const refused = /\b(?:NTS\d{4}|TS\d{4,5})\b/.test(diagnostics) && !/invalid HIR/i.test(diagnostics);
  const status = hold ? "unmeasured" : crashed ? "crash" : code && result.status === 0 ? "emitted" : refused ? "refused" : "unmeasured";
  return { out, files, support, status, stdout: result.stdout, diagnostics, ...(executable ? { executable } : {}),
    detail: hold ?? (crashed ? String(result.signal ?? "compiler failed") : `emitter exit ${result.status}${code ? "" : ", no generated program"}`) +
      (code ? "" : ` ${result.stderr.trim().split("\n")[0]?.slice(0, 180) ?? ""}`) };
}

function save(out: string, label: string, printed: Printed) {
  writeFileSync(join(out, label + ".stdout"), printed.stdout);
  writeFileSync(join(out, label + ".stderr"), printed.stderr);
}

/** Link from the compiler receipt using the census native link recipe. */
async function link(ctx: Context, backend: Backend, arm: Arm, emission: Emitted): Promise<Answer | undefined> {
  if (emission.linked) return undefined;
  const result = await BACKENDS[backend].prepare(emission.stdout, emission.out, {
    cc: ctx.env.CC ?? "clang", nts: arm.bin, deferLiveness: true,
  });
  if ("bucket" in result) return { kind: result.bucket === "unsupported" ? "wrong" : "unmeasured",
    detail: `link: ${("buildDiagnostic" in result && result.buildDiagnostic) || result.why}` };
  emission.linked = true;
  return undefined;
}

export async function stripped(ctx: Context, backend: Backend, arm: Arm, emission: Emitted, executable: string): Promise<Buffer | Answer> {
  const failed = await link(ctx, backend, arm, emission);
  if (failed) return failed;
  const path = join(emission.out, "stripped");
  const result = await command(ctx, "strip", ["-o", path, executable], { cwd: emission.out });
  if (stopped(result) || result.status !== 0) return { kind: "unmeasured", detail: `strip: ${stopped(result) ?? result.stderr}` };
  return readFileSync(path);
}

export async function nodeAnswer(subject: Subject, project: Project, dir: string): Promise<Printed> {
  mkdirSync(dir, { recursive: true });
  const source = project.source!;
  if (subject.corpus === "typescript") {
    let output: Printed | undefined;
    const result = await suiteOracle(readFileSync(source, "utf8"), dir, (stdout, stderr) => { output = { stdout, stderr }; });
    if (!result.ok || !output) throw Error(`Node oracle: ${result.ok ? "no output" : result.why}`);
    return output;
  }
  const outcomes = subject.corpus === "outcomes";
  const preloads = outcomes ? [...OUTCOME_ORACLE_PRELOADS] : [];
  const owner = await prepareOracle({ entry: source, directory: join(dir, "oracle"), project: project.config, preloads,
    ...(outcomes ? { sourceAssets: outcomeSourceAssets() } : {}) });
  try {
    const result = observeOutcomeNode(owner, source, dirname(project.config), preloads);
    if (!result.complete) throw Error(`Node oracle: ${result.result}`);
    return result.printed;
  } finally { removeOracleSnapshot(dirname(owner.manifest)); }
}

async function check(ctx: Context, project: Project, backend: Backend, arm: Arm, out: string): Promise<Answer> {
  const { record, result, incomplete, stopped: held } = await runCheck(arm.bin, project.config, {
    cwd: ctx.root, env: { ...ctx.env, NTS_BACKEND: backend, NTS_RC: backend === "jvm" ? "0" : "1" },
    timeoutOutcome: true, reportLiveness: false, ...(ctx.command ? { run: ctx.command } : {}),
  });
  save(out, "answer", result);
  const { outcome } = record;
  if (incomplete || held || outcome === Outcome.TIMEOUT || outcome === Outcome.PENDING || outcome === Outcome.NOTHING) {
    return { kind: "unmeasured", detail: record.first || outcome };
  }
  const agreed = outcome === Outcome.AGREES || outcome === Outcome.PARTIAL;
  if (!agreed && !completedCompilationRefusal(record) && record.checked === 0 &&
    ![Outcome.DISAGREES, Outcome.ABORTED].some(kind => kind === outcome)) {
    return { kind: "unmeasured", detail: record.first || outcome };
  }
  const observation = JSON.stringify([outcome, record.checked, record.expected, record.declined,
    record.unavailable, record.refused, record.answers]);
  return { kind: agreed ? "agrees" : "wrong",
    detail: [record.first || outcome, ...record.answers.slice(0, 2)].join(" "), observation,
    coverage: { compared: record.checked, expected: record.expected, unavailable: record.unavailable ?? 0, declined: record.declined } };
}

async function axis(ctx: Context, subject: Subject, arm: Arm, out: string): Promise<Answer> {
  const name = basename(subject.name);
  const script = new URL("./compiled-axis.ts", import.meta.url);
  const result = await command(ctx, process.execPath, [script.pathname, name], {
    env: { ...ctx.env, NTS_BIN: arm.bin, NTS_ADDON_OUT: join(out, "addons"), NTS_CONFORMANCE_OUT: join(out, "axis"),
      NTS_CONFORMANCE_RC: "1" },
  });
  save(out, "answer", result);
  if (stopped(result)) return { kind: "unmeasured", detail: stopped(result)! };
  const row = readAxis(result.stdout).get(name);
  if (!row || row.unmeasured) return { kind: "unmeasured", detail: row?.unmeasured ?? "compiled Node tests emitted no result" };
  if (row.failed) return { kind: "wrong", detail: row.failed };
  if (!row.realFiles) return { kind: "unmeasured", detail: "compiled Node tests produced no per-file observations" };
  return { kind: "agrees", detail: "compiled Node tests measured", observation: JSON.stringify(row.realFiles) };
}

export async function answer(ctx: Context, subject: Subject, project: Project, backend: Backend, arm: Arm,
  emission: Emitted, oracle: () => Promise<Printed>): Promise<Answer> {
  if (emission.status !== "emitted") return { kind: "wrong", detail: emission.detail, observation: emission.diagnostics };
  if (project.mode === "axis" && backend === "c" && subject.name.startsWith("runtime/node/")) {
    return axis(ctx, subject, arm, emission.out);
  }
  if (project.mode !== "whole") return check(ctx, project, backend, arm, emission.out);
  const reference = await oracle();
  save(emission.out, "node", reference);
  const linked = await link(ctx, backend, arm, emission);
  if (linked) return linked;
  const [runner, args] = backend === "jvm" ? BACKENDS.jvm.run(emission.out, {}) :
    [resolve(emission.out, emission.executable ?? "program"), []] as const;
  const result = await command(ctx, runner, args, {
    cwd: dirname(project.config), ownCpuSeconds: CENSUS_EXECUTION_CPU_SECONDS,
    eachProcessCpuSeconds: CENSUS_EXECUTION_CPU_SECONDS,
  });
  save(emission.out, "answer", result);
  const hold = stopped(result);
  if (hold) return { kind: "unmeasured", detail: hold };
  const uncaught = /^nts: uncaught (.+)$/m.exec(result.stderr)?.[0];
  const nodeUncaught = /^nts: uncaught (.+)$/m.exec(reference.stderr)?.[0];
  const stderr = beforeTerminalDiagnostic(result.stderr, "uncaught");
  const exitAgrees = nodeUncaught ? uncaught === nodeUncaught : result.status === 0;
  const agrees = exitAgrees && result.stdout === reference.stdout && stderr === beforeTerminalDiagnostic(reference.stderr, "uncaught");
  return { kind: agrees ? "agrees" : "wrong",
    detail: agrees ? "agrees with Node" : result.signal ?? uncaught ?? (result.status ? `exit ${result.status}` : "wrong answer"),
    observation: JSON.stringify([result.status, result.signal, result.stdout, stderr, uncaught]) };
}
