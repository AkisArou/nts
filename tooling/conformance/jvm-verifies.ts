import {exitCommand,isCommandExit,registerCommandCloser, exitAfterOutput} from '../differential/command-entry/main.ts';
import {dataDirectory, projectList} from "../gate/reader-inputs/main.ts";
import { vmToolFlags } from "../jvm/vm-flags.ts";
import memberCatalogue from "../../compiler/codegen/jvm/member-names.json" with {type: "json"};
import {sourceName, withoutRecordedMethods} from "../jvm/member-grammar.ts";
// Does what `emit-jvm` emits for the runtime pass the JVM's verifier?
//
//   node tooling/conformance/jvm-verifies.ts [project ...]   (default: runtime/node/*, runtime/web-platform)
//   node tooling/conformance/jvm-verifies.ts --outcomes      the outcomes fixtures instead
//   NTS_BIN=<a pin> node tooling/conformance/jvm-verifies.ts
//   node tooling/conformance/jvm-verifies.ts --self-test   the pin's must-fire arms, no JDK
//
// # Why
//
// The JVM is the backend that sees type confusions C and LLVM agree on by
// construction -- C spells every reference `T *` and LLVM `ptr`, and the
// verifier types them. The gate's `jvm` step runs the *examples*, so the
// runtime's class files were emitted by nobody and checked by none: the
// position `emit-llvm` was in when `assembles` found 24 of 27 modules invalid
// on its first run.
//
// # What it asks
//
// Per project, `nts emit-jvm --out <dir>`, then JvmVerify.java under
// `java -Xverify:all` loads every class without initialising it -- no static
// initialiser runs, so nothing the program does happens -- and links it, which
// is when HotSpot verifies. Every class is tried, so a module reports each
// failing class, not only the first. Two kinds, kept apart:
//
//   INVALID   VerifyError, ClassFormatError: bytecode the JVM rejects
//   MISSING   a reference that does not resolve (a class or member absent)
//   UNRESOLVED  an instruction naming a member no generated class holds
//   SHADOWED    an override whose raising copy (`m$raises`) only an ancestor
//               declares, so a raising call runs the ancestor's body
//   UNFILLED    a concrete class inheriting an abstract `m$raises` it never
//               implements, so a raising call reaching it is AbstractMethodError
//
// **UNRESOLVED is what the verifier cannot say, and it has no known list.**
// Member linkage is lazy, so a call to a method its owner lacks loads and
// verifies and aborts with NoSuchMethodError only when reached -- the raising
// entry's first cut (Callable.erased_call$raises) and, on the first run of this
// check, 1069 calls into functions emit-jvm had declined (fixed by declining
// them into stubs that refuse by name). JvmVerify resolves every field and
// method ref an instruction in a generated class names; any that no class in
// the output holds fails the run, in a known module or not, because the count
// is zero and one appearing is news.
//
// A verifier reason is read before it is named: url's "Bad local variable
// type ... locals[238] is top" looked like a read no path initialises, and is
// a stack-map frame at a branch join that drops a local both arms leave
// assigned -- the JVM backend's frame, not the program. Two of the first
// run's five causes (an array given for a `{ length }` record, and that one)
// are the JVM's alone; C was measured answering right.
//
// **A MISSING class is usually the JVM's own refusal**, not an emitter gap:
// `emit-jvm` declines a class under NTS4009 when one of its overrides has
// another representation than the method it overrides ("dispatch would
// silently reach the wrong one"), and what references it then does not
// resolve. C and LLVM have no such check and dispatch anyway -- a narrowed
// parameter read at an erased argument is SIGSEGV on C
// (a-writable-override-narrowing-an-erased-chunk, child_process's
// `ChildWritable._write`). So read (E) through the declines: fewer parameters
// and a covariant record return are the JVM's alone (C ignores extra
// arguments; the subtype's record extends the base's), and a narrowed
// parameter is live on C.
//
// **Seen once, unattributed:** one runtime run on 2026-09-28 reported "1 not
// measured" and did not say which module; the rerun and every run since
// measured 29 of 29. Recorded so it is not read as a finding later, nor
// forgotten if it recurs -- if it does, the NOT MEASURED line names the module.
//
// Declines are not failures: `emit-jvm` names what it cannot call (a native C
// function) and writes the rest, and the rest must verify. A module whose
// `emit-jvm` writes no class is NOT MEASURED.
//
// # Known modules
//
// `tooling/conformance/jvm-verifies.known`: `project<TAB>why`, one per line.
// Its failures print and pass; any other fails; one that verifies again
// prints "remove it".
//
// **A pin, for a fix nothing else guards:** `project<TAB>why<TAB>pin:
// invalid=<site>[,<site>...]`, `pin: invalid=[["Class","opaque method"]]`,
// or `pin: invalid=none`. Legacy sites use `Class.method`; opaque method fields
// come from the actual definition selected by the verifier's `Location:`. The module's INVALID sites
// must be exactly that set, order-free: one the pin does not name fails, a
// pinned one gone fails, and a pinned module that verifies whole fails rather
// than printing "remove it" -- the guard is gone with it, which is the
// direction an unpinned entry cannot report. A pin that does not parse is exit
// 2, "cannot read the pin on <project>": a pin read as absent is a guard
// read as permissive. Pin only an entry with a fix behind it: (B) was fixed in
// 2703efcba with no fixture able to hold it, and zlib and stream are its
// witnesses while they stay known for other causes.
//
// **What a pin cannot see.** The verifier stops at a class's *first* error, so
// a new fault later in the class of a pinned site is masked by that site --
// the same "whether, never how many" as the module count, one level down. A
// pin on `Program.convertQueuingStrategyHighWaterMark` says nothing about the
// rest of `Program`. `invalid=none` has no such blind spot among classes that
// load, and says nothing about the MISSING ones.
//
// Exit 0: every module verifies or is known not to. Exit 1: a new failure, or
// a module not measured. Exit 2: the tool could not start.

