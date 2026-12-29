// node --test tooling/full-check/cleanup.test.ts
import assert from "node:assert/strict";
import { chmodSync, existsSync, lstatSync, mkdirSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test, type TestContext } from "node:test";
import { testScratch } from "../gate/test-scratch.ts";
import { cleanup, spellings, type Guards } from "./cleanup.ts";
import type { AgedRoot, Keep } from "./keep.ts";

const DAY = 86_400_000;
const RULE: AgedRoot = { kind: "aged", days: 14, names: "issue", why: "fixture", except: { keep: "evidence" } };

/** A cache of its own. No file's change time can be set back, so the pass runs in a supplied future. */
function fixture(t: TestContext, rule: AgedRoot = RULE) {
  const cache = testScratch(t, "cleanup"), root = join(cache, "nts-scratch");
  mkdirSync(root);
  const file = (path: string) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), "evidence");
    return join(root, path);
  };
  const guards: Guards = { issues: () => new Map([[7, 0], [8, null], [9, lstatSync(root).ctimeMs + 10 * DAY], [99, 0]]),
    fullCheck: () => "", citations: () => new Map(), copied: () => new Set(), worktrees: () => [], assertUnused: () => {} };
  const keep: Record<string, Keep> = { "nts-scratch": rule };
  return { cache, root, file, guards, there: (unit: string) => existsSync(join(root, unit)),
    run: (dryRun: boolean, days = 15, changed: Partial<Guards> = {}) =>
      cleanup(cache, keep, { ...guards, ...changed }, lstatSync(root).ctimeMs + days * DAY, dryRun) };
}

test("an aged folder goes whole, read-only files included; a dry run names it and removes nothing", t => {
  const f = fixture(t);
  const locked = dirname(f.file("7-old/locked/inner")), closed = dirname(f.file("7-old/closed/inner"));
  chmodSync(join(locked, "inner"), 0o444); chmodSync(locked, 0o555); chmodSync(closed, 0);
  assert.deepEqual(f.run(true, 13).removed, []);
  const planned = f.run(true);
  assert.match(planned.lines[0]!, /^would remove ~\/\.cache\/nts-scratch\/7-old: 0\.00 GiB, unchanged for 1[45] days \(rule nts-scratch: 14 days\)$/);
  assert.match(planned.lines.at(-1)!, /^dry run, nothing removed: would remove 1 folders/);
  assert.ok(f.there("7-old/locked/inner"));
  assert.deepEqual(f.run(false).removed.map(row => row.path), [join(f.root, "7-old")]);
  assert.equal(f.there("7-old"), false);
});

test("one recent change deep inside keeps the whole folder", t => {
  const f = fixture(t);
  f.file("7/old");
  const recent = f.file("7/a/b/recent"), later = new Date(lstatSync(f.root).ctimeMs + 10 * DAY);
  utimesSync(recent, later, later);
  assert.deepEqual(f.run(false).removed, []);
  assert.ok(f.there("7/old") && f.there("7/a/b/recent"));
});

test("a closed issue's build output goes a day after its last change, and the rest of its scratch stays", t => {
  const f = fixture(t, { ...RULE, output: { folder: "build", days: 1 } });
  // #8 is open and #99 closed; a folder no issue's number starts has no build output.
  for (const path of ["7/build/bin/program", "7/notes", "8/build/program", "99/build/recent", "99/a/build/program", "50/build/program", "run-20261201/build/program", "keep/build/program"]) f.file(path);
  const build = join(f.root, "7", "build"), later = new Date(lstatSync(f.root).ctimeMs + DAY);
  utimesSync(join(f.root, "99/build/recent"), later, later);
  const gone = (days: number, changed: Partial<Guards> = {}) => f.run(true, days, changed).removed.map(row => row.path);
  assert.deepEqual(gone(0.9), []);
  assert.deepEqual(gone(1.5), [build]);
  // With the whole folder aged out, its output is not counted apart.
  assert.deepEqual(gone(15).filter(path => path.startsWith(join(f.root, "7"))), [join(f.root, "7")]);
  assert.deepEqual(gone(1.5, { issues: () => new Map([[7, null], [8, null], [99, 0]]) }), [], "reopened");
  const used = f.run(false, 1.5, { assertUnused: () => { throw Error("pid 42 runs a program in it"); } });
  assert.deepEqual([used.removed, used.lines[0]], [[], "kept ~/.cache/nts-scratch/7/build: pid 42 runs a program in it"]);
  assert.deepEqual(gone(1.5, { citations: () => new Map([["#8", "nts-scratch/7/build/bin"]]) }), []);
  assert.deepEqual(gone(1.5, { citations: () => new Map([["#8", "nts-scratch/7/notes"]]) }), [build]);
  assert.match(f.run(false, 1.5).lines[0]!, /^removed ~\/\.cache\/nts-scratch\/7\/build: 0\.00 GiB, unchanged for 1 days \(rule nts-scratch: 1 days\)$/);
  assert.ok(f.there("7/notes") && !f.there("7/build") && f.there("8/build/program") && f.there("99/a/build/program"));
});

