import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isCommandExit, runAsCommand } from "../differential/command-entry/main.ts";
import { oracleEntryInputs, withPreparedOracle } from "../gate/canonical-environment.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { processPhases } from "../gate/phase-sequence.ts";
import { CORPORA, filesUnder, population, prepareProject, prioritized, sharedInputs, type Corpus, type Subject } from "./emission-inputs.ts";
import { answer, BACKEND_NAMES, command, emit, nativeSource, nodeAnswer, stripped, workload, type Arm, type Backend, type Context, type Emitted } from "./emission-observe.ts";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));
const SELF = fileURLToPath(import.meta.url);
const CACHE = join(homedir(), ".cache/nts-emitted-diff");
export const EMISSION_KEY = "emission-compare";

type Status = "equal" | "changed" | "regressed" | "unmeasured";
type Row = { status: Status; detail: string; path?: string };
export type Settings = Context & { before: Arm; after: Arm; cache: string; shared: string };

const digest = (data: Buffer | string) => createHash("sha256").update(data).digest("hex");

const generatedName = (name: string) => name.replace(/\d+/g, "#");
const IDENT = /"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[A-Za-z_][A-Za-z0-9_]*/g;
const DEFINITION = /^[A-Za-z_][^;=]*?\b([A-Za-z_][A-Za-z0-9_]*)\(.*\) \{$/;
const HELPER = /\bnts_[A-Za-z0-9_]+(?=\()/g;

/** Keep each identifier distinct inside its body, and keep string literals. */
function alphaRename(text: string): string {
  const order = new Map<string, number>();
  return text.replace(IDENT, id => {
    if (!/^[A-Za-z_]/.test(id) || !/\d/.test(id)) return id;
    if (!order.has(id)) order.set(id, order.size);
    return `${generatedName(id)}@${order.get(id)}`;
  });
}

function readC(program: string, header: string) {
  const declarations = [header], bodies: string[] = [], published: string[] = [];
  const lines = program.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]!, definition = DEFINITION.exec(line);
    const end = definition ? lines.indexOf("}", i + 1) : -1;
    if (end < 0) {
      declarations.push(line);
      continue;
    }
    bodies.push(alphaRename(lines.slice(i, end + 1).join("\n")));
    const name = definition![1]!;
    if (!line.startsWith("static ") && !name.startsWith("__nts_")) published.push(generatedName(name));
    i = end;
  }
  return { declarations: alphaRename(declarations.join("\n")), bodies: bodies.sort(), published };
}

function removed(before: readonly string[], after: readonly string[]): string[] {
  const counts = new Map<string, number>();
  for (const value of after) counts.set(value, (counts.get(value) ?? 0) + 1);
  return before.filter(value => {
    const count = counts.get(value) ?? 0;
    counts.set(value, count - 1);
    return count <= 0;
  });
}

export function classifyC(before: string, after: string, beforeHeader: string, afterHeader: string) {
  const a = readC(before, beforeHeader), b = readC(after, afterHeader);
  const changes = [];
  if (a.declarations !== b.declarations) changes.push("layout");
  if (removed(a.bodies, b.bodies).length || removed(b.bodies, a.bodies).length) changes.push("bodies");
  const calls = (text: string) => [...text.matchAll(HELPER)].map(match => match[0]);
  const x = calls(before), y = calls(after), helperChanges = new Set([...removed(x, y), ...removed(y, x)]);
  const helpers = [...helperChanges].slice(0, 6)
    .map(name => `${name} ${x.filter(call => call === name).length}->${y.filter(call => call === name).length}`);
  const lost = removed(a.published, b.published);
  return { changes: changes.length ? [...changes, ...helpers] : ["renumbering only"], lost };
}

function refusals(emission: Emitted) {
  return emission.diagnostics.split("\n").filter(line => /\b(?:NTS\d{4}|TS\d{4,5})\b/.test(line)).sort();
}