import {scopedSpawn as spawn} from '../gate/case-spawn.ts';
import { createHash } from "node:crypto";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { materialise, outcomeFixtures, OUTCOMES, runMode } from "./outcomes-project.ts";
import { describe, provenanceOf } from "./pin.ts";
import { longestFirst, recordCosts } from "../gate/costs.mjs";
import { withToken } from "../gate/tokens.mjs";
import { artifactFiles, fileDigest, toolIdentity } from "../gate/artifact-identity.ts";
import { artifactResult, completeVerifier, verifierEnvironment, verifierExecution } from "../gate/artifact-reuse.ts";
import { createFailureRun, retainRecentFailures } from "./jvm-failure-retention.ts";
import {createVerifierDriver,type DriverProcessResult} from "./jvm-verifier-driver.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "../..");
const NODE_RUNTIME=fileURLToPath(dataDirectory(new URL("../../runtime/node/",import.meta.url)));
const WEB_RUNTIME=fileURLToPath(dataDirectory(new URL("../../runtime/web-platform/",import.meta.url)));
const PROGRAMS = projectList(new URL("./jvm-verify-programs.list", import.meta.url), "compiled-program");
const KNOWN = fileURLToPath(new URL("./jvm-verifies.known", import.meta.url));
const DECLINES = fileURLToPath(new URL("./jvm-declines.known", import.meta.url));
const DRIVER = fileURLToPath(new URL("./JvmVerify.java", import.meta.url));
const SOURCE = process.env.NTS_BIN ?? join(ROOT, "target/release/nts");
const JAVA = process.env.JAVA_HOME ? join(process.env.JAVA_HOME, "bin/java") : "java";
const WORKERS = Number(process.env.NTS_JVM_VERIFIES_JOBS ?? 4);

// **The pin's arms run on every run, not only under --self-test**: the gate
// calls this without flags, and an arm nobody runs guards nothing. A failure
// is NOT MEASURED -- a judge that cannot be trusted has not judged.
{
  const printing = process.argv.includes("--self-test");
  const bad = selfTest(printing);
  if (printing) exitCommand(bad === 0 ? 0 : 1);
  if (bad !== 0) {
    console.log(`  NOT MEASURED: the pin's self-test failed (${bad} arm(s)); run with --self-test`);
    exitCommand(2);
  }
}

if (!existsSync(SOURCE)) {
  console.log(`  NOT MEASURED: no compiler at ${SOURCE}; set NTS_BIN`);
  exitCommand(2);
}
const base = join(homedir(), ".cache/nts-jvm-verifies");
mkdirSync(base, { recursive: true });

// **Which jvm-declines.known rows still occur.** A row is classified only
// while its shape is declined somewhere, and nothing said when one stopped
// being: a fix that turns a store into a real interface left its row behind,
// still classifying a shape that would now be news if it came back. A row can
// occur in the runtime corpus, the outcomes corpus or both, so no single run
// can tell; each full-corpus run records the shapes it saw, keyed by the
// compiler, and `--stale` reads both records. A stale row prints and passes,
// as an expired jvm-verifies.known module does: a fix must not turn the gate
// red. A record that is missing, is for another compiler, or came from a run
// that could not measure every project fails, because then nothing was judged.
const COMPILER_SHA256 = createHash("sha256").update(readFileSync(SOURCE)).digest("hex");
const FINGERPRINT = COMPILER_SHA256.slice(0, 16);
const seenRecord = (corpus) => join(base, `seen-${FINGERPRINT}-${corpus}.json`);
if (process.argv.includes("--stale")) {
  const records = ["runtime", "outcomes"].map((corpus) => {
    const path = seenRecord(corpus);
    return { corpus, path, record: existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : null };
  });
  const missing = records.filter((r) => r.record === null);
  const incomplete = records.filter((r) => r.record !== null && r.record.incomplete);
  if (missing.length > 0 || incomplete.length > 0) {
    for (const r of missing) console.log(`  NOT MEASURED: no ${r.corpus} record for this compiler (${FINGERPRINT}); run jvm-verifies${r.corpus === "outcomes" ? " --outcomes" : ""} first`);
    for (const r of incomplete) console.log(`  NOT MEASURED: the ${r.corpus} run could not measure every project, so it cannot say what is absent`);
    exitCommand(1);
  }
  const rows = readDeclines();
  const stale = staleRows([...rows.keys()], records.map((r) => r.record.shapes));
  for (const shape of stale) console.log(`  ^ no longer declined in either corpus: ${shape} (${rows.get(shape).verdict}) -- remove it from tooling/conformance/jvm-declines.known, or re-verdict it`);
  console.log(`  jvm-declines.known: ${rows.size - stale.length} of ${rows.size} row(s) still declined, ${stale.length} stale`);
  exitCommand(0);
}
try {
  const retention = retainRecentFailures(base, Date.now());
  console.log(`  failure retention: removed ${retention.removed} entries (${(retention.bytes / 2 ** 20).toFixed(1)} MiB), kept ${retention.kept}, ${retention.marked} of them marked KEEP`);
} catch (error) {if(isCommandExit(error))throw error;
  // Evidence housekeeping cannot turn a completed verifier into a wrong answer.
  console.warn(`  failure retention: cleanup incomplete: ${error.message}`);
}
const scratch = mkdtempSync(join(base, "run-"));
registerCommandCloser('scratch conformance/jvm-verifies.ts',{close:()=>rmSync(scratch,{recursive:true,force:true})});

const NTS = join(scratch, "nts");
copyFileSync(SOURCE, NTS);
chmodSync(NTS, 0o755);

const env = { ...process.env, NTS_CHECKERS: "1" };

