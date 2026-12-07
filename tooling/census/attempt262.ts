// Build one Test262 body, run it, and say what happened. Shared by every runner.
//
// `run262.ts` (one process, one file at a time) and `conformance262.ts` (the
// whole suite, in parallel workers) both call `attempt` from here. It was
// written inside `run262.ts`, and a second runner with its own copy would be a
// second derivation of "what did this file do" -- the first time the two
// disagreed, two reports would describe different programs under one corpus's
// name. `project.ts` exists for the same reason one step earlier.

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync } from "node:fs";
import { join } from "node:path";

import { caseRoot, environment, flagsOf, materialise, placeOf, workspace } from "./project.ts";
import { jvmRun } from "../jvm/launch.ts";
import { compileActive } from "./worker-memory.ts";
import { bundledDependencies } from "../conformance/node-deps.mjs";
import { beforeTerminalDiagnostic, nativeDecline, outputPrefixes } from "../conformance/output-prefix.ts";
import { compilerExternalStop, compilerStop, compilerStopped } from "../conformance/compile-diagnostics.ts";
import { outputOracle } from "./output-oracle.ts";
import {SelfCheckFailure} from "../conformance/terminal-verdict.ts";
import { activeCommand, CommandNotMeasuredError, COMPILE_CPU_BOUND_SECONDS, type ActiveOptions } from "../gate/active-process.ts";
import { ToolingInstrumentError } from "../gate/step-result.ts";
import {censusPhaseCosts,recordCensusPhaseFrame,type CensusPhaseCosts} from './phase-costs.ts';

// The census runs a whole executable. The differential calibration measures
// calls through its comparison harness.
export const CENSUS_EXECUTION_CPU_SECONDS = 30;

export function censusCpuTimeout(phase: "emit" | "host link" | "execution", timeoutDiagnostic: string) {
  const bound = phase === "execution" ? CENSUS_EXECUTION_CPU_SECONDS : COMPILE_CPU_BOUND_SECONDS;
  return { bucket: "timeout" as const, why: `${phase} exceeded ${bound} CPU seconds`, timeoutDiagnostic };
}

type CaseCommandTools = { phaseCosts?: CensusPhaseCosts; deferLiveness?: true };

async function runCaseCommand(tools: CaseCommandTools, command: string, args: string[], options: ActiveOptions) {
  const result = await (tools.phaseCosts?.run.bind(tools.phaseCosts) ?? activeCommand)(command, args, {
    ...options, ...(tools.deferLiveness ? { reportLiveness: false as const } : {}),
  });
  if (result.hung || result.runaway) throw new CommandNotMeasuredError(result);
  return result;
}

async function compileHost(tools: CaseCommandTools & { cc: string }, args: string[], cwd: string, maxBuffer: number) {
  // This command returns its observation to the caller, which owns the step receipt.
  const { NTS_GATE_STEP_RESULT: _stepReceipt, ...env } = environment();
  const result = await runCaseCommand(tools, tools.cc, args, {
    cwd, env, eachProcessCpuSeconds: COMPILE_CPU_BOUND_SECONDS, maxBuffer,
  });
  if (result.timeout || result.status !== 0 || result.error) {
    throw Object.assign(new Error(`host compiler failed: ${tools.cc}`), result);
  }
}

/**
 * What the compiler printed as it stopped, as it printed it: its panic, from
 * the line that names it up to the note after it, or else its last lines. The
 * row's `buildDiagnostic` is the stop's stable identity, with its paths and
 * numbers taken out, for a record; this is what a reader of the run's log needs
 * to find the defect, since the case's scratch goes when the run ends.
 */
export function stoppedWith(output: string): string {
  const lines = output.split("\n").map((line) => line.trimEnd()).filter((line) => line.trim() !== "");
  const at = lines.findIndex((line) => /^thread '[^']*'(?: \(\d+\))? (?:panicked at |has overflowed its stack)|^memory allocation of \d+ bytes failed/.test(line.trim()));
  if (at === -1) return lines.length ? lines.slice(-6).join("\n") : "(it printed nothing)";
  const note = lines.findIndex((line, index) => index > at && /^note: /.test(line.trim()));
  return lines.slice(at, note === -1 ? at + 6 : note).join("\n").slice(0, 2000);
}

/** The text of a refusal, after the code: `… NTS1001 <this part>`. */
const FIRST_REFUSAL = /NTS\d{4}\s+(.*?)(?: is not supported by this lowering yet)?$/m;
const FIRST_CODE = /NTS\d{4}/;

/**
 * `TS2322 Type 'string' is not assignable to type 'number'.` — code and message.
 *
 * **The largest bucket in this census recorded nothing but its own name.** The
 * `typescript` branch below tested `/^TS\d{4,5}/m` and threw the match away, so
 * 2,747 of 4,812 files — 57% — arrived as `{why: "typescript"}` and the ranked
 * refusal list ranked the other 43%. The reasoning for why that is not enough is
 * already written out one branch further down, for `lowering`: "a run that
 * records only the bucket can say 413 files are blocked and nothing about what
 * to fix". The same question, asked of the smaller half only.
 *
 * Identifiers are redacted the way `FIRST_REFUSAL`'s are, so that a hundred
 * files naming a hundred different names rank as one shape — single quotes here
 * rather than backticks, because that is how TypeScript quotes them.
 */