function artifacts(before: Emitted, after: Emitted, kind: "files" | "support") {
  if (before === after) return [];
  return [...new Set([...before[kind], ...after[kind]])].filter(file =>
    !before[kind].includes(file) || !after[kind].includes(file) ||
    !readFileSync(join(before.out, file)).equals(readFileSync(join(after.out, file))));
}

function summarize(backend: Backend, before: Emitted, after: Emitted, files: string[]) {
  const diagnosticA = refusals(before), diagnosticB = refusals(after);
  const gained = removed(diagnosticB, diagnosticA), cleared = removed(diagnosticA, diagnosticB);
  const changes = [];
  let lost: string[] = [];
  if (gained.length) changes.push(`refusal gained (${gained[0]!.trim()})`);
  if (cleared.length) changes.push(`refusal lost (${cleared[0]!.trim()})`);
  if (files.length && backend === "c") {
    const read = (arm: Emitted, file: string) => arm.files.includes(file) ? readFileSync(join(arm.out, file), "utf8") : "";
    const result = classifyC(read(before, "program.c"), read(after, "program.c"), read(before, "program.h"), read(after, "program.h"));
    changes.push(...result.changes);
    lost = result.lost;
  } else if (files.length) {
    changes.push(`bodies (${files.slice(0, 3).join(", ")})`);
  }
  return { changes, lost };
}

async function observe(settings: Settings, subject: Subject, backend: Backend, project: ReturnType<typeof prepareProject>,
  entry: string | undefined, path: string, oracle: () => ReturnType<typeof nodeAnswer>): Promise<Row> {
  const before = await emit(settings, subject, project, backend, settings.before, join(path, "before"), entry);
  const sameCompiler = settings.before.identity === settings.after.identity;
  const after = sameCompiler ? before : await emit(settings, subject, project, backend, settings.after, join(path, "after"), entry);
  if (before.status === "unmeasured" || after.status === "unmeasured") {
    return { status: "unmeasured", detail: `before ${before.detail}; after ${after.detail}`, path };
  }
  const different = artifacts(before, after, "files");
  const { changes, lost } = summarize(backend, before, after, different);
  if (before.status === "emitted" && after.status !== "emitted") {
    return { status: "regressed", detail: `${after.status}: ${after.detail}${changes.length ? ", " + changes.join(", ") : ""}`, path };
  }
  if (lost.length && after.status === "emitted") {
    return { status: "regressed", detail: `lost function ${lost.slice(0, 6).join(", ")}`, path };
  }
  if (before.status === "crash" || after.status === "crash") {
    return { status: "unmeasured", detail: `compiler crash: before ${before.detail}; after ${after.detail}`, path };
  }
  if (before.status === "refused" && after.status === "refused" && changes.length) {
    return { status: "changed", detail: changes.join(", "), path };
  }
  if (!changes.length && before.status === after.status) {
    const support = after.status === "emitted" ? artifacts(before, after, "support") : [];
    if (!support.length) return { status: "equal", detail: "identical" };
    changes.push(`native support changed (${support.slice(0, 3).join(", ")})`);
    // Library and addon emission may have no standalone link recipe. Their
    // check or runtime suite builds the callable code and exercises it.
    if (before.executable && after.executable) {
      const a = await stripped(settings, backend, settings.before, before, before.executable);
      const b = await stripped(settings, backend, settings.after, after, after.executable);
      if (!Buffer.isBuffer(a) || !Buffer.isBuffer(b)) return {
        status: Buffer.isBuffer(a) && !Buffer.isBuffer(b) && b.kind === "wrong" ? "regressed" : "unmeasured",
        detail: `stripped executable: ${Buffer.isBuffer(a) ? "before linked" : a.detail}; ${Buffer.isBuffer(b) ? "after linked" : b.detail}`, path,
      };
      if (a.equals(b)) return { status: "equal", detail: "identical stripped executables" };
      changes.push("stripped executable changed");
    }
  }
  const next = await answer(settings, subject, project, backend, settings.after, after, oracle);
  const note = changes.join(", ") || "emission status changed";
  if (next.kind === "unmeasured") return { status: "unmeasured", detail: `${note}; ${next.detail}`, path };
  const axis = project.mode === "axis" && backend === "c" && subject.name.startsWith("runtime/node/");
  const partial = next.coverage && next.coverage.compared < next.coverage.expected;
  if (next.kind === "agrees" && !axis && !partial) return { status: "changed", detail: `${note}; ${next.detail}`, path };
  const previous = await answer(settings, subject, project, backend, settings.before, before, oracle);
  if (previous.kind === "unmeasured") return { status: "unmeasured", detail: `${note}; before: ${previous.detail}`, path };
  const lostTests = axis && previous.kind === "agrees" && next.kind === "agrees"
    ? removed(JSON.parse(previous.observation!), JSON.parse(next.observation!)) : [];
  if (lostTests.length) return { status: "regressed", detail: `lost Node test ${lostTests[0]}`, path };
  if (next.coverage && previous.coverage && (next.coverage.compared < previous.coverage.compared ||
      next.coverage.unavailable > previous.coverage.unavailable || next.coverage.declined > previous.coverage.declined)) {
    return { status: "regressed", detail: `${note}; lost compiled cases (${previous.coverage.compared} to ${next.coverage.compared} compared)`, path };
  }
  if (axis && next.kind === "agrees" && next.observation === "[]") {
    return { status: "unmeasured", detail: "compiled Node tests produced no real passes", path };
  }
  if (next.kind === "agrees") return { status: "changed", detail: note, path };
  if (previous.kind === "wrong" && previous.observation !== undefined && previous.observation === next.observation) {
    return { status: "changed", detail: `${note}; same existing failure: ${next.detail}`, path };
  }
  return { status: "regressed", detail: `${note}; ${next.detail}`, path };
}

