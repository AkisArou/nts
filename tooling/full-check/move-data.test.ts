import assert from "node:assert/strict";
import { existsSync, linkSync, lstatSync, mkdirSync, readFileSync, readdirSync, readlinkSync, renameSync, statSync,
  symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { testScratch } from "../gate/test-scratch.ts";
import { spawnTest } from "../gate/test-wait.ts";
import { writeWorkerPresence } from "../landing/pool-presence.ts";
import { scratchRepo } from "../landing/scratch-repo.ts";
import { attachedWorkers, checkCitations, checkLegacyPool, citations, copyPayload, directoryCounts, reportSurvey,
  scratchOmissions, verifyCopy } from "./move-data.ts";
import type { IssueScratchObservations } from "./issue-scratch.ts";

test("the survey reports three binds and a partial pool measurement without writing", t => {
  const root = testScratch(t, "move-data-survey");
  const cache = join(root, "cache"), data = join(root, "data"), pool = join(cache, "nts-pool");
  mkdirSync(data);
  for (const name of ["nts-full-check/tree", "nts-full-check/target", "nts-scratch/900", "nts-pool/1", "nts-pool/2"]) {
    const folder = join(cache, name);
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, "marker"), name);
  }
  const snapshot = () => readdirSync(root, { recursive: true, encoding: "utf8" }).sort().map(name => {
    const path = join(root, name), info = lstatSync(path);
    return [name, info.ino, info.mtimeMs, info.isFile() ? readFileSync(path, "utf8") : null];
  });
  const before = snapshot(), lines: string[] = [], calls: string[] = [];
  reportSurvey({
    cache, data, device: -1, target: join(root, "main/target"), mounts: [], targetUsers: "none", units: [
      "nts-full-check-gate.service", "nts-900-capture.timer", "signalbox@nts.service",
    ],
    trees: [{ path: join(pool, "1"), branch: "900", head: "" }, { path: join(pool, "2"), branch: null, head: "" }],
    df: "Filesystem Avail Target\nroot 100000 /\ndata 200000 " + data,
  }, () => ["900"], line => lines.push(line), args => {
    const path = args.at(-1)!;
    calls.push(path);
    if (path === join(pool, "1")) return { status: 1, stdout: "7\t" + path + "\0", stderr: "vanished: " + join(path, "gone") };
    return spawnTest("du", args, { encoding: "utf8" });
  });
  const output = lines.join("\n");
  assert.deepEqual(snapshot(), before);
  assert.deepEqual(calls.slice(0, 2), [join(pool, "1"), join(pool, "2")]);
  assert.match(output, /Unreadable while measuring .*nts-pool\/1: vanished: .*nts-pool\/1\/gone/);
  assert.match(output, /Scratch root: drain attached or unconfirmed pool workers: #900 at /);
  assert.match(output, /nts-900-capture\.timer \(active\)/);
  assert.match(output, /sweep omissions \d+ in 1 folders/);
  const binds = lines.filter(line => line.includes(" fstab:"));
  assert.equal(binds.length, 3);
  for (const bind of binds) assert.ok(bind.endsWith(` none bind,nofail,x-systemd.requires-mounts-for=${data} 0 0`));
  assert.ok(binds.some(line => line.includes(`fstab: ${data}/nts-scratch ${cache}/nts-scratch none bind,`)));
  assert.doesNotMatch(output, /fstab: .*nts-scratch\/900/);
});

test("rsync and the independent counts accept a verified copy and preserve links", t => {
  const root = testScratch(t, "move-data-links");
  const source = join(root, "source"), destination = join(root, "destination");
  mkdirSync(source);
  writeFileSync(join(source, "file"), "abc");
  linkSync(join(source, "file"), join(source, "hard"));
  symlinkSync("file", join(source, "sym"));
  copyPayload(source, destination);
  assert.deepEqual(verifyCopy(source, destination), { entries: 4n, bytes: 10n });
  assert.equal(statSync(join(destination, "file")).ino, statSync(join(destination, "hard")).ino);
  assert.equal(readlinkSync(join(destination, "sym")), "file");
});

const stamp = 1_000_000_000;

test("rsync and the independent counts verify FIFOs and sockets and refuse a missing one", t => {
  const root = testScratch(t, "move-data-specials");
  const source = join(root, "source"), destination = join(root, "destination");
  mkdirSync(source);
  const fifo = spawnTest("mkfifo", ["fifo"], { cwd: source, encoding: "utf8" });
  assert.equal(fifo.status, 0, fifo.stderr);
  // Use a relative Unix socket path so the gate's scratch depth does not affect bind().
  const socket = spawnTest(process.execPath, ["--input-type=module", "-e",
    'import {createServer} from "node:net"; createServer().listen("socket", () => process.exit(0));'],
  { cwd: source, encoding: "utf8" });
  assert.equal(socket.status, 0, socket.stderr);
  assert.ok(lstatSync(join(source, "socket")).isSocket());
  utimesSync(source, stamp, stamp);
  copyPayload(source, destination);
  assert.deepEqual(verifyCopy(source, destination), { entries: 3n, bytes: 0n });
  assert.ok(lstatSync(join(destination, "fifo")).isFIFO());
  assert.ok(lstatSync(join(destination, "socket")).isSocket());
  for (const name of ["fifo", "socket"]) {
    const path = join(destination, name), saved = join(root, name);
    renameSync(path, saved);
    utimesSync(destination, stamp, stamp);
    assert.throws(() => verifyCopy(source, destination), new RegExp("checksum verification differs:[\\s\\S]* " + name));
    renameSync(saved, path);
    utimesSync(destination, stamp, stamp);
  }
});

