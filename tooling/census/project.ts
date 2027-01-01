import {cacheLocation} from '../gate/cache-capabilities.ts';
// The scratch project a Test262 file is compiled in, in one place.
//
// Two instruments need it — `test262.ts`, which compiles and records why a
// file is refused, and `run262.ts`, which builds and runs one. If each
// materialised its own project they would be two derivations of one fact, and
// the first time they disagreed the census and the run would be measuring
// different programs while reporting the same corpus.

import { createHash } from "node:crypto";
import { chmodSync, copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, normalize, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const harnessFiles=new Map<string,string>();
function harnessSource(asset:URL):string{
  const path=fileURLToPath(asset),source=readFileSync(path,'utf8');
  // Retain the exact bytes actually spliced by this loaded materializer.
  // The oracle adapter validates these facts before use and on every reuse.
  harnessFiles.set(path,createHash('sha256').update(source).digest('hex'));return source;
}
export function harnessObservations(){return [...harnessFiles].map(([path,value])=>({kind:'file' as const,path,value}));}

/** Relative to the repository whose cases are being measured or applied. */
export function harnessInputs(): string[] {
  return [fileURLToPath(import.meta.url), ...harnessFiles.keys()].map(path => relative(join(HERE, "../.."), path));
}

/** The lowerable stand-in for the harness entries every non-raw test receives. */
export const HARNESS = harnessSource(new URL('./harness.ts', import.meta.url));

/**
 * Top-level entries appended only for a test that names them, as test262
 * includes `doneprintHandle.js` only for an `async` test: `$DONOTEVALUATE`
 * (`sta.js`) and `$DONE` (`doneprintHandle.js`). Each file says why.
 */
const GLOBALS = [
  { names: /\$DONOTEVALUATE\b/, source: harnessSource(new URL('./harness-donotevaluate.ts', import.meta.url)) },
  { names: /\$DONE\b/, source: harnessSource(new URL('./harness-done.ts', import.meta.url)) },
];

/**
 * Members of `namespace assert` spliced in only for a test that calls them,
 * as test262 includes harness files per test: a member that refuses must not
 * reach a test that does not use it (`harness-throws.ts` records what that
 * cost). Each file says why it is one.
 */
const MEMBERS = [
  { calls: /\bassert\.throws\s*\(/, source: harnessSource(new URL('./harness-throws.ts', import.meta.url)) },
  { calls: /\bassert\.compareArray\s*\(/, source: harnessSource(new URL('./harness-compare-array.ts', import.meta.url)) },
];

/**
 * The `includes:` files the stand-in answers for, so they are not compiled
 * from test262's own source. `compareArray.js` is empty upstream -- its entry
 * moved into `assert.js` -- so it asks for nothing `MEMBERS` lacks. Every
 * other include is compiled as test262 wrote it (`materialise`).
 */
export const PROVIDED_INCLUDES = new Set(["compareArray.js"]);

/** Where test262's own harness files are, read verbatim for a test's `includes:`. */
const SUITE_HARNESS = join(HERE, "../../third_party/test262/harness");

/** A test's own includes are compiled beside it as `src/include-<name>`: before `main.js` in file order, after the stand-in. */
const INCLUDE_PREFIX = "src/include-";

/** Where `materialise` puts the stand-in and the test, relative to the workspace. */
export const HARNESS_FILE = "src/harness.ts";
export const TEST_FILE = "src/main.js";

/**
 * What the test file holds before the test's own first line: the strict
 * directive the initial lane injects, one line.
 */
const TEST_PRELUDE = '"use strict";\n';

/**
 * Every source a case's stand-in can be made of, and the layout it is placed
 * in, hashed: a row records it, so rows from two stand-ins -- or from one
 * stand-in laid out two ways -- are two runs even under one compiler. Derived
 * here, beside the list, so a member added is a member hashed.
 */
const LAYOUT = `${HARNESS_FILE} + ${INCLUDE_PREFIX}*.js verbatim + ${TEST_FILE} (allowJs, checkJs unset), test prelude ${JSON.stringify(TEST_PRELUDE)}, ./*_FIXTURE.js modules beside it and outside the roots, each a module; a "module" test is module code too`;
export const HARNESS_HASH = [LAYOUT, HARNESS, ...GLOBALS.map((g) => g.source), ...MEMBERS.map((m) => m.source)]
  .reduce((hash, source) => hash.update(source), createHash("sha256"))
  .digest("hex")
  .slice(0, 16);

/**
 * The language a case is written in: test262's JavaScript (`js`), or a
 * TypeScript conformance case (`ts`, `tests/typescript/`), which is strict
 * TypeScript and is checked as such -- the same harness, the same layout,
 * with the test in `src/main.ts`.
 */
export type Language = "js" | "ts";

/** Where a case of `language` is written. */
export function testFileOf(language: Language = "js") {
  return language === "ts" ? "src/main.ts" : TEST_FILE;
}

/**
 * The harness identity a record of `language` names. test262's is
 * [`HARNESS_HASH`] unchanged, so every existing record still matches; a
 * TypeScript record's adds its own layout, since its test is another file.
 */
export function harnessHashOf(language: Language = "js") {
  if (language === "js") return HARNESS_HASH;
  return createHash("sha256").update(HARNESS_HASH).update(testFileOf(language)).digest("hex").slice(0, 16);
}

/** The stand-in one test receives: `HARNESS`, the members it calls, and `$DONOTEVALUATE` if it names it. */
export function harnessFor(body) {
  const opening = "namespace assert {\n";
  if (!HARNESS.includes(opening)) throw new Error("harness.ts has no `namespace assert {` line to splice members into");
  const members = MEMBERS.filter((m) => m.calls.test(body)).map((m) => m.source).join("");
  const globals = GLOBALS.filter((g) => g.names.test(body)).map((g) => g.source).join("");
  return HARNESS.replace(opening, opening + members) + globals;
}

/** A test262 file's front matter, which the body a case compiles leaves out. */
export const FRONTMATTER = /\/\*---([\s\S]*?)---\*\//;

/**
 * A test262 file's `flags:`, flow-style (`flags: [async]`) or a block list
 * (`flags:\n  - async`), as the metadata parser reads both.
 */
export function flagsOf(source) {
  return frontmatterList(source, "flags");
}

/** A test262 file's `includes:`, flow-style or a block list, as `flagsOf` reads flags. */
export function includesOf(source) {
  return frontmatterList(source, "includes");
}

/** A case's `features:`, the concepts it exercises. */
export function featuresOf(source) {
  return frontmatterList(source, "features");
}

/**
 * A test262 file's `negative:` phase (`parse`, `resolution` or `runtime`), as
 * the metadata parser reads the mapping's indented `phase:` key, or
 * undefined for a case that must complete.
 */
export function negativePhaseOf(source: string): string | undefined {
  const meta = FRONTMATTER.exec(source)?.[1] ?? "";
  const mapping = /^negative:[ \t]*\r?\n((?:[ \t]+\S.*(?:\r?\n|$))+)/m.exec(meta)?.[1];
  return mapping === undefined ? undefined : /^[ \t]+phase:[ \t]*(\S+)/m.exec(mapping)?.[1];
}

/**
 * A list-valued front-matter key, in either YAML spelling test262 uses: flow
 * (`key: [a, b]`) or block (`key:` then `- a` lines).
 */
function frontmatterList(source: string, key: string): string[] {
  const meta = FRONTMATTER.exec(source)?.[1] ?? "";
  const flow = new RegExp(`^\\s*${key}:\\s*\\[([^\\]]*)\\]`, "m").exec(meta);
  if (flow?.[1] !== undefined) return flow[1].split(",").map((f) => f.trim()).filter(Boolean);
  const block = new RegExp(`^\\s*${key}:\\s*\\n((?:\\s*-\\s*\\S+\\s*\\n?)+)`, "m").exec(meta);
  return [...(block?.[1] ?? "").matchAll(/-\s*(\S+)/g)].map((m) => m[1]!);
}

/** The body of a test262 file: its source without the front matter. */
export const bodyOf = (source) => source.replace(FRONTMATTER, "");

/**
 * A scratch project, with its compiler options **inlined**.
 *
 * Not `extends`-ed: a copied fixture config's relative `extends` resolves to
 * nothing, silently, and the options vanish — which has already cost this
 * repository a probe that measured a different language than it meant to.
 */
export function workspace(dir, language: Language = "js") {
  // The workspace owns `src/`: a file a previous layout left there -- a
  // `main.ts` beside today's `main.js` -- is compiled with it, and declares
  // every name twice (TS2300).
  rmSync(join(dir, "src"), { recursive: true, force: true });
  mkdirSync(join(dir, "src"), { recursive: true });
  writeFileSync(
    join(dir, "tsconfig.json"),
    `${JSON.stringify(
      {
        compilerOptions: {
          target: "ESNext",
          module: "ESNext",
          moduleResolution: "bundler",
          allowImportingTsExtensions: true,
          strict: true,
          noEmit: true,
          // The test is JavaScript, compiled as JavaScript: the checker types
          // it and reports syntax and early errors, not TypeScript's type
          // errors. Its unannotated values reach lowering as `any`, which is
          // `docs/records/notebooks/any-unknown.md`'s "implicit values in unannotated JavaScript"
          // -- the population NeedsRepresentation serves. Compiled as `.ts` it
          // was 18,987 checker refusals, 2,818 of them syntax.
          //
          // **`checkJs` is left unset, and unset is not `false`.** TypeScript
          // treats a JavaScript file with no `checkJs` at all as *plain JS* and
          // still reports its early errors -- `let x; let x;` (TS2451), `eval`
          // assigned in strict code (TS1100). An explicit `false` turns those
          // off too: the first run of this layout accepted 2,951 negative-parse
          // tests the checker had rejected, every one a SyntaxError test262
          // requires.
          allowJs: true,
        },
        // **The roots are the harness, its includes and the test -- not every
        // file under src/.** A test's `_FIXTURE.js` modules are written beside
        // it and enter the program only by being imported, as test262 has it:
        // a fixture is a module the test loads, and one listed as a root would
        // be evaluated whether or not anything loads it, so "evaluated lazily,
        // once" could not be seen, and a test checking a fixture has not run
        // yet would pass for the wrong reason.
        include: [HARNESS_FILE, `${INCLUDE_PREFIX}*`, testFileOf(language)],
      },
      null,
      2,
    )}\n`,
  );
  return dir;
}

/**
 * One test, as global scripts: the stand-in in `HARNESS_FILE`, typed
 * TypeScript; each of the test's `includes:` as test262 wrote it, in
 * `src/include-<name>`; and the test in `TEST_FILE`, JavaScript as test262
 * wrote it. `body` is the file as read, front matter and all, which is where
 * its includes are named.
 *
 * Separate source units in one realm is test262's own model -- harness files
 * and the test "remain separate source units evaluated in one realm"
 * (`docs/conformance/test262.md`). None imports another: an `import` would
 * make them modules, which changes top-level `var` scoping and `this`. Each
 * carries the strict directive. An include is compiled verbatim rather than
 * stood in for: a stand-in is a second derivation of the harness, and an
 * include nts cannot compile then refuses, named and ranked, instead of
 * holding its test out of the census. Scripts run in file order, so an
 * include's top-level statements (`tcoHelper.js`'s `$MAX_ITERATIONS`) are
 * done before the test's first line.
 */
export function materialise(dir, body, origin?, language: Language = "js") {
  const src = join(dir, "src");
  for (const stale of readdirSync(src).filter((f) => `src/${f}`.startsWith(INCLUDE_PREFIX))) rmSync(join(src, stale));
  for (const stale of readdirSync(src, { recursive: true }).map(String).filter((f) => f.endsWith("_FIXTURE.js"))) rmSync(join(src, stale), { force: true });
  if (origin) {
    for (const [relative, source] of fixturesOf(origin, body)) {
      mkdirSync(dirname(join(src, relative)), { recursive: true });
      writeFileSync(join(src, relative), asModule(source));
    }
  }
  writeFileSync(join(dir, HARNESS_FILE), `"use strict";\n${harnessFor(body)}`);
  for (const include of includesOf(body).filter((name) => !PROVIDED_INCLUDES.has(name))) {
    // **An include can live in a subdirectory of harness/** (`sm/non262-*.js`,
    // staging's), and its name was written as a path under src/ whose directory
    // nothing made: every staging test including one was an
    // infrastructure-error, never measured, until 2026-10-02. Flattened into
    // the file name, it is one more `include-*` root like the rest.
    writeFileSync(join(dir, `${INCLUDE_PREFIX}${include.replaceAll("/", "--")}`), `"use strict";\n${bodyOf(readFileSync(join(SUITE_HARNESS, include), "utf8"))}`);
  }
  // A `module` test is module code (in the lane since 2026-10-02): parsed as
  // one even when it has no `import` or `export` -- its module-goal early
  // errors (`await` as a name, a duplicate export) are the point of many of
  // them -- so it is marked a module the way a fixture is.
  const test = `${TEST_PRELUDE}${body}`;
  writeFileSync(join(dir, testFileOf(language)), flagsOf(body).includes("module") ? asModule(test) : test);
}

/**
 * **A fixture is a module, whatever it contains.** test262 loads every
 * `_FIXTURE.js` as a module (INTERPRETING.md), but TypeScript decides from the
 * text: a file with no top-level `import` or `export` is a *script*, and a
 * script is no `import()` target. On 2026-10-02, 48 dynamic-import tests named
 * `./empty_FIXTURE.js` -- comments only -- and read "a dynamic `import()` of a
 * module this program does not contain". So such a fixture gets `export {};`
 * appended: the same program as a module, with no binding added. Not
 * `moduleDetection: "force"`, which would make the harness and the test
 * modules too, and change their script semantics.
 */
function asModule(source) {
  return /^\s*(import|export)\b/m.test(source) ? source : `${source}\nexport {};\n`;
}

/** A `./..._FIXTURE.js` specifier in a test or a fixture. */
const FIXTURE_REFERENCE = /(["'])(\.\/[^"'\n]*_FIXTURE\.js)\1/g;

/**
 * The fixture modules a test names, **transitively**, as relative path ->
 * source, the path relative to the test's own directory. test262 writes every
 * one `./`-relative (1,335 references, none `../`), and 120 of the dynamic-
 * import fixtures import another fixture, so a test's program is the closure,
 * not its own references. A reference whose file does not exist is left to
 * the compiler to report, as it would be for any program.
 */
export function fixturesOf(origin, body) {
  const found = new Map();
  const visit = (text, from) => {
    for (const m of text.matchAll(FIXTURE_REFERENCE)) {
      // **A fixture imported as text, bytes or JSON is not a JavaScript
      // module**, and compiling it as one parses data as code: on 2026-10-02
      // import-text's fixtures drew TS1005 and TS1434 as *positives*, which
      // withheld an evidence override and took 487 negative passes with it.
      // Such an import names no module of the program, and refuses as that.
      const after = text.slice(m.index + m[0].length, m.index + m[0].length + 80);
      if (/^\s*,?\s*(with|assert)\s*\{\s*type\s*:\s*["'](text|bytes|json)["']/.test(after)) continue;
      const relative = normalize(join(from, m[2]));
      if (relative.startsWith("..") || found.has(relative)) continue;
      const file = join(dirname(origin), relative);
      if (!existsSync(file)) continue;
      const source = readFileSync(file, "utf8");
      found.set(relative, source);
      visit(source, dirname(relative));
    }
  };
  visit(body, ".");
  return found;
}

/**
 * Where a diagnostic at `file:line` is: in the test (`line` then counted from
 * the test's own first line), in the stand-in, or elsewhere. One definition,
 * for every instrument that ranks causes: a cause in the stand-in is ours, and
 * ranked as the test's it would top every table.
 */
export function placeOf(file, line) {
  if (file.endsWith(TEST_FILE) || file.endsWith(testFileOf("ts"))) return { where: "body", line: line - TEST_PRELUDE.split("\n").length + 1 };
  if (file.endsWith(HARNESS_FILE) || file.includes(INCLUDE_PREFIX)) return { where: "harness" };
  return { where: "other" };
}

/**
 * The compiler, copied into `scratch` so a run measures one binary.
 *
 * Returns `{ path, fingerprint }`: run `path`, report `fingerprint`.
 *
 * A full slice is tens of minutes and `target/release/nts` is the path everyone
 * builds into, so an instrument reading it directly measures whatever binary
 * happened to be there when each file's turn came. A run here was killed after
 * 1742 rows for exactly that -- a `cargo build --release` landed partway
 * through, and the rows before and after it are two different compilers
 * reported as one number.
 *
 * Nothing in the output would have said so. A report names a compiler *path*,
 * and a path stays true while the thing behind it is replaced. The fingerprint
 * is the bytes, which is the part that cannot.
 */
export function pinCompiler(nts, scratch) {
  mkdirSync(scratch, { recursive: true });
  const path = join(scratch, "nts");
  copyFileSync(nts, path);
  chmodSync(path, 0o755);
  return {
    path,
    fingerprint: createHash("sha256").update(readFileSync(path)).digest("hex").slice(0, 16),
  };
}

/** One checker per corpus worker bounds concurrent frontend memory. */
export function environment() {
  return { ...process.env, NTS_CHECKERS: "1" };
}

const ROOT_MANIFEST = ".nts-case-root.json";
const ROOT_FORMAT = "nts-case-root-v1";
const HOUR = 3600_000;

function rootsBase(base?) {
  return resolve(base ?? cacheLocation('NTS_CENSUS_CASE_ROOTS',process.env,()=>join(process.env.XDG_CACHE_HOME || join(homedir(), ".cache"), "nts/case-roots")));
}

function canonicalFlags(flags) {
  if (!Array.isArray(flags) || flags.some((flag) => typeof flag !== "string")) throw new Error("case flags must be strings");
  return [...new Set(flags)].sort();
}

/** Relative paths and bytes only: neither the scratch path nor its timestamps name a case. */
function rootEntries(root) {
  const entries = [];
  const walk = (relative) => {
    const path = join(root, relative);
    const meta = lstatSync(path);
    if (meta.isSymbolicLink()) throw new Error(`case root rejects symlinks: ${relative}`);
    if (meta.isDirectory()) {
      for (const name of readdirSync(path)) {
        if (relative === "" && name === ROOT_MANIFEST) continue;
        walk(relative ? `${relative}/${name}` : name);
      }
    } else if (meta.isFile()) {
      const bytes = readFileSync(path);
      entries.push([relative, bytes.length, createHash("sha256").update(bytes).digest("hex")]);
    } else throw new Error(`case root requires regular files: ${relative}`);
  };
  walk("");
  return entries.sort((a, b) => Buffer.compare(Buffer.from(a[0]), Buffer.from(b[0])));
}

function rootKey(flags, entries) {
  return createHash("sha256").update(JSON.stringify([ROOT_FORMAT, flags, entries])).digest("hex");
}

function setTreeMode(path, readonly) {
  const meta = lstatSync(path);
  if (meta.isSymbolicLink()) return; // Cleanup never follows a rejected input's link.
  if (meta.isDirectory()) {
    if (!readonly) chmodSync(path, 0o700);
    for (const name of readdirSync(path)) setTreeMode(join(path, name), readonly);
    if (readonly) chmodSync(path, 0o555);
  } else if (meta.isFile()) chmodSync(path, readonly ? 0o444 : 0o600);
}

function removeRoot(path) {
  setTreeMode(path, false);
  rmSync(path, { recursive: true, force: true });
}

function verifiedRoot(root, key, expected?) {
  if (!lstatSync(root).isDirectory() || lstatSync(root).isSymbolicLink()) throw new Error("case winner is not a directory");
  const manifestPath = join(root, ROOT_MANIFEST);
  if (!lstatSync(manifestPath).isFile() || lstatSync(manifestPath).isSymbolicLink()) throw new Error("case manifest is not a regular file");
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  if (manifest.format !== ROOT_FORMAT || manifest.state !== "published" || manifest.key !== key) throw new Error("invalid case winner manifest");
  const flags = canonicalFlags(manifest.flags);
  const entries = rootEntries(root);
  if (rootKey(flags, entries) !== key || JSON.stringify(entries) !== JSON.stringify(manifest.entries)
      || (expected && JSON.stringify(manifest) !== JSON.stringify(expected))) throw new Error("case winner content differs from its manifest");
  return manifest;
}

function touchRoot(base, key, now = Date.now()) {
  const uses = join(base, "uses");
  mkdirSync(uses, { recursive: true });
  const path = join(uses, key);
  if (existsSync(path)) {
    if (now - lstatSync(path).mtimeMs < HOUR) return;
    utimesSync(path, new Date(now), new Date(now));
  } else writeFileSync(path, "");
}

/**
 * Publish one immutable input tree, shared across workers and backends.
 * The callback fills a fresh directory; outputs belong in an attempt directory
 * outside the returned root. Publication does no collection or directory sweep.
 */
export function caseRoot(materialise, { flags = [], base } = {}) {
  base = rootsBase(base);
  flags = canonicalFlags(flags);
  mkdirSync(base, { recursive: true });
  const temporary = mkdtempSync(join(base, ".tmp-"));
  const owner = JSON.stringify({ format: ROOT_FORMAT, state: "building" });
  writeFileSync(join(temporary, ROOT_MANIFEST), owner);
  try {
    materialise(temporary);
    const marker = join(temporary, ROOT_MANIFEST);
    if (!lstatSync(marker).isFile() || lstatSync(marker).isSymbolicLink() || readFileSync(marker, "utf8") !== owner) throw new Error(`${ROOT_MANIFEST} is reserved`);
    const entries = rootEntries(temporary);
    const key = rootKey(flags, entries);
    const manifest = { format: ROOT_FORMAT, state: "published", key, flags, entries };
    writeFileSync(marker, JSON.stringify(manifest));
    setTreeMode(temporary, true);
    const root = join(base, key);
    let created = true;
    if (existsSync(root)) {
      verifiedRoot(root, key, manifest);
      created = false;
    } else {
      try { renameSync(temporary, root); }
      catch (error) {
        if (error.code !== "EEXIST" && error.code !== "ENOTEMPTY") throw error;
        verifiedRoot(root, key, manifest);
        created = false;
      }
    }
    touchRoot(base, key);
    return { root, key, created };
  } finally {
    if (existsSync(temporary)) removeRoot(temporary);
  }
}

/** Explicit runner-start maintenance; only old, owned roots are eligible. */
export function collectCaseRoots({ base, now = Date.now(), maxAge = 7 * 86400_000 } = {}) {
  base = rootsBase(base);
  if (!Number.isFinite(now) || !Number.isFinite(maxAge) || maxAge < 0) throw new Error("invalid case-root collection age");
  if (!existsSync(base)) return { removed: 0 };
  let removed = 0;
  for (const name of readdirSync(base)) {
    const root = join(base, name);
    try {
      const meta = lstatSync(root);
      if (!meta.isDirectory() || meta.isSymbolicLink()) continue;
      if (/^[a-f0-9]{64}$/.test(name)) {
        const use = join(base, "uses", name);
        if (now - (existsSync(use) ? lstatSync(use).mtimeMs : meta.mtimeMs) <= maxAge) continue;
        verifiedRoot(root, name);
        removeRoot(root);
        rmSync(use, { force: true });
        removed++;
      } else if (name.startsWith(".tmp-") && now - meta.mtimeMs > maxAge) {
        const marker = join(root, ROOT_MANIFEST);
        if (lstatSync(marker).isSymbolicLink() || !lstatSync(marker).isFile()) continue;
        const manifest = JSON.parse(readFileSync(marker, "utf8"));
        if (manifest.format !== ROOT_FORMAT || !["building", "published"].includes(manifest.state)) continue;
        removeRoot(root);
        removed++;
      }
    } catch { /* Foreign, damaged or concurrently removed trees are retained. */ }
  }
  return { removed };
}

/**
 * The cases a run measures, out of what the selector found under its
 * directory: a deterministic sample, or the cases a record (`--recorded`) or a
 * path list (`--paths-from`) names, less what the backend never runs.
 *
 * A sample is ordered by each file's content hash, so two runs of one size
 * ask about the same files, spread across directories rather than the first N
 * of one of them.
 *
 * **A parse or resolution negative is judged before any backend runs**: the
 * frontend rejects it or the case is "accepted", whatever happens next. So it
 * runs on C alone; every other backend would pay the frontend to repeat C's
 * verdict. 4,049 of the 8,318 recorded language rows are such negatives.
 *
 * **An empty population is refused, never measured.** A record that names no
 * case the selection has -- a header-only file, or one written for another
 * directory -- would select nothing and then reconcile, since nothing it
 * names went missing: the one way a gate step could pass having checked
 * nothing, and the only floor a backend's step has is its record (all.sh's
 * test262_backend).
 */
export function populationOf(records, { sample = 0, backend = "c", named = null }) {
  let population = records;
  if (named !== null) {
    const wanted = new Set(
      named.text
        .split("\n")
        .filter((line) => line !== "" && !line.startsWith("#"))
        .map((line) => line.split("\t")[0]),
    );
    if (wanted.size === 0) return { refused: `${named.file} names no case: an empty record measures nothing` };
    population = records.filter((record) => wanted.has(record.path));
    if (population.length === 0) {
      return { refused: `none of the ${wanted.size} case(s) ${named.file} names is under this directory` };
    }
  }
  if (backend !== "c") {
    population = population.filter((record) => !record.negative || record.negative.phase === "runtime");
    if (population.length === 0) {
      return { refused: `nothing selected runs on ${backend}: every case is a negative the frontend judges` };
    }
  }
  if(sample>0)population=[...population].sort((a,b)=>a.source_hash.localeCompare(b.source_hash)).slice(0,sample);
  return { population };
}