function compiler(bin: string, ctx: Context): Promise<Arm> {
  return command(ctx, bin, ["version"]).then(result => {
    if (result.status !== 0 || result.error) throw Error(`cannot identify ${bin}: ${result.error?.message ?? result.stderr}`);
    const bytes = digest(readFileSync(bin));
    const source = /^source digest (\S+)$/m.exec(result.stdout)?.[1];
    return { bin, identity: digest(JSON.stringify([source, bytes])) };
  });
}

/** Include the source of local relative imports, including benchmark rows
 * which import the workload of a neighboring row. Shared roots are hashed once. */
function sourceDigest(root: string, starts: readonly string[], shared: string): string {
  const hash = createHash("sha256").update(shared);
  const files = new Set(starts);
  for (const path of files) {
    const data = readFileSync(path);
    hash.update(JSON.stringify([relative(root, path), digest(data)]));
    if (!/\.[cm]?[jt]sx?$/.test(path)) continue;
    for (const match of data.toString("utf8").matchAll(/["'](\.\.?\/[^"'\r\n]+)["']/g)) {
      const base = resolve(dirname(path), match[1]!);
      const resolved = [base, base.replace(/\.js$/, ".ts"), base + ".ts", join(base, "index.ts")].find(candidate =>
        candidate.startsWith(root) && statSync(candidate, { throwIfNoEntry: false })?.isFile());
      if (resolved) files.add(resolved);
    }
  }
  return hash.digest("hex");
}

function retain(path: string, status: Status) {
  if (status === "equal") {
    rmSync(path, { recursive: true, force: true });
    return;
  }
  const before = join(path, "before"), after = join(path, "after");
  for (const side of [before, after]) {
    if (!existsSync(side)) continue;
    for (const file of filesUnder(side)) {
      const name = relative(side, file);
      if (!nativeSource(name) && !/^(?:program\.ll|nts-runtime\.jar|stripped|(?:emit|node|answer)\.(?:stdout|stderr))$/.test(name) &&
          !/\.(?:class|log)$/.test(name)) rmSync(file);
    }
  }
  if (!existsSync(before) || !existsSync(after)) return;
  for (const file of filesUnder(before)) {
    const twin = join(after, relative(before, file));
    if (existsSync(twin) && readFileSync(file).equals(readFileSync(twin))) {
      rmSync(file);
      rmSync(twin);
    }
  }
}