test("checksum verification refuses one changed byte with size and mtime preserved", t => {
  const root = testScratch(t, "move-data-checksum");
  const source = join(root, "source"), destination = join(root, "destination");
  mkdirSync(source);
  const original = join(source, "file"), staged = join(destination, "file");
  writeFileSync(original, "abc");
  utimesSync(original, stamp, stamp);
  copyPayload(source, destination);
  writeFileSync(staged, "abd");
  utimesSync(staged, stamp, stamp);
  assert.equal(statSync(staged).mtimeMs, statSync(original).mtimeMs);
  assert.deepEqual(directoryCounts(source), directoryCounts(destination));
  assert.throws(() => verifyCopy(source, destination), /checksum verification differs/);
});

test("the independent count refuses an extra zero-byte destination entry", t => {
  const root = testScratch(t, "move-data-extra");
  const source = join(root, "source"), destination = join(root, "destination");
  mkdirSync(source);
  utimesSync(source, stamp, stamp);
  copyPayload(source, destination);
  writeFileSync(join(destination, "extra"), "");
  utimesSync(destination, stamp, stamp);
  assert.throws(() => verifyCopy(source, destination), /byte\/entry verification differs/);
});

test("sweep judgments omit only eligible top-level folders from the verified scratch copy", t => {
  const root = testScratch(t, "move-data-sweep");
  const source = join(root, "source"), destination = join(root, "destination");
  const day = 86_400_000, now = Date.parse("2026-11-30T12:00:00Z");
  for (const name of ["900", "901", "902", "other", "other/900"]) {
    const path = join(source, name);
    mkdirSync(path, { recursive: true });
    utimesSync(path, (now - 10 * day) / 1000, (now - 10 * day) / 1000);
  }
  const observe: IssueScratchObservations = {
    main: () => new Map([["nts-scratch/901", "cited on main"]]),
    branches: () => new Map(),
    states: numbers => new Map(numbers.map(number => [number, { kind: "issue", open: false,
      closedAt: now - (number === 902 ? 1 : 5) * day, closer: null }])),
    reverted: () => null, verified: () => ({ contained: false }), assertUnused: () => {},
  };
  const omitted = scratchOmissions(source, { now, display: path => path, open: [], observe,
    openIssues: () => [], readOpenIssues: () => [] }).map(row => row.name);
  assert.deepEqual(omitted, ["900"]);
  copyPayload(source, destination, omitted);
  assert.deepEqual(verifyCopy(source, destination, omitted), { entries: 5n, bytes: 0n });
  assert.ok(existsSync(join(source, "900")));
  assert.ok(existsSync(join(destination, "other/900")));
  assert.ok(!existsSync(join(destination, "900")));
});

test("legacy pool slot symlinks and mount aliases are refused", t => {
  const cache = testScratch(t, "move-data-pool"), pool = join(cache, "nts-pool");
  mkdirSync(pool);
  assert.throws(() => checkLegacyPool(cache, [join(pool, "1")]), /mount at or below legacy pool/);
  symlinkSync(cache, join(pool, "1"));
  assert.throws(() => checkLegacyPool(cache, []), /legacy pool slot link 1/);
});

test("committed citations survive cutover and a newly missing artifact refuses", t => {
  const repo = scratchRepo(t, "move-data-citations"), cache = join(repo.dir, "cache");
  repo.git(["config", "grep.lineNumber", "true"]);
  repo.commit({ note: "See nts-scratch/900/artifact.txt and nts-901-scratch/gone.txt." }, "main citations");
  repo.git(["switch", "-c", "902"]);
  repo.commit({ "branch-note": "See nts-scratch/900/branch.txt." }, "branch citation");
  const folder = join(cache, "nts-scratch/900");
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, "artifact.txt"), "artifact");
  writeFileSync(join(folder, "branch.txt"), "branch artifact");
  const baseline = citations(repo.root, cache), receipt = join(repo.dir, "citations.json");
  assert.deepEqual(baseline, { paths: ["nts-901-scratch/gone.txt", "nts-scratch/900/artifact.txt", "nts-scratch/900/branch.txt"],
    missing: ["nts-901-scratch/gone.txt"] });
  writeFileSync(receipt, JSON.stringify(baseline));
  const original = join(cache, "nts-scratch"), backup = join(repo.dir, "backup");
  renameSync(original, backup);
  copyPayload(backup, original);
  checkCitations(repo.root, receipt, cache, line => assert.match(line, /0 newly missing/));
  renameSync(join(folder, "artifact.txt"), join(folder, "renamed"));
  assert.throws(() => checkCitations(repo.root, receipt, cache, () => {}), /scratch paths lost:\nnts-scratch\/900\/artifact\.txt/);
});

test("only a proven detached worker unblocks scratch while its checkout remains held", t => {
  const cache = testScratch(t, "move-data-presence"), path = join(cache, "1");
  mkdirSync(path);
  const held = [{ path, branch: "900-task", head: "" }];
  assert.deepEqual(attachedWorkers(held), [`#900 at ${path}`]);
  writeWorkerPresence(path, "900-task", "attached", 1);
  assert.deepEqual(attachedWorkers(held), [`#900 at ${path}`]);
  writeWorkerPresence(path, "900-task", "detached", 1);
  assert.deepEqual(attachedWorkers(held), []);
  assert.deepEqual(attachedWorkers([{ ...held[0]!, branch: "901-task" }]), [`#901 at ${path}`]);
});