const named = process.argv.slice(2).filter((a) => !a.startsWith("--"));
/**
 * Outcomes fixtures, each as the project outcomes-check builds (one definition
 * of a fixture as a program), labelled by its own path. A fixture can be a JVM
 * witness while its C record is a guard.
 */
const where = new Map();
const outcomes = () => outcomeFixtures().map((n) => {
  const label = `tests/outcomes/${n}`;
  where.set(label, materialise(scratch, n, join(OUTCOMES, n, "src"), runMode(n)));
  return label;
});
const projects = (named.length > 0
  ? named
  : process.argv.includes("--outcomes")
    ? outcomes()
    : [
    ...readdirSync(NODE_RUNTIME, { withFileTypes: true })
      .filter((e) => e.isDirectory() && existsSync(join(NODE_RUNTIME, e.name, "tsconfig.json")))
      .map((e) => join(relative(ROOT,NODE_RUNTIME),e.name)),
    relative(ROOT,WEB_RUNTIME),
    ...PROGRAMS.map((program) => relative(ROOT, dirname(fileURLToPath(program.url)))),
  ]).sort();

let known;
try {
  known = parseKnown(existsSync(KNOWN) ? readFileSync(KNOWN, "utf8") : "");
} catch (error) {if(isCommandExit(error))throw error;
  console.log(`  ${error.message}`);
  exitCommand(2);
}

const run = (cmd:string, args:string[], timeout = 900_000, childEnvironment:NodeJS.ProcessEnv = env) =>
  new Promise<DriverProcessResult & {command:string;args:string[];pid:number|undefined;out:string}>((done) => {
    const child = spawn(cmd, args, { cwd: ROOT, env: childEnvironment, stdio: ["ignore", "pipe", "pipe"] });
    let out = "", stdout = "", stderr = "";
    child.stdout.on("data", (d) => { stdout += d; out += d; });
    child.stderr.on("data", (d) => { stderr += d; out += d; });
    const result = () => ({ command: cmd, args, pid: child.pid, stdout, stderr, out });
    const timer = setTimeout(() => child.kill("SIGKILL"), timeout);
    child.on("error", (error) => { clearTimeout(timer); done({ ...result(), error }); });
    child.on("close", (status, signal) => { clearTimeout(timer); done({ ...result(), status, signal }); });
  });

/** f7d's invalid-HIR Err reaches Result<ExitCode>'s failure status 1.
 * Only that completed outcome is exempt; errors, signals and other nonzero
 * statuses cannot turn partial diagnostic text into a measured exception.
 */
function emissionState(result) {
  if (result.error || result.signal) return "failed";
  if (result.status === 0) return "emitted";
  if (result.status === 1 && /^(?:Error: )?refusing to emit code from invalid HIR\r?$/m.test(result.out)) return "invalid-hir";
  return "failed";
}

/** A complete summary cannot turn a failed or killed verifier into a measurement. */
function verifierFailure(result, summary) {
  if (result.error) return result.error.message;
  if (result.signal) return `signal ${result.signal}`;
  if (result.status !== 0) return `exit ${result.status}`;
  return summary ? null : "no summary";
}

// Out directories are worker-local and reused by the next project. Move a
// failed one only after both children have ended; retain it outside scratch,
// whose normal exit cleanup remains unchanged. No compiler or JDK is rerun.
let retained;
function retainFailure(project, out, emit, verify, reason) {
  retained ??= createFailureRun(base, FINGERPRINT);
  const key = createHash("sha256").update(project).digest("hex");
  const entry = mkdtempSync(join(retained, `${key}-`));
  if (existsSync(out)) renameSync(out, join(entry, "classes"));
  console.log(`  failure evidence ${project}: ${entry}`);
  const recorded = (result) => result && ({
    command: result.command, args: result.args, pid: result.pid,
    status: result.status ?? null, signal: result.signal ?? null,
    error: result.error?.message ?? null,
  });
  const metadata = {
    project, config: where.get(project) ?? project, reason,
    cwd: ROOT, compiler: SOURCE, compiler_sha256: COMPILER_SHA256,
    emit: recorded(emit), verify: recorded(verify),
    checkers: env.NTS_CHECKERS,
  };
  writeFileSync(join(entry, "result.json"), JSON.stringify(metadata, null, 2) + "\n");
  for (const [name, result] of [["emit", emit], ["verify", verify]]) {
    if (!result) continue;
    writeFileSync(join(entry, `${name}.stdout`), result.stdout);
    writeFileSync(join(entry, `${name}.stderr`), result.stderr);
    writeFileSync(join(entry, `${name}.combined`), result.out);
  }
  copyFileSync(DRIVER, join(entry, "JvmVerify.java"));
  copyFileSync(fileURLToPath(import.meta.url), join(entry, "jvm-verifies.ts"));
  for (const file of [KNOWN, DECLINES]) {
    if (existsSync(file)) copyFileSync(file, join(entry, file.slice(file.lastIndexOf("/") + 1)));
  }
  return entry;
}

/** JvmVerify's output as `{ invalid, missing, verified, total }`, or null when it printed no summary. */
function readVerify(text) {
  const summary = /^VERIFIED (\d+) OF (\d+)$/m.exec(text);
  if (!summary) return null;
  const lines = (kind) => text.split("\n").filter((l) => l.startsWith(`${kind} `)).map((l) => l.slice(kind.length + 1));
  const invalid = lines("INVALID");
  const unpaired = lines("UNPAIRED");
  for (const line of invalid) {
    try { siteOf(line); }
    catch (error) {if(isCommandExit(error))throw error; unpaired.push(error.message); }
  }
  return { invalid, unpaired, missing: lines("MISSING"), unresolved: lines("UNRESOLVED"), shadowed: [...lines("SHADOWED"), ...lines("UNFILLED").map((l) => `unfilled ${l}`)], verified: Number(summary[1]), total: Number(summary[2]) };
}