// A checker diagnostic now carries its place, so the code is not always at
// the line's start: `src/main.js:12:5: TS2769 ...`. The prefix stays optional
// because a rewritten source whose map cannot answer prints the bare code.
const FIRST_TYPE_ERROR = /^(?:\S+ )?(TS\d{4,5})\s+(.*)$/m;

/** `nts: uncaught <Class>: <message>` — the class comes from the descriptor. */
const UNCAUGHT = /^nts: uncaught ([A-Za-z_$][A-Za-z0-9_$]*)(?::|$)/m;

/**
 * The link command, read from what `emit-c` printed rather than rebuilt.
 *
 * `emit-c --out` ends by printing the exact `cc` line a person now runs.
 * Reconstructing it here would be a second derivation of the build, and the
 * first time the runtime gained a source or a library this would link a
 * different program than `nts build` does.
 */
export function linkCommand(emitted) {
  const joined = emitted
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.startsWith("cc ") || line.startsWith("-I"))
    .join(" ")
    .replace(/\\/g, " ");
  if (!joined.includes(" -o ")) return null;
  return joined.replace(/^cc\s+/, "").split(/\s+/).filter((part) => part !== "");
}

/**
 * Every diagnostic in an `emit-c` output, not only the first.
 *
 * The first is what `first` has always recorded, and it ranks *reach*: the
 * compiler reports one blocker at a time, and a case blocked three ways shows
 * up under whichever came first. Recording all of them is what lets a ranking
 * ask the question that clears work -- "in how many cases is this the **only**
 * cause?" -- rather than "in how many is it the first?".
 *
 * Each entry: `code`, the unredacted `raw` observation, a redacted `message`
 * that ranks (identifiers `X`, type ids `N`), its `named` identifiers, and `where`:
 *
 *   body     a line of the test itself
 *   harness  a line of the prepended stand-in -- a fact about us, not the test.
 *            Not its **last** line: a diagnostic's span can start at the
 *            leading trivia of the test's first statement, which begins right
 *            after the stand-in's closing `}`. "A function returning
 *            `IArguments`" was placed there for 50 cases whose function is the
 *            test's own; nothing of ours on that line (a lone `}`) can refuse.
 *   none     TypeScript prints no location, so a checker error says nothing
 *
 * Duplicates (same code, raw message and place) are one entry: a generic copy of
 * one function reports the same line once per instantiation.
 */