test("in a cache's root, a file read lately keeps its folder", t => {
  for (const reads of [true, undefined]) {
    const f = fixture(t, { kind: "aged", days: 14, ...reads && { reads }, why: "fixture" });
    f.file("unread/lib.a");
    const read = f.file("read/lib.a"), { mtime, ctimeMs } = lstatSync(read);
    utimesSync(read, new Date(ctimeMs + 10 * DAY), mtime);
    assert.deepEqual(f.run(false).removed.map(row => row.path), [...reads ? [] : [join(f.root, "read")], join(f.root, "unread")]);
  }
});

test("an open issue's folder, a recently closed one's, the keep folder and a worktree stay; a date is no issue", t => {
  const f = fixture(t);
  for (const unit of ["8", "8-more", "7-and-8", "9", "keep", "tree-7", "50", "run-20261201"]) f.file(`${unit}/file`);
  const { removed } = f.run(false, 15, { worktrees: () => [join(f.root, "tree-7", "checkout")] });
  assert.deepEqual(removed.map(row => row.path), [join(f.root, "run-20261201")]);
});

test("a pin or run the full check names stays, by its commit or its whole name", t => {
  const f = fixture(t, { kind: "aged", days: 14, names: "full-check", why: "fixture" });
  for (const unit of ["aaaaaaaaaaaa", "bbbbbbbbbbbb-t", "cccccccccccc", "core-run-1", "core-run-2"]) f.file(`${unit}/nts`);
  const { removed } = f.run(false, 15, { fullCheck: () => `${"a".repeat(40)} ${"b".repeat(40)} /runs/core-run-1/summary.json` });
  assert.deepEqual(removed.map(row => row.path.slice(f.root.length + 1)), ["cccccccccccc", "core-run-2"]);
});

test("a folder a live process uses stays, and its holder is named", t => {
  const f = fixture(t);
  f.file("7-used/file"); f.file("7-free/file");
  const result = f.run(false, 15, { assertUnused: path => { if (path.endsWith("used")) throw Error("pid 42 has its working directory there"); } });
  assert.deepEqual(result.removed.map(row => row.path), [join(f.root, "7-free")]);
  assert.ok(result.lines.includes("kept ~/.cache/nts-scratch/7-used: pid 42 has its working directory there"));
  assert.ok(f.there("7-used/file"));
});

test("a cited folder stays and is named, until keep/ holds the path that is cited", t => {
  const f = fixture(t);
  for (const path of ["7/a/log", "7/b/log", "7-more/log", "99/log"]) f.file(path);
  const run = (text: string, ...copied: string[]) => {
    const { removed, lines } = f.run(true, 15, { citations: () => new Map([["docs/page.md", text]]), copied: () => new Set(copied) });
    return [removed.map(row => row.path.slice(f.root.length + 1)).join(" "), lines.find(line => line.startsWith("kept "))];
  };
  const kept = (path: string) => ["7-more 99", `kept ~/.cache/nts-scratch/7: docs/page.md cites nts-scratch/${path}, which keep/index.tsv does not list`];
  const all = ["7 7-more 99", undefined];
  // The whole folder, a path in it, a list or a pattern of paths, and one that is not there.
  for (const text of ["~/.cache/nts-scratch/7: the logs.", "/mnt/nts-data/nts-scratch/7.", "nts-scratch/7/...", "nts-scratch/7/{a,b}/log", "`nts-scratch/7/*/log`", "nts-scratch/7/c/log"]) assert.deepEqual(run(text), kept("7"));
  assert.deepEqual(run("$HOME/.cache/nts-scratch/7/a/log."), kept("7/a/log"));
  // A copy of one cited path does not stand for another, nor for the whole folder.
  assert.deepEqual(run("nts-scratch/7/a/log nts-scratch/7/b/log", "nts-scratch/7/a"), kept("7/b/log"));
  assert.deepEqual(run("nts-scratch/7", "nts-scratch/7/a/log", "nts-scratch/7/b/log"), kept("7"));
  for (const text of ["nts-scratch/7/a/log", "nts-scratch/7/", "nts-scratch/7/..."]) assert.deepEqual(run(text, "nts-scratch/7"), all);
  for (const text of ["nts-scratch/77", "nts-scratch/7-other", "nts-scratch/7.tar.zst", "~/.cache/nts-scratch/keep/nts-scratch/7/a/log", "issue 7"]) assert.deepEqual(run(text), all);
});