/**
 * jvm-verifies.known as `project -> { why, pin }`, where `pin` is the set of
 * INVALID sites the entry must show exactly, or null when it has none. Throws
 * on a pin it cannot read, naming the project: see "A pin" above.
 */
function parseKnown(text) {
  const entries = new Map();
  for (const line of text.split("\n")) {
    if (line.trim() === "" || line.startsWith("#")) continue;
    const [project, why = "", field, ...rest] = line.split("\t");
    let pin = null;
    if (field !== undefined || rest.length > 0) {
      try {
        if (rest.length > 0 || !field?.startsWith("pin: invalid=")) throw new Error("bad pin field");
        const value = field.slice("pin: invalid=".length);
        let sites;
        if (value === "none") sites = [];
        else if (value.startsWith("[")) sites = JSON.parse(value);
        else sites = value.split(",").map((site) => site.split("."));
        if (!Array.isArray(sites) || (value !== "none" && sites.length === 0)) throw new Error("no pinned site");
        for (const site of sites) {
          if (!Array.isArray(site) || site.length !== 2 || !site.every((part) => typeof part === "string" && part.length > 0)) throw new Error("bad pinned site");
          if (site[1].includes(memberCatalogue.prefix)) {
            const decoded = sourceName(memberCatalogue, site[1]);
            if (decoded?.role !== "body" || decoded.key.length === 0) throw new Error("pin is not a canonical source-body identity");
          }
        }
        pin = new Set(sites.map((site) => JSON.stringify(site)));
      } catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit;
        throw new Error(`cannot read the pin on ${project}: \`${[field, ...rest].join("\t")}\``);
      }
    }
    entries.set(project, { why, pin });
  }
  return entries;
}

/** Identity fields are opaque class-file values; no method-name grammar belongs here. */
function siteOf(line) {
  let value;
  try { value = JSON.parse(line); }
  catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit; throw new Error("unreadable structured INVALID finding"); }
  if (!value || typeof value.class !== "string" || value.class.length === 0
      || !(value.method === null || typeof value.method === "string" && value.method.length > 0)
      || !(value.descriptor === null || typeof value.descriptor === "string" && value.descriptor.length > 0)
      || !(value.offset === null || Number.isInteger(value.offset) && value.offset >= 0)
      || typeof value.kind !== "string" || typeof value.message !== "string"
      || ((value.method === null) !== (value.descriptor === null))) {
    throw new Error("incomplete structured INVALID identity");
  }
  return JSON.stringify([value.class.split("/").pop(), value.method]);
}

function displaySite(site) { return JSON.parse(site).join("."); }

/** Why a pinned module's INVALID lines break its pin, or null when they match it. */
function pinBroken(pin, invalid) {
  const sites = new Set(invalid.map(siteOf));
  const extra = [...sites].filter((s) => !pin.has(s));
  const gone = [...pin].filter((s) => !sites.has(s));
  const why = [];
  if (extra.length > 0) why.push(`INVALID at ${extra.map(displaySite).join(", ")}, which the pin does not name`);
  if (gone.length > 0) why.push(`the pinned INVALID at ${gone.map(displaySite).join(", ")} is gone`);
  return why.length > 0 ? why.join("; ") : null;
}

/** The run's verdict over what was measured: fresh failures, held ones, expired entries, broken pins. */
function judge(failed, known, projects, unmeasured) {
  const fresh = failed.filter((f) => !known.has(f.project));
  const held = failed.filter((f) => known.has(f.project));
  const verifies = [...known.keys()].filter((p) => projects.includes(p) && !failed.some((f) => f.project === p) && !unmeasured.some((u) => u.startsWith(`${p}:`)));
  const pinned = [];
  for (const f of held) {
    const reason = known.get(f.project).pin && pinBroken(known.get(f.project).pin, f.invalid);
    if (reason) pinned.push({ project: f.project, reason });
  }
  for (const p of verifies.filter((p) => known.get(p).pin)) {
    pinned.push({ project: p, reason: "verifies whole, so what the pin guarded is gone with it -- re-pin it on what now stands, or remove it" });
  }
  return { fresh, held, expired: verifies.filter((p) => !known.get(p).pin), pinned };
}