const unapostrophe = (text) => text.replace(/(\w)'(t|s|re|ve|ll|d)\b/g, "$1\u2019$2");
const redactQuoted = (text) => unapostrophe(text).replace(/'[^']*'/g, "'X'").replace(/\u2019/g, "'").trim();

export function parseDiagnostics(text) {
  const seen = new Set();
  const found = [];
  for (const raw of text.split("\n")) {
    // `path:line:col: CODE message`, the one shape every diagnostic prints in.
    // A checker diagnostic printed without its place until ff7e6444a, and a
    // bare `TS2345 ...` is still read, as placed nowhere. A backend's own
    // diagnostic is placed nowhere too and carries a prefix instead --
    // `declined: NTS4001 ... (in `fn`)` from emit-jvm and emit-llvm -- which
    // this regex skipped whole, so 66 JVM declines ranked as no root at all.
    const said = /^(?:declined:\s+)?(?:(.*?):(\d+):(\d+):\s+)?(NTS\d{4}|TS\d{4,5})\s+(.*)$/.exec(raw.trim());
    if (said === null) continue;
    const [, file, row, , code, message] = said;
    // A cause in the stand-in is a fact about the stand-in, and ranked as the
    // test's it would top the table -- `harness.ts`'s header has the number
    // (918 refusals in one file, every one of them the harness). `line`, in
    // the test, is counted from its own first line, so a later rule about
    // `where` can be re-applied to stored rows instead of re-running them.
    const place = file === undefined ? { where: "none" } : placeOf(file, Number(row));
    let entry;
    if (code.startsWith("NTS")) {
      const text = message.replace(/ is not supported by this lowering yet$/, "");
      entry = {
        code,
        raw: text.trim(),
        message: text.replace(/`[^`]*`/g, "`X`").replace(/\btype \d+/g, "type N").trim(),
        named: [...new Set(text.match(/`[^`]*`/g) ?? [])].map((quoted) => quoted.slice(1, -1)),
        ...place,
      };
    } else {
      entry = {
        code,
        raw: message.trim(),
        // `can't` is an apostrophe, not a quote: left in, it pairs with the
        // next quote and the redaction eats the text between them.
        message: redactQuoted(message),
        named: [...new Set(unapostrophe(message).match(/'[^']*'/g) ?? [])].map((quoted) => quoted.slice(1, -1)),
        ...place,
      };
    }
    const key = JSON.stringify([entry.code, entry.raw, entry.where]);
    if (seen.has(key)) continue;
    seen.add(key);
    found.push(entry);
  }
  return found;
}

/**
 * The printed link command, with every source but `program.c` replaced by an
 * object compiled once and kept.
 *
 * **Why.** Every case compiles the whole C runtime at `-O2` -- the same
 * `nts_runtime.c` for every one of 1,803 recorded cases -- and that was the
 * run: 1.8 cases a second, seventeen minutes, too slow to gate on. Only
 * `program.c` differs between cases.
 *
 * **Why it is the same program.** The printed command already compiles each
 * source as its own translation unit; this splits the one `cc` into a `-c` per
 * source and a link, with the same flags, and no LTO is involved. It
 * transforms the command `emit-c` printed rather than reconstructing one, so a
 * runtime that gains a source gains it here too.
 *
 * **Keyed by content**: the flags, the source, and every local header the
 * source *transitively includes* -- so a changed runtime or a different
 * compiler's output is a miss, never a stale hit. Not every header in the
 * directory: `program.h` differs per program and nothing in the build includes
 * it (it is for foreign callers), and keying on it made 55 of 120 lookups miss
 * on a cold run where three should have. `tools.objectCache` unset (or `NTS_CENSUS_NO_OBJECT_CACHE`)
 * runs the printed command untouched. Returns `objects: { hit, miss }` so a
 * run can show the cache hits -- a cache that never hits passes every test.
 */
/**
 * Every local header `source` reaches through `#include "..."`, as one string of
 * names and contents in a fixed order. Paths resolve against the build
 * directory (`-I.`) and then the including file's own directory; a name that
 * resolves to nothing is a system header or a macro include and is skipped --
 * both are the same for every case, which is all the key needs.
 */
function includedHeaders(out, source) {
  const seen = new Map();
  const visit = (file) => {
    const text = readFileSync(join(out, file), "utf8");
    for (const [, name] of text.matchAll(/^\s*#\s*include\s+"([^"]+)"/gm)) {
      const here = file.includes("/") ? file.slice(0, file.lastIndexOf("/") + 1) : "";
      const found = [name, here + name].find((candidate) => existsSync(join(out, candidate)));
      if (found === undefined || seen.has(found)) continue;
      seen.set(found, readFileSync(join(out, found), "utf8"));
      visit(found);
    }
  };
  visit(source);
  return [...seen].sort(([a], [b]) => a.localeCompare(b)).map(([n, t]) => `${n}\0${t}`).join("\0");
}

export async function withCachedObjects(printed, out, tools) {
  const cache = tools.objectCache;
  if (!cache || process.env.NTS_CENSUS_NO_OBJECT_CACHE) return { args: printed, objects: undefined };
  // `program.ll` is the LLVM backend's program, compiled in `program.c`'s
  // place: a source like any `.c`, never a flag to hand every other compile.
  const isSource = (part) => part.endsWith(".c") || part.endsWith(".ll");
  const sources = printed.filter(isSource);
  const at = printed.indexOf("-o");
  const libraries = printed.filter((part) => /^-l/.test(part));
  const compileFlags = printed.filter(
    (part, index) =>
      !isSource(part) && !/^-l/.test(part) && !part.startsWith("-Wl,") &&
      index !== at && index !== at + 1,
  );
  mkdirSync(cache, { recursive: true });
  const objects = { hit: 0, miss: 0 };
  const linked = [];
  for (const source of sources) {
    if (source === "program.c" || source === "program.ll") {
      linked.push(source);
      continue;
    }
    const key = createHash("sha256")
      .update(compileFlags.join("\0"))
      .update("\0")
      .update(readFileSync(join(out, source)))
      .update("\0")
      .update(includedHeaders(out, source))
      .digest("hex")
      .slice(0, 32);
    const object = join(cache, `${key}.o`);
    if (existsSync(object)) {
      objects.hit += 1;
    } else {
      objects.miss += 1;
      // Written beside and renamed into place: eight workers can miss on the
      // same key at once, and a reader must never see half an object.
      const partial = join(out, `${source}.o`);
      await compileHost(tools, [...compileFlags, "-c", source, "-o", partial], out, 1024 * 1024);
      renameSync(partial, object);
    }
    linked.push(object);
  }
  const linkFlags = printed.filter((part) => part.startsWith("-Wl,"));
  return {
    args: [...compileFlags, ...linkFlags, ...linked, ...libraries, "-o", printed[at + 1]],
    objects,
  };
}

/**
 * Applied only to the EXECUTED program. Compiler emission uses resident
 * scopes through compileActive: compressed native pointers reserve 32 GiB.
 *
 * `sh -c 'ulimit -c 0; ulimit -v <cap>; exec "$0" "$@"'` -- the argv that runs
 * `command` with no core file and under an address-space cap, or with no cap
 * when `tools.memoryCapKb` is unset.
 *
 * **Why no core file.** A program this runs ends by `abort` whenever it
 * declines a case -- that is its answer, not a crash -- and each abort had
 * `systemd-coredump` capture, compress and store a core: about 13,000 in six
 * hours of checks on 2026-10-21, on every CPU, the measurement CPUs among
 * them. With the limit at 0 it still records the crash and stores nothing
 * (`coredumpctl` says `none`); the signal still reaches the verdict.
 *
 * **Why a cap at all.** `identifiers/start-unicode-16.0.0-escaped.js` is 65 KB of
 * source. Before the native switch it took **7.2 GB** resident and ten seconds: tsgo
 * JSON-encodes one API response that grows with the number of distinct
 * identifiers. Twelve workers reaching that directory together took the whole
 * machine into the kernel's OOM killer three runs in a row, each time at
 * ~4,800 rows, and the killer chose whatever it liked -- the run, this
 * session, a peer's VM. A cap turns that into one row that says so.
 *
 * **Why address space, and why 6 GB.** Linux enforces no RSS limit, and Go
 * reserves address space up front: at a 3 GB cap *every* case failed, the
 * trivial ones included. At 6 GB an ordinary case peaks under 100 MB resident
 * and the unicode case dies at 2.4 GB -- so the cap is loose for anything
 * ordinary, and a case that hits it is reported as `memory-cap`, never
 * dropped and never scored as a refusal.
 */
export function capped(tools, command, args) {
  const cap = tools.memoryCapKb;
  if (!cap) return ["-c", 'ulimit -c 0; exec "$0" "$@"', command, ...args];
  return ["-c", `ulimit -c 0; ulimit -v ${Number(cap)}; exec "$0" "$@"`, command, ...args];
}

/**
 * An `async` test's verdict, from what it printed -- INTERPRETING.md's `async`
 * flag: complete only on `Test262:AsyncTestComplete`, failed on a
 * `Test262:AsyncTestFailure:` line, and failed when neither comes, because a
 * test that never calls `$DONE` has not completed. Exiting 0 is not a pass.
 */
export function asyncVerdict(printed, objects) {
  const failure = /^Test262:AsyncTestFailure:(?:([A-Za-z_$][\w$]*): )?(.*)$/m.exec(printed);
  if (failure) return { bucket: "threw", thrown: failure[1] ?? "Test262Error", message: failure[0].slice(0, 240) };
  if (/^Test262:AsyncTestComplete$/m.test(printed)) return { bucket: "strict-pass", objects };
  return { bucket: "threw", thrown: "$DONE", message: "an async test that exited without calling $DONE" };
}

/**
 * The C backend's preparation: link what `emit-c` emitted with the exact `cc`
 * line it printed, through the object cache. `{ objects }` when it linked, an
 * outcome when it did not.
 */
async function linkC(stdout, out, tools) {
  const { cc } = tools;
  const printed = linkCommand(stdout);
  if (!printed) return { bucket: "infrastructure-error", why: "no link command in the emit output" };
  let args = printed;
  let objects;
  try {
    const bundled = printed.includes("-luv") ? bundledDependencies(tools.nts, ["uv"], [cc],tools.phaseCosts?.spawn.bind(tools.phaseCosts)) : null;
    const inputs = bundled
      ? [...bundled.include_flags, ...printed.filter(part => part !== "-luv")]
      : printed;
    ({ args, objects } = await withCachedObjects(inputs, out, tools));
    if (bundled) args.push(...bundled.link_flags);
    await compileHost(tools, args, out, 64 * 1024 * 1024);
  } catch (error) {
    if (error instanceof CommandNotMeasuredError || error instanceof ToolingInstrumentError) throw error;
    if (error?.timeout) return censusCpuTimeout("host link", error.timeout);
    const said = `${error?.stdout ?? ""}${error?.stderr ?? ""}`;
    // **The toolchain crashing is not the program's fault**, and the third
    // unexplained `link` row in as many censuses is what named it:
    //
    //     quickjs/dtoa.c:1353:8: internal compiler error: Segmentation fault
    //
    // `cc` segfaulted on a *runtime* source the program does not contain, under
    // a census sharing the machine with a gate. The file passes on its own, and
    // so did the two before it -- which is all anyone could say until the
    // message was kept. `infrastructure-error` is the bucket the runner already
    // has for "this run could not measure anything", and it belongs here rather
    // than in `unsupported`, where it reads as a refusal the compiler made.
    if (error.error || error.signal || (error.status >= 128 && error.status <= 255) ||
        /internal compiler error|Segmentation fault|Killed|out of memory/i.test(said)) {
      return { bucket: "infrastructure-error", why: "the toolchain did not survive the link" };
    }
    // The first line the toolchain said, so the next one is diagnosable from the
    // rows rather than from a re-run that may not reproduce it. Paths are
    // stripped: they name a per-process scratch directory, which would make
    // every row unique and unrankable.
    const line = said
      .split("\n")
      .find((text) => /error|undefined reference|cannot find/i.test(text));
    return {
      bucket: "unsupported",
      why: "link",
      buildDiagnostic: line ?? said.split("\n").map(line => line.trim()).find(Boolean) ?? `linker exited ${error.status ?? error.code ?? "without a status"}`,
      first: line?.replace(/\/\S*\//g, "").trim().slice(0, 160),
    };
  }
  return { objects };
}

/**
 * How each backend turns a materialised program into one run. test262 runs on
 * every backend (the user, 2026-10-14), and what makes a verdict is the same
 * for all of them -- which diagnostics are a refusal, what the run printed,
 * which throw escaped -- so only three things differ: the command that emits,
 * what readies its output to run, and the command that runs it. A backend
 * whose run adapter is not written yet fails the self-checks by name rather
 * than reporting verdicts it cannot reach.
 *
 * Every backend is told the case is a program (`--main`): its roots are the
 * module's evaluation, and what that reaches is what compiles. Without it an
 * emit is a library's, every export a root, so a harness function the case
 * never calls was compiled -- and could refuse -- on the JVM, which
 * then measured a different program from C's: 48 of 50 sampled cases emitted
 * other bytes on each (2026-10-16).
 */
export const BACKENDS = {
  c: {
    emit: (tsconfig, out) => ["emit-c", tsconfig, "--out", out, "--main"],
    prepare: linkC,
    run: (out) => [join(out, "program"), []],
  },
  // `emit-llvm --out --main` writes C's files with `program.ll` in
  // `program.c`'s place and prints the link line naming it, so the link is
  // C's, through the same object cache -- with clang, the compiler that reads
  // LLVM IR. `NTS_LLVM_CC` names another.
  llvm: {
    emit: (tsconfig, out) => ["emit-llvm", tsconfig, "--out", out, "--main"],
    prepare: (stdout, out, tools) => linkC(stdout, out, { ...tools, cc: process.env.NTS_LLVM_CC ?? "clang" }),
    run: (out) => [join(out, "program"), []],
  },
  // `emit-jvm` writes `nts/gen/*.class` and `nts-runtime.jar`, nothing to
  // link; `nts.rt.NtsMain` runs `Program.module$init()`, drains the loop and
  // exits with C's statuses (the JVM lane, measured on openjdk 21). How a run
  // starts is `tooling/jvm/launch.ts`'s: the flags (a fixed `-Xmx`, never
  // `ulimit -v`, which the JVM's reservations exceed at start-up; a deep
  // stack for test262's recursions; C1 only and the serial collector, so a
  // start is cheap) and an AppCDS archive of the runtime jar, made once per
  // jar and shared by every case.
  jvm: {
    emit: (tsconfig, out) => ["emit-jvm", tsconfig, "--out", out, "--main"],
    prepare: () => ({ objects: undefined }),
    run: (out,tools:{phaseCosts?:CensusPhaseCosts}) => jvmRun(out,tools.phaseCosts?(command,args,options)=>tools.phaseCosts!.exec(command,args,{...options,encoding:'utf8'}):undefined),
    capsItself: true,
  },
};

/**
 * Compile, link and run one program body. Never reads an exit status alone.
 *
 * **The program is compiled from its own content-addressed root**
 * (`caseRoot`): read-only, named by a hash of exactly what it holds, and
 * shared by every worker, backend and compiler build that compiles the same
 * case. The outputs stay in `dir`, outside the root. `tools.fresh` uses
 * mutable worker scratch instead, for checking materialization independently
 * of the immutable case-root store. Native capture runs anew in both modes.
 */
export async function attempt(...args:Parameters<typeof attemptWithCosts>) {
  const [dir,body,tools,origin]=args;
  const costs=tools.phaseCosts??censusPhaseCosts(origin??dir,tools.backend??'c');
  try{
    const outcome=await attemptWithCosts(dir,body,{...tools,phaseCosts:costs},origin);
    return costs?{...outcome,phase_costs:costs.finish()}:outcome;
  }finally{costs?.finish();}
}

async function attemptWithCosts(dir, body, tools, origin?) {
  const { nts } = tools;
  const materialize=()=>tools.fresh
    ? (materialise(dir, body, origin, tools.language), dir)
    : caseRoot((root) => {
        workspace(root, tools.language);
        materialise(root, body, origin, tools.language);
      }).root;
  const project=tools.phaseCosts?tools.phaseCosts.measure('materialization',materialize):materialize();
  const out = join(dir, "out");

  const backendName = tools.backend ?? "c";
  if (!Object.hasOwn(BACKENDS, backendName)) return { bucket: "infrastructure-error", why: `no backend \`${backendName}\`` };
  const kind = backendName as keyof typeof BACKENDS;
  const backend = BACKENDS[kind];
  // The supervisor keeps both streams on success. Emit can report refusals
  // on stderr and still exit zero.
  const emit = await compileActive(tools, nts, backend.emit(join(project, "tsconfig.json"), out), {
    eachProcessCpuSeconds: COMPILE_CPU_BOUND_SECONDS,
    ...(tools.deferLiveness ? { reportLiveness: false as const } : {}),
    maxBuffer: 64 * 1024 * 1024,
    env: {...environment(),...tools.phaseCosts?.compilerEnvironment()},
  });
  // The remaining worker work interprets diagnostics and program output.
  // Nested host compilation and execution suspend this phase's own counters.
  tools.phaseCosts?.span('comparison');
  if (emit.memoryKilled) return { bucket: "memory-cap", why: "emit resident scope", residentWorkerBytes: emit.residentLimitBytes, residentRunBytes: emit.residentRunBytes };
  const stdout = emit.stdout ?? "";
  const diagnostics = `${stdout}${emit.stderr ?? ""}`;
  if (emit.timeout) return censusCpuTimeout("emit", emit.timeout);
  if (emit.error) return { bucket: "infrastructure-error", why: `compiler launch: ${emit.error.message}` };
  if (emit.status !== 0) {
    if (compilerExternalStop(emit.status, emit.signal)) return { bucket: "infrastructure-error", why: `compiler ${compilerStop(diagnostics, emit.status, emit.signal)}` };
    // Only the resident controller above can attribute an OOM to its limit.
    // A native panic/abort belongs to the compiler, never an unsupported case,
    // and its record is the stop itself, not a refusal printed before it.
    if (compilerStopped(emit.status, emit.signal)) {
      return { bucket: "crash", why: "emit", first: emit.signal ?? `exit ${emit.status}`,
        buildDiagnostic: compilerStop(diagnostics, emit.status, emit.signal), stopped: stoppedWith(diagnostics) };
    }
    const type_error = FIRST_TYPE_ERROR.exec(diagnostics);
    if (type_error) {
      return {
        bucket: "unsupported",
        why: "typescript",
        // The code separately from the message: a code is stable across
        // TypeScript versions and a message is not, so a row keyed on the text
        // alone silently splits in two the day a wording changes.
        code: type_error[1],
        first: type_error[2].replace(/'[^']*'/g, "'X'").trim(),
        diagnostics: parseDiagnostics(diagnostics),
      };
    }
    // **Invalid HIR is a compiler defect, not a decline.** The verifier caught
    // a program the lowering built wrong and refused to emit it; nothing about
    // the test is unsupported. `invalid HIR: ReturnType { func: "myfunc3", ... }`
    // was the first, on `statements/return/S12.9_A5.js`. Names and ids are
    // redacted so one defect ranks as one row.
    const invalid = /^invalid HIR: (.*)$/m.exec(diagnostics);
    if (invalid) {
      return {
        bucket: "invalid-hir",
        validatorError: invalid[1].trim(),
        first: invalid[1].replace(/"[^"]*"/g, '"X"').replace(/\b(\w*Id)\(\d+\)/g, "$1(N)").trim().slice(0, 200),
      };
    }
    // **A backend decline exits 1 and still says why.** "this program's
    // top-level code was declined by the C backend" follows NTS lines naming the
    // cause; the first census of the whole of `test/language` scored 12 of them
    // as "exited non-zero with no diagnostic" because only the exit-0 branch
    // below read NTS lines. A refusal, then, with its diagnostics.
    if (/NTS\d{4}/.test(diagnostics)) return refusal(diagnostics);
    // **And one with no NTS code still said something.** The Wasm lane's first
    // parity run filed 192 cases as "no diagnostic" that were all one invalid
    // module, which emit-wasm's own first line ("invalid generated wasm: ...")
    // named at once. Kept normalised as an invalid-HIR line is, so one defect
    // is one cause however many cases reach it.
    const said = diagnostics.split("\n").map((line) => line.trim()).find((line) => line !== "");
    return {
      bucket: "unsupported",
      why: "emit",
      buildDiagnostic: said ?? `emitter exited ${emit.status}`,
      first: said?.replace(/"[^"]*"/g, '"X"').replace(/\b(\w*Id)\(\d+\)/g, "$1(N)").replace(/\d+/g, "N").slice(0, 200),
    };
  }
  // `emit-c` exits 0 while refusing, so the diagnostics decide, never the
  // status -- and *both* streams are the diagnostics.
  if (/NTS\d{4}/.test(diagnostics)) return refusal(diagnostics);

  const prepare = async () => backend.prepare(stdout, out, tools);
  const prepared = await (tools.phaseCosts ? tools.phaseCosts.measureAsync("host_compile_link", prepare) : prepare());
  if ("bucket" in prepared) return prepared;
  const { objects } = prepared;

  const launch = () => backend.run(out, tools);
  const [program, programArgs] = tools.phaseCosts ? tools.phaseCosts.measure("host_compile_link", launch) : launch();
  const runTools = "capsItself" in backend ? { ...tools, memoryCapKb: 0 } : tools;
  const execute = () => runCaseCommand(tools, "sh", capped(runTools, program, programArgs), {
    cwd: process.cwd(), env: environment(), eachProcessCpuSeconds: CENSUS_EXECUTION_CPU_SECONDS,
    maxBuffer: 16 * 1024 * 1024,
  });
  const result = await (tools.phaseCosts ? tools.phaseCosts.measureAsync("execution", execute) : execute());
  if (result.timeout) return censusCpuTimeout("execution", result.timeout);
  if (result.error || result.signal === "SIGTERM") {
    return { bucket: "infrastructure-error", why: `execution stopped: ${result.error?.message ?? result.signal}` };
  }
  if (result.status === 0) {
    if (!flagsOf(body).includes("async")) return { bucket: "strict-pass", objects };
    const verdict = asyncVerdict(result.stdout, objects);
    return verdict.bucket === "threw"
      ? { ...verdict, runtimeFailure: { exit: 0, signal: null, output: result.stdout.trimEnd() } }
      : verdict;
  }
  const thrown = UNCAUGHT.exec(String(result.stderr ?? ""));
  if (thrown) {
    // The line as well as the class: a wrong answer recorded as only
    // `Test262Error` cannot tell one wrong value from another, so a case that
    // changes *how* it is wrong would look unchanged.
    const said = String(result.stderr ?? "").split("\n").find((text) => UNCAUGHT.test(text));
    // The stand-in's own "I cannot judge this" (harness-throws.ts): a limit
    // of ours, recorded as the harness refusing, never as the test failing.
    if (thrown[1] === "StandInCannotJudge") return { bucket: "unsupported", why: "harness", first: said?.trim().slice(0, 200) };
    return { bucket: "threw", thrown: thrown[1], message: said?.trim().slice(0, 240),
      runtimeFailure: { exit: result.status ?? null, signal: result.signal ?? null, output: String(result.stderr ?? "").trimEnd() } };
  }
  // The program's last word, kept: a runtime refusal prints
  // `nts: refused: index 1 is outside [0, 1)` and aborts, and a row that says
  // only SIGABRT sends the next reader to reproduce what was already said.
  // A host exception no runtime refusal raised -- the JVM's
  // `Exception in thread "main" java.lang.ClassCastException` -- is a
  // defect of the program's translation, named by its class, never a
  // TypeScript throw (both exit 1; stderr tells them apart).
  const host = /^Exception in thread "[^"]*" ([\w.$]+)/m.exec(String(result.stderr ?? ""));
  if (host) return { bucket: "crash", why: "host exception", first: host[1],
    runtimeFailure: { exit: result.status ?? null, signal: result.signal ?? null, output: String(result.stderr ?? "").trimEnd() } };
  if (nativeDecline(String(result.stderr ?? ""))) {
    const oracle = tools.oracleOutput !== undefined
      ? { ok: true as const, output: tools.oracleOutput }
      : await outputOracle(project, dir, body, tools, (command, args) => capped(tools, command, args));
    if (!oracle.ok) return { bucket: "infrastructure-error", why: oracle.why };
    const printed = { stdout: String(result.stdout ?? ""), stderr: beforeTerminalDiagnostic(String(result.stderr ?? ""), "decline") };
    if (!outputPrefixes(printed, oracle.output)) return {
      bucket: "wrong-output", printed, nodeOutput: oracle.output,
      runtimeFailure: { exit: result.status ?? null, signal: result.signal ?? null, output: String(result.stderr ?? "").trimEnd() },
    };
  }
  const said = String(result.stderr ?? "").split("\n").find((text) => text.startsWith("nts: "));
  return {
    bucket: "crash",
    why: result.signal ?? `exit ${result.status}`,
    runtimeFailure: { exit: result.status ?? null, signal: result.signal ?? null, output: String(result.stderr ?? "").trimEnd() },
    first: said?.trim().replace(/\d+/g, "N").slice(0, 200),
  };
}

// --- self-checks, before the run ------------------------------------------
//
// Both run through `attempt`, the same path a real test takes. A control that
// takes a different path proves nothing about the one that matters.

function selfCheckFailed(arm: string, row: {bucket: string; why?: string; timeoutDiagnostic?: string}, detail: string): never {
  const reason = `self-check ${arm}: ${detail}`;
  if (row.bucket === "infrastructure-error" || row.bucket === "memory-cap") {
    throw new ToolingInstrumentError("tooling-setup", `${reason}${row.why ? ` (${row.why})` : ""}`);
  }
  throw new SelfCheckFailure(`self-check ${arm}`, [detail, row.timeoutDiagnostic].filter(Boolean).join("\n"));
}

export async function selfChecks(scratch, tools) {
  const costs=censusPhaseCosts('self-checks',tools.backend??'c');
  tools={...tools,phaseCosts:costs};
  try{
  const dir = workspace(join(scratch, "checks"));
  const control = await attempt(dir, `assert.sameValue(1 + 1, 2, "control");\n`, tools);
  if (control.bucket !== "strict-pass") {
    selfCheckFailed("control", control,
      `the control program does not pass (${control.bucket}${control.why ? `: ${control.why}` : ""}). ` +
        "The materialiser or the toolchain is wrong, not the corpus.",
    );
  }
  // **The arm that matters.** A runner that reports everything as passing is
  // the failure this whole effort exists to avoid, and it looks exactly like
  // success. A deliberately failing assertion must come back `threw
  // Test262Error` — not merely non-passing, because a crash would satisfy that.
  const sabotage = await attempt(dir, `assert.sameValue(1 + 1, 3, "sabotage");\n`, tools);
  if (sabotage.bucket !== "threw" || sabotage.thrown !== "Test262Error") {
    selfCheckFailed("assertion sabotage", sabotage,
      `a deliberately failing assertion reported ${sabotage.bucket}` +
        `${sabotage.thrown ? ` (${sabotage.thrown})` : ""}, not a thrown Test262Error. ` +
        "The verdict does not depend on what the program did.",
    );
  }
  // **The third arm, and the one this runner shipped without.**
  //
  // A program that is *refused* and would otherwise complete. Both arms above
  // are clean programs, so neither can tell whether a refusal is noticed -- and
  // it was not: refusals go to stderr, the runner read stdout, and every refused
  // program was linked and run anyway. One that completed came back
  // `strict-pass`.
  //
  // The regex must be **reached**, not merely written. `const pattern = /x/;`
  // with no reader is a dead binding and lowers clean, which is the same trap
  // the sabotage arm hit once with an unused `any`: the arm tested the compiler
  // on a program the compiler had deleted.
  //
  // Required to be exactly `unsupported` from *lowering*, not merely "not a
  // pass". A crash or a throw would satisfy the weaker test while still
  // meaning the refusal went unread -- and so would the checker: this arm was
  // written in TypeScript (`text: string`), and when the test became
  // `main.js` it went on passing as a *syntax error*, testing nothing.
  const refused = await attempt(dir, 'var matched = /^[a-z]+$/.test("abc");\nassert.sameValue(matched, true, "refusal arm");\n', tools);
  if (refused.bucket !== "unsupported" || refused.why !== "lowering") {
    selfCheckFailed("refusal arm", refused,
      `a program containing a refused construct reported ${refused.bucket}` +
        `${refused.why ? ` (${refused.why})` : ""}, not unsupported. ` +
        "A compiler refusal is being counted as a verdict about the language.",
    );
  }
  // **The async protocol's three answers**, through the same path: an `async`
  // test passes on `$DONE()`, fails on `$DONE(error)`, and fails when it never
  // calls it -- exiting 0 is not a pass. `async`/`await` rather than `.then`,
  // which this compiler refuses on a promise.
  const ASYNC = "/*---\nflags: [async]\n---*/\n";
  const done = await attempt(dir, `${ASYNC}async function f() { await 0; $DONE(); }\nf();\n`, tools);
  if (done.bucket !== "strict-pass") selfCheckFailed("async completion", done, `expected a pass, observed ${done.bucket}`);
  const failed = await attempt(dir, `${ASYNC}async function f() { await 0; $DONE(new Test262Error("async arm")); }\nf();\n`, tools);
  if (failed.thrown !== "Test262Error") selfCheckFailed("async error", failed, `expected Test262Error, observed ${failed.thrown ?? failed.bucket}`);
  const silent = await attempt(dir, `${ASYNC}async function f() { await 0; }\nf();\n`, tools);
  if (silent.thrown !== "$DONE") selfCheckFailed("async missing callback", silent, `expected missing $DONE, observed ${silent.thrown ?? silent.bucket}`);
  return {
    control: control.bucket,
    sabotage: `${sabotage.bucket} ${sabotage.thrown}`,
    refused: `${refused.bucket}/${refused.why}`,
    async: `${done.bucket}, ${failed.bucket} ${failed.thrown}, ${silent.bucket} ${silent.thrown}`,
  };
  }finally{if(costs)recordCensusPhaseFrame(costs.finish());}
}

/**
 * A refusal, from the diagnostics: which one, and whose.
 *
 * **Whose is the code's family, never the exit status.** `emit-c` refuses and
 * exits 0; a C decline exits 1; `emit-wasm` exits 1 on *any* refusal,
 * lowering's included. Reading the status made every Wasm lowering refusal a
 * backend one, and the `refused` self-check failed on Wasm for that alone.
 * NTS1xxx is lowering; NTS2xxx and NTS5xxx are a backend.
 */
function refusal(diagnostics) {
  // **Which refusal, not merely that there was one.** A run that records
  // only the bucket can say 413 files are blocked in lowering and nothing
  // about what to fix; the census records its first diagnostic for exactly
  // this reason and the runner did not, so the two instruments answered
  // different halves of one question.
  //
  // The first, because the compiler reports one blocker at a time -- so this
  // ranks reach rather than causes, the same caveat the census carries.
  // Identifiers are redacted to `X` so that a hundred files naming a hundred
  // different names rank as one shape.
  const first = FIRST_REFUSAL.exec(diagnostics);
  return {
    bucket: "unsupported",
    why: /^NTS1/.test(FIRST_CODE.exec(diagnostics)?.[0] ?? "") ? "lowering" : "backend",
    diagnostics: parseDiagnostics(diagnostics),
    first: first ? first[1].replace(/`[^`]*`/g, "`X`").trim() : undefined,
    // **The redaction that makes a row rankable destroys the work list.**
    // The largest actionable row is 147 files of ``\`X\`, a builtin this
    // compiler does not provide``, and *which* builtin is the entire content
    // of that row: `Proxy` and `String.raw` rank as one line and are two
    // different days of work. Ranking wants the shape and acting wants the
    // names, so both are recorded rather than one derived from the other.
    //
    // The names as the compiler quoted them, in order, deduplicated -- a file
    // naming the same builtin twice is one entry, so a tally over this field
    // counts files rather than mentions.
    named: first
      ? [...new Set(first[1].match(/`[^`]*`/g) ?? [])].map((quoted) => quoted.slice(1, -1))
      : undefined,
  };
}
