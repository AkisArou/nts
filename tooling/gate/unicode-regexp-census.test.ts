import {testEnvironment} from "./test-environment.ts";
import { test } from "node:test";
import { spawnTest } from "./test-wait.ts";
import { existsSync, mkdtempSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import assert from "node:assert/strict";

// Every property a RegExp literal can name under `u` (docs/foundations/
// unicode.md, stage 2) must accept exactly node's code points, under every
// spelling. The names come from the vendored UCD's alias files: each
// General_Category value alias alone and after `gc=` and
// `General_Category=`, each Script value alias after `sc=`, `Script=`,
// `scx=` and `Script_Extensions=`, and each binary property alias, kept
// where node accepts them, so node also decides which names exist. A probe
// per family holds a literal for each, searches a text of every code point
// with it and folds each match's end into a digest, a line per spelling;
// the compiled probe and node must print the same lines. Lone surrogates
// are each followed by `!`, so they stay lone rather than pairing with
// their neighbours.

const ROOT = join(import.meta.dirname, "..", "..");
const bin = process.env.NTS_BIN ?? join(ROOT, "target/nts-dev/nts");
const PROPERTY_ALIASES = new URL("../../compiler/unicode/data/ucd-17.0.0/PropertyAliases.txt", import.meta.url);
const VALUE_ALIASES = new URL("../../compiler/unicode/data/ucd-17.0.0/PropertyValueAliases.txt", import.meta.url);

function records(file: URL): string[][] {
  return readFileSync(file, "utf8").split("\n")
    .map((line) => line.replace(/#.*/, "").trim())
    .filter((line) => line !== "")
    .map((line) => line.split(";").map((field) => field.trim()));
}

function accepted(pattern: string): boolean {
  try {
    new RegExp(pattern, "u");
    return true;
  } catch {
    return false;
  }
}

/** Every alias of each value of `property`, as `[aliases]` per value. */
function values(property: string): string[][] {
  return records(VALUE_ALIASES)
    .filter((fields) => fields[0] === property)
    .map((fields) => fields.slice(1).filter((name) => name !== "n/a"));
}

/** Every spelling node accepts, by property family. */
function families(): Record<string, string[]> {
  const prefixed = (names: string[], prefixes: string[]) =>
    names.flatMap((name) => prefixes.map((prefix) => `\\p{${prefix}${name}}`));
  const gc = values("gc");
  const scripts = values("sc").flat();
  const all: Record<string, string[]> = {
    General_Category: [
      ...prefixed(gc.flat(), ["", "gc=", "General_Category="]),
      ...gc.map((names) => `\\P{${names[0]}}`),
    ],
    Script: prefixed(scripts, ["sc=", "Script="]),
    Script_Extensions: prefixed(scripts, ["scx=", "Script_Extensions="]),
    binary: [
      ...records(PROPERTY_ALIASES).flat().map((name) => `\\p{${name}}`),
      "\\p{Any}", "\\p{ASCII}", "\\p{Assigned}",
    ],
  };
  return Object.fromEntries(Object.entries(all).map(([family, escapes]) =>
    [family, [...new Set(escapes)].filter(accepted)]));
}

// Scripts of Unicode 16 and 17 that node accepts and the TypeScript
// checker's own property table does not yet name (TS1526), so a literal
// naming one does not typecheck (#1593: the vendored tsrs table lags, and a
// tsrs update owns it). Every spelling of them stays out of the probe and
// is checked apart. When that check goes red, move the scripts it names
// into the census and retire the check with the list.
const CHECKER_UNKNOWN_SCRIPTS = [
  "Beria_Erfe", "Garay", "Gurung_Khema", "Kirat_Rai", "Ol_Onal", "Sidetic",
  "Sunuwar", "Tai_Yo", "Todhri", "Tolong_Siki", "Tulu_Tigalari",
];
const CHECKER_UNKNOWN = new Set(values("sc")
  .filter((names) => names.some((name) => CHECKER_UNKNOWN_SCRIPTS.includes(name)))
  .flat()
  .flatMap((name) => ["sc=", "Script=", "scx=", "Script_Extensions="].map((prefix) => `\\p{${prefix}${name}}`)));

// Names node accepts that ECMA-262's tables do not list: V8's extensions.
// nts follows the specification, as TypeScript's checker does (TS1529), so
// they stay out of the probe and are checked apart; the list shrinks when
// node stops accepting one.
const NODE_ONLY = new Set(["\\p{WSpace}"]);

function probe(literals: string[], flags: string): string {
  const lines = literals.map((escape) =>
    `out.push(${JSON.stringify(escape)} + " " + (census(/${escape}/${flags}, text) >>> 0).toString(16));`);
  return `
function census(pattern: RegExp, text: string): number {
  let h = 0x811c9dc5 | 0;
  let count = 0;
  pattern.lastIndex = 0;
  while (pattern.test(text)) {
    h = Math.imul(h ^ pattern.lastIndex, 0x01000193);
    count++;
  }
  return Math.imul(h ^ count, 0x01000193);
}

// Built in a function: a module-scope string append is quadratic (#1591).
function everyCodePoint(): string {
  let text = "";
  for (let cp = 0; cp < 0x110000; cp++) {
    text += String.fromCodePoint(cp);
    if (cp >= 0xd800 && cp < 0xe000) text += "!";
  }
  return text;
}

const text = everyCodePoint();
const out: string[] = [];
${lines.join("\n")}
console.log(out.join("\\n"));
`;
}

function spawn(command: string, args: string[], cwd: string, what: string) {
  const ran = spawnTest(command, args, {
    cwd,
    encoding: "utf8",
    env: { ...testEnvironment(), NTS_CHECKERS: "1" },
  }, what);
  if (ran.error || ran.signal) {
    throw new Error(`not measured: ${what} ended by ${ran.signal ?? ran.error?.message}`);
  }
  return ran;
}

function run(command: string, args: string[], cwd: string, what: string): string {
  const ran = spawn(command, args, cwd, what);
  assert.equal(ran.status, 0, `${what} failed:\n${ran.stdout}\n${ran.stderr}`);
  return `${ran.stdout}`.trim();
}

function project(dir: string, source: string): string {
  mkdirSync(join(dir, "src"), { recursive: true });
  writeFileSync(join(dir, "tsconfig.json"), JSON.stringify({
    compilerOptions: { target: "ESNext", module: "ESNext", strict: true, noEmit: true },
    include: ["src"],
  }));
  writeFileSync(join(dir, "src/main.ts"), source);
  return join(dir, "tsconfig.json");
}

function census(family: string, literals: string[], flags = "gu"): void {
  assert.ok(existsSync(bin), `build nts or set NTS_BIN before running this test: ${bin}`);
  const source = probe(literals, flags);
  const dir = mkdtempSync(join(tmpdir(), "nts-regexp-census-"));
  try {
    writeFileSync(join(dir, "probe.ts"), source);
    const expected = run(process.execPath, [join(dir, "probe.ts")], dir, `node (RegExp census, ${family})`).split("\n");
    const config = project(join(dir, "census"), source);
    const out = join(dir, "out");
    run(bin, ["emit-c", config, "--out", out, "--rc", "--main"], dir, `nts emit-c (RegExp census, ${family})`);
    const sources = readdirSync(out).filter((name) => name.endsWith(".c")).sort()
      .map((name) => join(out, name));
    run("clang", ["-std=c11", "-O2", "-DNTS_PROVIDER_RC", `-I${out}`, ...sources, "-luv", "-lm", "-o", join(out, "run")], dir, `clang (RegExp census, ${family})`);
    const compiled = run(join(out, "run"), [], dir, `RegExp census, ${family}`).split("\n");
    assert.equal(compiled.length, literals.length);
    const differ = compiled.filter((line, index) => line !== expected[index]);
    assert.deepEqual(differ, [], `compiled sets under /${flags} differ from node in ${family}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("folded property escapes and their complements match node's code points", () => {
  const properties = ["Ll", "Lu", "Lt", "ASCII", "Changes_When_Casefolded", "Script=Greek"];
  const literals = properties.flatMap(property => [
    `\\p{${property}}`, `\\P{${property}}`, `[^\\p{${property}}]`,
  ]);
  census("folded Unicode properties", literals, "giu");
});

test("legacy and Unicode folded classes match node's code units and code points", () => {
  const classes = ["[a-z]", "[^a-z]", "[Σσςİıßẞ]", "\\w", "\\W", "[\\Wk]", "[^\\Wk]"];
  census("legacy folded classes", classes, "gi");
  census("Unicode folded classes", [...classes, "[𐐀-𐐧]"], "giu");
});

const FAMILIES = families();
// The fewest spellings each family can have and still hold its source:
// General_Category's values thrice, every script twice, ECMA-262's binary
// properties.
const LEAST: Record<string, number> = { General_Category: 150, Script: 300, Script_Extensions: 300, binary: 90 };

for (const [family, escapes] of Object.entries(FAMILIES)) {
  test(`every ${family} property escape matches node's code points`, () => {
    const literals = escapes.filter((escape) => !CHECKER_UNKNOWN.has(escape) && !NODE_ONLY.has(escape));
    assert.ok(literals.length >= LEAST[family]!, `only ${literals.length} ${family} escapes`);
    census(family, literals);
  });
}

test("the listed names node accepts are still outside the census", () => {
  const all = new Set(Object.values(FAMILIES).flat());
  assert.deepEqual([...CHECKER_UNKNOWN].filter((escape) => !all.has(escape)), [], "node no longer accepts a listed script");
  assert.deepEqual([...NODE_ONLY].filter((escape) => !all.has(escape)), [],
    "node no longer accepts a name ECMA-262 does not list: remove it from NODE_ONLY");
});

test("the checker still refuses the listed names", () => {
  assert.ok(existsSync(bin), `build nts or set NTS_BIN before running this test: ${bin}`);
  const dir = mkdtempSync(join(tmpdir(), "nts-regexp-unknown-"));
  try {
    const listed = [...CHECKER_UNKNOWN, ...NODE_ONLY];
    const lines = listed.map((escape, index) => `export const p${index} = /${escape}/u;`);
    const config = project(dir, lines.join("\n") + "\n");
    const ran = spawn(bin, ["emit-c", config, "--out", join(dir, "out")], dir, "nts emit-c (unknown names)");
    const refused = new Map([...`${ran.stderr}`.matchAll(/main\.ts:(\d+):\d+: (TS\d+)/g)]
      .map((match) => [listed[Number(match[1]) - 1]!, match[2]!]));
    assert.deepEqual([...CHECKER_UNKNOWN].filter((escape) => refused.get(escape) !== "TS1526"), [],
      "the frontend now accepts these scripts (#1593): remove them from CHECKER_UNKNOWN_SCRIPTS so the census covers them");
    assert.deepEqual([...NODE_ONLY].filter((escape) => refused.get(escape) !== "TS1529"), [],
      "the frontend now accepts a name ECMA-262 does not list");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