/** The pin's must-fire arms over fabricated verifier output: how many did not fire. */
function selfTest(printing) {
  const invalid = "Error: refusing to emit code from invalid HIR\n";
  for (const [result, expected] of [
    [{ status: 0, out: "classes emitted" }, "emitted"],
    [{ status: 1, out: invalid }, "invalid-hir"],
    [{ status: 1, out: "other error" }, "failed"],
    [{ status: 101, out: invalid }, "failed"],
    [{ status: null, signal: "SIGKILL", out: invalid }, "failed"],
    [{ status: 1, error: new Error("launch failed"), out: invalid }, "failed"],
    [{ status: 1, out: "Error: refusing to emit code from invalid HI" }, "failed"],
  ]) {
    if (emissionState(result) !== expected) throw new Error("invalid-HIR status dispatch self-test failed");
  }
  for (const [result, summary, expected] of [
    [{ status: 0 }, {}, null],
    [{ status: 0 }, null, "no summary"],
    [{ status: 1 }, {}, "exit 1"],
    [{ status: null, signal: "SIGKILL" }, {}, "signal SIGKILL"],
    [{ error: new Error("launch failed") }, {}, "launch failed"],
  ]) {
    if (verifierFailure(result, summary) !== expected) throw new Error("verifier status self-test failed");
  }

  const site = (s) => {
    const at = s.indexOf(".");
    return JSON.stringify({ class: `nts/gen/${s.slice(0, at)}`, method: s.slice(at + 1), descriptor: "(Lnts/rt/NtsValue;)V", offset: 16, kind: "VerifyError", message: "Bad type on operand stack" });
  };
  const known = parseKnown([
    "m/pinned\t(A) held\tpin: invalid=Program.convertQueuingStrategyHighWaterMark",
    "m/none\t(E) only missing\tpin: invalid=none",
    "m/plain\t(A) unpinned",
  ].join("\n"));
  const failing = (project, invalid) => ({ project, invalid, missing: ["nts.gen.X NoClassDefFoundError: nts/gen/Transform"] });
  const all = ["m/pinned", "m/none", "m/plain"];
  const exit = (v) => (v.fresh.length + v.pinned.length > 0 ? 1 : 0);
  const HWM = site("Program.convertQueuingStrategyHighWaterMark");
  const B = site("Program.Closure236$call");
  const arms = [
    ["the pin holds", [failing("m/pinned", [HWM]), failing("m/none", []), failing("m/plain", [HWM])], 0, null],
    ["an extra INVALID", [failing("m/pinned", [HWM, B]), failing("m/none", []), failing("m/plain", [HWM])], 1, "INVALID at Program.Closure236$call, which the pin does not name"],
    ["an INVALID under invalid=none", [failing("m/pinned", [HWM]), failing("m/none", [B]), failing("m/plain", [HWM])], 1, "INVALID at Program.Closure236$call, which the pin does not name"],
    ["the pinned INVALID missing", [failing("m/pinned", []), failing("m/none", []), failing("m/plain", [HWM])], 1, "the pinned INVALID at Program.convertQueuingStrategyHighWaterMark is gone"],
    ["the module verifying whole", [failing("m/none", []), failing("m/plain", [HWM])], 1, "verifies whole"],
    ["an unpinned entry, unchanged", [failing("m/pinned", [HWM]), failing("m/none", []), failing("m/plain", [HWM, B])], 0, null],
    ["an unpinned entry verifying whole", [failing("m/pinned", [HWM]), failing("m/none", [])], 0, null],
  ];
  let bad = 0;
  for (const [name, failed, want, reason] of arms) {
    const v = judge(failed, known, all, []);
    const said = v.pinned.map((p) => p.reason).join(" | ");
    const fired = exit(v) === want && (reason === null ? v.pinned.length === 0 : said.includes(reason));
    if (name === "an unpinned entry verifying whole" && !v.expired.includes("m/plain")) bad++, printing && console.log(`  FAIL  ${name}: no "remove it"`);
    if (!fired) bad++;
    if (printing) console.log(`  ${fired ? "ok  " : "FAIL"}  ${name}: exit ${exit(v)}${said ? ` -- ${said}` : ""}`);
  }
  for (const [name, text] of [
    ["a pin with no site", "m/x\twhy\tpin: invalid="],
    ["a pin misspelt", "m/x\twhy\tpin: invalid-none"],
    ["a site with no method", "m/x\twhy\tpin: invalid=Program"],
    ["a fourth field", "m/x\twhy\tpin: invalid=none\textra"],
    ["an empty identity list", "m/x\twhy\tpin: invalid=[]"],
    ["an incomplete opaque identity", 'm/x\twhy\tpin: invalid=[["Program"]]'],
  ]) {
    let refused = false;
    try { parseKnown(text); } catch (error) {if(isCommandExit(error))throw error; refused = error.message.startsWith("cannot read the pin on m/x"); }
    if (!refused) bad++;
    if (printing) console.log(`  ${refused ? "ok  " : "FAIL"}  ${name}: ${refused ? "cannot read the pin" : "read, and should not have been"}`);
  }
  const opaque = memberCatalogue.prefix + "body$東京$23$parse$2e$";
  const opaquePin = parseKnown(`m/opaque\twhy\tpin: invalid=${JSON.stringify([["Program", opaque]])}`).get("m/opaque").pin;
  const opaqueHeld = pinBroken(opaquePin, [site(`Program.${opaque}`)]) === null;
  if (!opaqueHeld) bad++;
  if (printing) console.log(`  ${opaqueHeld ? "ok  " : "FAIL"}  opaque Unicode and punctuation method identity holds`);
  const invented = memberCatalogue.prefix + "body$invented";
  const inventedPin = parseKnown(`m/invented\twhy\tpin: invalid=${JSON.stringify([["Program", invented]])}`).get("m/invented").pin;
  const inventedRejected = pinBroken(inventedPin, [site(`Program.${opaque}`)]) !== null;
  if (!inventedRejected) bad++;
  if (printing) console.log(`  ${inventedRejected ? "ok  " : "FAIL"}  a valid-grammar invented function cannot replace the actual definition`);
  const record = `m/record\twhy\tpin: invalid=${JSON.stringify([["Program", opaque]])}`;
  const recordMasked = !withoutRecordedMethods(memberCatalogue, record).includes(memberCatalogue.prefix);
  const reasonScanned = withoutRecordedMethods(memberCatalogue, record.replace("why", opaque)).includes(memberCatalogue.prefix);
  let badEscapeRejected = false;
  try { withoutRecordedMethods(memberCatalogue, record.replace("$23$", "$023$")); }
  catch(__ntsCommandExit) {if(isCommandExit(__ntsCommandExit))throw __ntsCommandExit; badEscapeRejected = true; }
  const recordSchema = recordMasked && reasonScanned && badEscapeRejected
    && sourceName(memberCatalogue, opaque)?.key === "東京#parse.";
  if (!recordSchema) bad++;
  if (printing) console.log(`  ${recordSchema ? "ok  " : "FAIL"}  only canonical measured-method fields escape the producer-prefix scan`);
  for (const [name, output, expected] of [
    ["an unrecognized catalogue pair", "UNPAIRED Program missing catalogue pair attribute\nVERIFIED 1 OF 1\n", 1],
    ["a malformed structured identity", 'INVALID {"class":"Program"}\nVERIFIED 0 OF 1\n', 1],
    ["an unstructured invalid finding", "INVALID Program VerifyError: legacy diagnostic\nVERIFIED 0 OF 1\n", 1],
    ["a complete structured identity", `INVALID ${site(`Program.${opaque}`)}\nVERIFIED 0 OF 1\n`, 0],
  ]) {
    const fired = readVerify(output).unpaired.length === expected;
    if (!fired) bad++;
    if (printing) console.log(`  ${fired ? "ok  " : "FAIL"}  ${name}: observer availability remains explicit`);
  }
  const conflict = "NTS4001 `EchoInput` needs distinct dispatch bodies `EchoInput#feed@NullInput` and `EchoInput#feed@UndefinedInput` for JVM member `feed(Ljava/lang/String;)Lnts/rt/NtsValue;`; one member name and descriptor cannot distinguish these interface slots";
  const classified = declineShape(conflict) === "dispatch conflict <any>.feed(Ljava/lang/String;)Lnts/rt/NtsValue;"
    && declineShape("NTS4001 another refusal") === null;
  if (!classified) bad++;
  if (printing) console.log(`  ${classified ? "ok  " : "FAIL"}  distinct dispatch bodies classified separately from other NTS4001 refusals`);
  const store = "NTS4001 storing a `Type7` where a `Sink` is declared -- `Sink` carries state, so this backend emits it as a class rather than an interface, and `Type7` does not extend that class";
  const storageClassified = declineShape(store) === "stateful store TypeN -> Sink";
  if (!storageClassified) bad++;
  if (printing) console.log(`  ${storageClassified ? "ok  " : "FAIL"}  incompatible stateful container stores classified`);
  const opaqueStore = "NTS4001 storing a `Immediate<2072>` where a `Handle` is declared, and the first does not extend the second here -- the IR relates them and `Layout.base` does not, so the JVM would refuse the class";
  const opaqueClassified = declineShape(opaqueStore) === "unrelated store Immediate<N> -> Handle";
  if (!opaqueClassified) bad++;
  if (printing) console.log(`  ${opaqueClassified ? "ok  " : "FAIL"}  opaque payload stores and numeric instantiations classified`);
  const emptyStore = "NTS4001 storing a `URLSearchParamsIteratorImpl` where a `Iterable<456>` is declared, and the first does not extend the second here -- the IR relates them and `Layout.base` does not, so the JVM would refuse the class (target held as `EventTargetLike`)";
  const emptyClassified = declineShape(emptyStore) === "unrelated store URLSearchParamsIteratorImpl -> Iterable<N>";
  if (!emptyClassified) bad++;
  if (printing) console.log(`  ${emptyClassified ? "ok  " : "FAIL"}  semantic empty-target store ignores its physical representative`);
  const fieldAccessor = "NTS4001 interface field accessor dispatch requires JVM stateful interfaces (in `readField`)";
  const fieldClassified = declineShape(fieldAccessor) === "interface field accessor dispatch";
  const fieldView = "NTS4001 interface field accessor dispatch requires JVM stateful interfaces: `RequestContext` -> `ResponseContext` (in `createCacheStorage`)";
  const viewClassified = declineShape(fieldView) === "interface field accessor dispatch";
  if (!viewClassified) bad++;
  if (printing) console.log(`  ${viewClassified ? "ok  " : "FAIL"}  native field-view transfer classified as accessor dispatch`);
  if (!fieldClassified) bad++;
  if (printing) console.log(`  ${fieldClassified ? "ok  " : "FAIL"}  interface field accessor dispatch classified`);
  // A row seen in one corpus only is live; only a row seen in neither is stale.
  const stale = staleRows(["a", "only-runtime", "only-outcomes", "both"], [["only-runtime", "both"], ["only-outcomes", "both"]]);
  const staleOk = stale.length === 1 && stale[0] === "a";
  if (!staleOk) bad++;
  if (printing) console.log(`  ${staleOk ? "ok  " : "FAIL"}  a row seen in either corpus is live, one seen in neither is stale`);
  if (printing) console.log(bad === 0 ? "  self-test: every arm fired" : `  self-test: ${bad} arm(s) did not fire`);
  return bad;
}