test("a run is cited by its bare name, with or without its time", t => {
  const f = fixture(t, { kind: "aged", days: 14, why: "fixture" });
  const one = "wide-93bdc5ecd4bd-20261204T000758Z", two = "wide-93bdc5ecd4bd-20261205T000000Z", gate = "20261204T000758-42";
  for (const unit of [one, two, gate]) f.file(`${unit}/log`);
  const stays = (text: string) => {
    const gone = f.run(true, 15, { citations: () => new Map([["#1380", text]]) }).removed.map(row => row.path.slice(f.root.length + 1));
    return [one, two, gate].filter(unit => !gone.includes(unit));
  };
  assert.deepEqual(stays(`run ${one}, step 3`), [one]);
  assert.deepEqual(stays("run wide-93bdc5ecd4bd…"), [one, two]);
  assert.deepEqual(stays(`${gate}/summary.json`), [gate]);
  assert.deepEqual(stays(`core-${one} keep/nts-scratch/${one} at 93bdc5ecd4bd`), []);
});

test("a guard that cannot be read keeps everything in its root, by name", t => {
  const unread = () => { throw Error("GitHub is unreachable"); };
  for (const guard of ["issues", "worktrees", "citations", "copied"] as const) {
    const f = fixture(t);
    f.file("7/file"); f.file("notes/file");
    const result = f.run(false, 15, { [guard]: unread });
    assert.deepEqual([result.removed, result.complete], [[], false]);
    assert.ok(result.lines.includes("~/.cache/nts-scratch: nothing more removed: GitHub is unreachable"));
    assert.ok(f.there("7/file") && f.there("notes/file"));
  }
});

test("links are never followed, inside a folder, as a folder or as the root", t => {
  const f = fixture(t), outside = join(f.cache, "outside");
  mkdirSync(outside); writeFileSync(join(outside, "precious"), "x"); chmodSync(outside, 0o555);
  f.file("7/file");
  symlinkSync(outside, join(f.root, "7", "link"));
  symlinkSync(outside, join(f.root, "7-link"));
  assert.deepEqual(f.run(false).removed.map(row => row.path), [join(f.root, "7")]);
  assert.ok(existsSync(join(outside, "precious")) && f.there("7-link"));
  assert.equal(lstatSync(outside).mode & 0o777, 0o555);
  symlinkSync(outside, join(f.cache, "nts-pins"));
  const linked = cleanup(f.cache, { "nts-pins": RULE }, f.guards, Number.MAX_SAFE_INTEGER, false);
  assert.deepEqual([linked.removed, linked.complete], [[], false]);
  assert.match(linked.lines[0]!, /the root is a link/);
});

test("a stopped removal is finished by the next pass, and never by a dry run", t => {
  const f = fixture(t);
  f.file(".removing-7/file");
  f.run(true);
  assert.ok(f.there(".removing-7/file"));
  f.run(false);
  assert.equal(f.there(".removing-7"), false);
});

test("a folder is known by its path through every mount of its disk", t => {
  const f = fixture(t), path = dirname(f.file("7/file"));
  mkdirSync(join(f.cache, "elsewhere", "7"), { recursive: true });
  // The root stands for the data disk, which ~/.cache/nts-scratch is a bind mount of.
  assert.deepEqual(spellings(path, [f.root, join(f.cache, "elsewhere")]), [path]);
  symlinkSync(f.root, join(f.cache, "disk"));
  assert.deepEqual(spellings(path, [join(f.cache, "disk")]), [path, join(f.cache, "disk", "7")]);
});