async function compareSubject(settings: Settings, subject: Subject, publish: (backend: Backend, row: Row, reused: boolean) => void) {
  const key = sourceDigest(settings.root, subject.files, settings.shared + subject.name);
  const cache = join(settings.cache, key);
  mkdirSync(cache, { recursive: true });
  const pending = BACKEND_NAMES.filter(backend => {
    const receipt = join(cache, backend + ".json");
    if (!existsSync(receipt)) return true;
    publish(backend, JSON.parse(readFileSync(receipt, "utf8")), true);
    return false;
  });
  if (!pending.length) return;
  const work = mkdtempSync(join(cache, "run-"));
  const project = prepareProject(settings.root, subject, join(work, "input"));
  let entry: string | undefined;
  try { entry = await workload(settings, project, settings.after); }
  catch (error) {
    if (isCommandExit(error)) throw error;
    for (const backend of pending) publish(backend, { status: "unmeasured", detail: String(error), path: work }, false);
    return;
  }
  let node: ReturnType<typeof nodeAnswer> | undefined;
  for (const backend of pending) {
    const path = join(work, backend);
    let row: Row;
    try {
      row = await observe(settings, subject, backend, project, entry, path,
        () => node ??= nodeAnswer(subject, project, join(work, "node")));
    } catch (error) {
      if (isCommandExit(error)) throw error;
      row = { status: "unmeasured", detail: String(error), path };
    }
    retain(path, row.status);
    if (row.status !== "unmeasured") {
      const receipt = join(path, "..", backend + ".json");
      writeFileSync(receipt, JSON.stringify(row));
      renameSync(receipt, join(cache, backend + ".json"));
    }
    publish(backend, row, false);
  }
  // An equal run leaves only its receipts. Differing arms share the input.
  if (!pending.some(backend => existsSync(join(work, backend)))) rmSync(work, { recursive: true, force: true });
}

export async function compareGroups(settings: Settings, subjects: Subject[], first: boolean, log = console.log): Promise<number> {
  const totals = { equal: 0, changed: 0, regressed: 0, unmeasured: 0 };
  const clock = hostObservations(settings.env);
  let size = 18, group = 0, reused = 0;
  for (let at = 0; at < subjects.length;) {
    const batch = subjects.slice(at, at + size), started = clock.now();
    const counts = { equal: 0, changed: 0, regressed: 0, unmeasured: 0 };
    let next = 0;
    await Promise.all(Array.from({ length: Math.min(6, batch.length) }, async () => {
      while (next < batch.length) {
        const subject = batch[next++]!;
        const publish = (backend: Backend, row: Row, cached: boolean) => {
          counts[row.status]++;
          totals[row.status]++;
          reused += Number(cached);
          if (row.status !== "equal") log(`${row.status.toUpperCase()} ${subject.name} [${backend}] ${row.detail}` +
            (row.path ? ` | before ${join(row.path, "before")} | after ${join(row.path, "after")}` : "") + (cached ? " (kept)" : ""));
        };
        try { await compareSubject(settings, subject, publish); }
        catch (error) {
          if (isCommandExit(error)) throw error;
          for (const backend of BACKEND_NAMES) publish(backend, { status: "unmeasured", detail: String(error) }, false);
        }
      }
    }));
    const elapsed = (clock.now() - started) / 1000;
    log(`group ${++group} (${batch.length} programs, ${Math.round(elapsed)}s): ${counts.equal} equal, ${counts.changed} changed, ${counts.regressed} regressed, ${counts.unmeasured} unmeasured`);
    if (first && counts.regressed) break;
    at += batch.length;
    // Leave room for unusually expensive programs without changing a verdict.
    const suggested = Math.round(size * 45 / Math.max(elapsed, 1));
    size = Math.max(6, Math.min(36, suggested));
  }
  const completed = Object.values(totals).reduce((a, b) => a + b, 0);
  log(`${completed} of ${subjects.length * BACKEND_NAMES.length} comparisons: ${totals.equal} equal, ${totals.changed} changed, ${totals.regressed} regressed, ${totals.unmeasured} unmeasured, ${reused} kept`);
  return totals.regressed ? 1 : totals.unmeasured || !completed ? 2 : 0;
}