/**
 * An NTS4009 decline, normalised to its shape: an override whose
 * representation differs from the method it overrides, with the compiler's
 * numbering (closures, generic instances, signature layouts) taken out so one
 * shape across programs and runs is one key.
 */
function declineShape(line) {
  if (line.includes("NTS4001 interface field accessor dispatch requires JVM stateful interfaces")) {
    return "interface field accessor dispatch";
  }
  const conflict = /NTS4001 `([^`]+)` needs distinct dispatch bodies `[^`]+` and `[^`]+` for JVM member `([^`]+)`/.exec(line);
  const plain = (t) => t.replace(/Closure\d+/g, "ClosureN").replace(/\$\d+\$/g, "$N$").replace(/<\d+(?:,\s*\d+)*>/g, "<N>").replace(/Fn[\d_]*__\d+/g, "FnN").replace(/Type\d+/g, "TypeN");
  if (conflict) return `dispatch conflict <any>.${plain(conflict[2])}`;
  const store = /NTS4001 storing a `([^`]+)` where a `([^`]+)` is declared -- `[^`]+` carries state, so this backend emits it as a class/.exec(line);
  if (store) return `stateful store ${plain(store[1])} -> ${plain(store[2])}`;
  const opaqueStore = /NTS4001 storing a `([^`]+)` where a `([^`]+)` is declared, and the first does not extend the second here/.exec(line);
  if (opaqueStore) return `unrelated store ${plain(opaqueStore[1])} -> ${plain(opaqueStore[2])}`;
  const m = /NTS4009 `([^`]+)` is `([^`]+)` where the method it overrides is `([^`]+)`/.exec(line);
  if (!m) return null;
  return `${plain(m[1])} ${plain(m[2])} over ${plain(m[3])}`;
}
/** jvm-declines.known: shape -> { verdict, why }; verdict is jvm-only, live-on-c or unmeasured. */
function readDeclines() {
  return new Map(
    (existsSync(DECLINES) ? readFileSync(DECLINES, "utf8") : "")
      .split("\n").filter((l) => l.trim() !== "" && !l.startsWith("#"))
      .map((l) => l.split("\t")).map(([shape, verdict, why]) => [shape, { verdict, why: why ?? "" }]),
  );
}
/** The known rows no corpus declined: a row seen in either corpus is live. */
function staleRows(rows, seenPerCorpus) {
  const seen = new Set(seenPerCorpus.flat());
  return rows.filter((shape) => !seen.has(shape)).sort();
}
const declinesKnown = readDeclines();
const declines = new Map();

const failed = [];
const unresolved = [];
const shadowed = [];
const unmeasured = [];
const invalidHir = [];
let classes = 0;
let verified = 0;

async function check(project, slot) {
  const out = join(scratch, `out-${slot}`);
  rmSync(out, { recursive: true, force: true });
  const emit = await run(NTS, ["emit-jvm", where.get(project) ?? project, "--out", out]);
  const jar = join(out, "nts-runtime.jar");
  for (const line of emit.out.split("\n")) {
    const shape = declineShape(line);
    if (shape) declines.set(shape, (declines.get(shape) ?? new Set()).add(project));
  }
  // Invalid HIR emits nothing on any backend. For an outcomes fixture it is
  // that fixture's own outcome, which outcomes-check records: counted, not "not
  // measured". **For a runtime module nobody records it**, and counting it
  // passed a change that left 18 of 29 modules emitting nothing: "2225 of 2225
  // class(es) verify across 29 of 29 project(s)" against main's 25003, exit 0,
  // and the one line that said so read as a note (fb3325b3f, 2026-10-10). So
  // there it is NOT MEASURED, and the run fails.
  const state = emissionState(emit);
  if (state === "invalid-hir") {
    if (project.startsWith("tests/outcomes/")) {
      invalidHir.push(project);
    } else {
      const why = emit.out.split("\n").find((l) => l.startsWith("invalid HIR")) ?? "invalid HIR";
      unmeasured.push(`${project}: emit-jvm wrote no class -- ${why.slice(0, 160)}`);
      retainFailure(project, out, emit, null, "runtime invalid HIR");
    }
    return;
  }
  if (state === "failed" || !existsSync(jar)) {
    unmeasured.push(`${project}: emit-jvm ${emit.signal ?? emit.error?.message ?? `exit ${emit.status}`}, no class written -- ${emit.out.trim().split("\n").pop()?.slice(0, 100)}`);
    retainFailure(project, out, emit, null, "emit did not supply a verifiable output");
    return;
  }
  const flags = [...vmToolFlags(JAVA), "-Xverify:all"];
  let verifierEnv;
  try { verifierEnv = verifierEnvironment(JAVA); }
  catch (error) {if(isCommandExit(error))throw error; unmeasured.push(`${project}: ${error.message}`); return; }
  const inputs = () => {
    return { files: [
      ...artifactFiles(out), ...artifactFiles(compiledDriver.directory,"verifier-driver"), { name: "verifier-driver-source", path: DRIVER },
    ], values: { tool: toolIdentity(JAVA, verifierEnv), flags, script: fileDigest(fileURLToPath(import.meta.url)),
      driver:compiledDriver.identity,
      reuse_policy: fileDigest(fileURLToPath(new URL("../gate/artifact-reuse.ts", import.meta.url))) } };
  };
  const classCount = artifactFiles(out).filter(file => file.name.endsWith(".class")).length;
  const args = [...flags, "-cp", `${out}:${jar}:${compiledDriver.directory}`, "JvmVerify", out];
  let freshRun;
  const result = await artifactResult("jvm-verifies", inputs, () => verifierExecution(async (command, arguments_, timeout) => {
    freshRun = await run(command, arguments_, timeout, verifierEnv); return freshRun;
  }, JAVA, args, scratch),
    (value): value is import("../gate/artifact-reuse.ts").VerifierResult => completeVerifier(value, classCount), project);
  const v = freshRun ?? { ...result, error: result.error ? new Error(result.error) : null, out: result.stdout + result.stderr, command: JAVA, args, pid: null };
  const read = readVerify(v.out);
  const failure = verifierFailure(v, read);
  if (failure) {
    const saved = retainFailure(project, out, emit, v, failure);
    unmeasured.push(`${project}: verifier ${failure} -- ${v.out.trim().split("\n").pop()?.slice(0, 120) ?? ""}; full evidence ${saved}`);
    return;
  }
  if (read.total === 0) {
    unmeasured.push(`${project}: emit-jvm wrote no class`);
    retainFailure(project, out, emit, v, "zero classes measured");
    return;
  }
  if (read.unpaired.length > 0) {
    const saved = retainFailure(project, out, emit, v, "unreadable compiler/verifier identity relation");
    unmeasured.push(`${project}: ${read.unpaired.join("; ")}; full evidence ${saved}`);
    return;
  }
  classes += read.total;
  verified += read.verified;
  if (read.invalid.length + read.missing.length > 0) failed.push({ project, ...read });
  if (read.unresolved.length > 0) unresolved.push({ project, lines: read.unresolved });
  if (read.shadowed.length > 0) shadowed.push({ project, lines: read.shadowed });
  const unclassified = emit.out.split("\n").some((line) => {
    const shape = declineShape(line);
    return shape && !declinesKnown.has(shape);
  });
  if (read.invalid.length + read.missing.length + read.unresolved.length + read.shadowed.length > 0 || unclassified) {
    retainFailure(project, out, emit, v, "class/link/dispatch finding");
  }
}

// The two corpus commands are sequential and share only this run's compilation.
// javac has its own stable case lease; it never borrows a project's token.
const driverEnv=verifierEnvironment(JAVA),javac=join(driverEnv.JAVA_HOME,"bin/javac");
const prepareDriver=createVerifierDriver();
const compiledDriver=await prepareDriver({root:join(process.env.NTS_GATE_RUN_DIR??scratch,"share/jvm-verifier-driver"),source:DRIVER,javac,env:driverEnv,identify:toolIdentity,
  run:(command,args,environment)=>withToken(()=>run(command,args,900_000,environment),{project:"tooling/conformance/JvmVerify.java",backend:"jvm"})});
const started = Date.now();
let next = 0;
// Longest first, so the step does not end waiting on one large module drawn
// last; each project's time is remembered for the next run's order
// (tooling/gate/costs.mjs). Order only: every result below is sorted.
const costKey = (process.argv.includes("--outcomes") ? "jvm-verifies-outcomes" : "jvm-verifies");
const queue = longestFirst(costKey, projects);
const timed = {};
await Promise.all(Array.from({ length: Math.min(WORKERS, queue.length) }, async (_, slot) => {
  while (next < queue.length) {
    const project = queue[next++];
    // One of the gate's tokens per project (tokens.mjs), timed from the moment
    // it holds it: the next run's order is by work, never by the wait.
    let began = 0;
    await withToken(() => { began = Date.now(); return check(project, slot); },{project,backend:'jvm'});
    timed[project] = (Date.now() - began) / 1000;
  }
}));
recordCosts(costKey, timed);

const { fresh, held, expired, pinned } = judge(failed, known, projects, unmeasured);
console.log(`  compiler ${SOURCE} -- ${describe(provenanceOf(SOURCE))}`);
console.log(`  ${verified} of ${classes} class(es) verify across ${projects.length - unmeasured.length} of ${projects.length} project(s), in ${Math.round((Date.now() - started) / 1000)} s`);
for (const f of fresh) {
  console.log(`  DOES NOT VERIFY  ${f.project}: ${f.invalid.length} invalid, ${f.missing.length} missing`);
  for (const l of [...f.invalid, ...f.missing].slice(0, 6)) console.log(`                   ${l.slice(0, 220)}`);
  if (f.invalid.length + f.missing.length > 6) console.log(`                   ... ${f.invalid.length + f.missing.length - 6} more`);
}
for (const f of held) console.log(`  known            ${f.project}: ${f.invalid.length} invalid, ${f.missing.length} missing -- ${known.get(f.project).why}`);
for (const p of expired) console.log(`  ^ ${p} verifies now: remove it from tooling/conformance/jvm-verifies.known`);
for (const { project, reason } of pinned) console.log(`  PIN BROKEN       ${project}: ${reason}`);
for (const { project, lines } of unresolved) {
  console.log(`  UNRESOLVED       ${project}: ${lines.length} member ref(s) no generated class holds`);
  for (const l of lines.slice(0, 6)) console.log(`                   ${l.slice(0, 220)}`);
  if (lines.length > 6) console.log(`                   ... ${lines.length - 6} more`);
}
for (const { project, lines } of shadowed) {
  console.log(`  SHADOWED         ${project}: ${lines.length} raising entr(ies) an override leaves to an ancestor, or unfilled`);
  for (const l of lines.slice(0, 6)) console.log(`                   ${l.slice(0, 220)}`);
  if (lines.length > 6) console.log(`                   ... ${lines.length - 6} more`);
}
if (invalidHir.length > 0) console.log(`  invalid HIR, so nothing to verify (outcomes records it): ${invalidHir.length} -- ${invalidHir.map((p) => p.split("/").pop()).sort().join(", ")}`);
for (const u of unmeasured.sort()) console.log(`  NOT MEASURED     ${u}`);
// Every NTS4009 is a dispatch C and LLVM perform without checking, so each
// shape must be classified: the JVM's alone by construction, live on C (with
// the fixture that shows it), or owned and not yet measured.
const unclassified = [...declines.keys()].filter((k) => !declinesKnown.has(k));
if (declines.size > 0) {
  const by = new Map();
  for (const k of declines.keys()) {
    const v = declinesKnown.get(k)?.verdict ?? "UNCLASSIFIED";
    by.set(v, (by.get(v) ?? 0) + 1);
  }
  console.log(`  JVM dispatch declines: ${declines.size} shape(s) -- ${[...by].map(([v, n]) => `${n} ${v}`).join(", ")}`);
  for (const k of [...declines.keys()].filter((k) => declinesKnown.get(k)?.verdict === "live-on-c")) console.log(`    live on C  ${k.slice(0, 110)} -- ${declinesKnown.get(k).why}`);
  for (const k of unclassified) console.log(`    UNCLASSIFIED  ${k.slice(0, 150)}  (${[...declines.get(k)].slice(0, 3).join(", ")})`);
}
// The shapes this corpus declined, for `--stale`. Only a full corpus records:
// a run over named projects saw a subset and cannot say what is absent.
if (named.length === 0) {
  const corpus = process.argv.includes("--outcomes") ? "outcomes" : "runtime";
  writeFileSync(seenRecord(corpus), JSON.stringify({ shapes: [...declines.keys()].sort(), incomplete: unmeasured.length > 0 }));
}
const ok = fresh.length === 0 && pinned.length === 0 && unresolved.length === 0 && shadowed.length === 0 && unmeasured.length === 0 && classes > 0 && unclassified.length === 0;
const pinsHeld = held.filter((f) => known.get(f.project).pin).length;
console.log(ok ? `  every module verifies, or is known not to (${held.length}, ${pinsHeld} pinned and holding); every JVM dispatch decline classified` : `  ${fresh.length} new failure(s), ${pinned.length} broken pin(s), ${unresolved.length} with unresolved refs, ${shadowed.length} with shadowed raising copies, ${unmeasured.length} not measured, ${unclassified.length} unclassified decline shape(s)`);
exitAfterOutput(ok ? 0 : 1);