function parse(args: string[]) {
  const [before, after, ...rest] = args;
  if (!before || !after) throw Error("usage: emitted-diff.ts <before> <after> [--only benchmarks,programs,outcomes,typescript,runtime] [--first]");
  let only: string[] | undefined, first = false;
  for (const flag of rest) {
    if (flag === "--first") first = true;
    else if (flag === "--only") only = [];
    else if (flag.startsWith("--only=")) only = flag.slice("--only=".length).split(",");
    else if (only && !only.length && !flag.startsWith("--")) only = flag.split(",");
    else throw Error(`unknown option ${flag}`);
  }
  const selected = only ?? [...CORPORA];
  if (!selected.length || selected.some(name => !CORPORA.some(corpus => corpus === name))) throw Error("unknown or empty corpus selection");
  return { before: resolve(before), after: resolve(after), corpora: [...new Set(selected)] as Corpus[], first };
}

async function main(args: string[], env: NodeJS.ProcessEnv) {
  const options = parse(args), context = { root: ROOT, env: { ...env, NTS_CHECKERS: "1" } };
  const before = await compiler(options.before, context), after = await compiler(options.after, context);
  const files = [SELF, fileURLToPath(new URL("./emission-observe.ts", import.meta.url)), fileURLToPath(new URL("./emission-inputs.ts", import.meta.url)),
    ...sharedInputs.flatMap(url => statSync(url, { throwIfNoEntry: false })?.isDirectory() ? filesUnder(fileURLToPath(url)) : existsSync(url) ? [fileURLToPath(url)] : [])];
  const shared = sourceDigest(ROOT, files, digest(JSON.stringify([process.version, env.JAVA_HOME, env.CC, env.NTS_LLVM_CC])));
  const cache = join(CACHE, digest(JSON.stringify([before.identity, after.identity])));
  console.log(`kept results: ${cache}`);
  const subjects = prioritized(population(ROOT, options.corpora));
  return compareGroups({ ...context, before, after, cache, shared }, subjects, options.first);
}

runAsCommand(import.meta.url, async () => {
  const args = process.argv.slice(2);
  try {
    if (args.length === 1 && args[0] === "--self-test") {
      const test = fileURLToPath(new URL("./emitted-diff.test.ts", import.meta.url));
      const { base } = oracleEntryInputs();
      const result = await processPhases().run("taskset", ["-c", "0-3,6-31", process.execPath, "--test", test], { cwd: ROOT, env: base });
      return result.status === 0 ? 0 : 2;
    }
    if (args[0] === "--admitted") return await withPreparedOracle(env => main(args.slice(1), env), {
      entry: import.meta.url, ambient: true, admission: { key: EMISSION_KEY, what: "emitted-diff Node oracle setup" },
    });
    parse(args);
    mkdirSync(CACHE, { recursive: true });
    const { base } = oracleEntryInputs();
    const result = await processPhases().run("taskset", ["-c", "0-3,6-31", process.execPath,
      fileURLToPath(new URL("../gate/admit.ts", import.meta.url)), "--key", EMISSION_KEY, "--writes", CACHE, "--",
      process.execPath, SELF, "--admitted", ...args], { cwd: ROOT, env: base });
    return result.status === 0 || result.status === 1 ? result.status : 2;
  } catch (error) {
    if (isCommandExit(error)) throw error;
    console.error(`UNMEASURED ${error instanceof Error ? error.message : String(error)}`);
    return 2;
  }
});
