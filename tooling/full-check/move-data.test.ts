import assert from "node:assert/strict";
import { chmodSync, existsSync, linkSync, lstatSync, mkdirSync, readFileSync, readdirSync, readlinkSync, renameSync, statSync,
  symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { DISK_TRASH, reclaimDisk, type ReclaimOptions } from "../gate/disk-reclamation.ts";
import { GateResource } from "../gate/gate-resource.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { ownMemory } from "../gate/test-memory.ts";
import { testScratch } from "../gate/test-scratch.ts";
import { spawnTest } from "../gate/test-wait.ts";
import { writeWorkerPresence } from "../landing/pool-presence.ts";
import { scratchRepo } from "../landing/scratch-repo.ts";
import { assertQuiescentUnits, attachedWorkers, checkCitations, checkLegacyPool, citations, copyPayload, directoryCounts, reportSurvey,
  scratchOmissions, seedData, stageData, verifyCopy } from "./move-data.ts";
import type { IssueScratchObservations } from "./issue-scratch.ts";
import { layout } from "./layout.ts";
import { pinnedGate } from "./measure.ts";

const countWriters = [
  "nts-full-check-count-maintenance.service",
  "nts-full-check-count-maintenance-dispatch.service",
  "nts-full-check-upkeep-leftovers.service",
];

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
      "nts-full-check-gate.service", "nts-900-capture.timer", "signalbox@nts.service", ...countWriters,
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
  const scratchPlan = output.split("Scratch root: stop these exact units if active:\n")[1]!.split("Scratch root: drain")[0]!;
  for (const writer of countWriters) assert.ok(scratchPlan.includes(`  ${writer} (active)`), scratchPlan);
  assert.match(output, /nts-900-capture\.timer \(active\)/);
  assert.match(output, /sweep omissions \d+ in 1 folders/);
  assert.match(output, /Scratch copy: 1 entries to seed after sweep omissions/);
  assert.match(output, /seed while writers run with --seed 'nts-scratch'/);
  const binds = lines.filter(line => line.includes(" fstab:"));
  assert.equal(binds.length, 3);
  for (const bind of binds) assert.ok(bind.endsWith(` none bind,nofail,x-systemd.requires-mounts-for=${data} 0 0`));
  assert.ok(binds.some(line => line.includes(`fstab: ${data}/nts-scratch ${cache}/nts-scratch none bind,`)));
  assert.doesNotMatch(output, /fstab: .*nts-scratch\/900/);
});

test("scratch cutover refuses every active count maintenance lifetime, even without a scratch user", () => {
  const independent = ["nts-full-check.service", "nts-full-check-gate.service"];
  assert.doesNotThrow(() => assertQuiescentUnits(independent, true));
  for (const writer of countWriters)
    assert.throws(() => assertQuiescentUnits([...independent, writer], true), { message: "quiesce these units first: " + writer });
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

function stageFixture(t: TestContext, path: "nts-full-check/tree" | "nts-full-check/target") {
  const repo = scratchRepo(t, "move-data-stage"), cache = join(repo.dir, "cache"), data = join(repo.dir, "data");
  const commit = repo.commit({ "Cargo.toml": "[workspace]\n" }, "build policy");
  const paths = layout(cache), source = join(cache, path);
  const target = source === paths.tree ? join(source, "target") : source;
  const backup = join(repo.dir, "backup"), destination = join(data, path), sibling = source + ".move-data-backup";
  const pool = join(repo.dir, "pool"), debug = join(target, "debug"), artifact = join(debug, "artifact");
  for (const directory of [paths.tree, data, pool]) mkdirSync(directory, { recursive: true });
  const populate = () => {
    mkdirSync(debug, { recursive: true });
    writeFileSync(artifact, "obsolete output");
  };
  populate();
  const host = hostObservations(ownMemory(join(repo.dir, "observations")));
  const reclaim: ReclaimOptions = {
    pool: { dir: pool, git: { root: repo.root, env: repo.env } }, host,
    services: [{ tree: paths.tree, target, service: true }],
    watermarks: { lowBytes: 1, highBytes: 2 }, freeBytes: () => 0, protectedRoots: () => [], ownership: () => {},
  };
  const request = { path, cache, data, device: statSync(data).dev, backup };
  const guards = { quiescent: () => {}, assertUnused: () => {}, omissions: () => [] };
  return { repo, commit, paths, source, target, destination, backup, sibling, debug, artifact, reclaim, request, guards, populate };
}

for (const path of ["nts-full-check/tree", "nts-full-check/target"] as const) {
  test(`staging ${path} excludes the reclaimer and full-check writer through cutover`, t => {
    const f = stageFixture(t, path);
    const unheld = reclaimDisk(f.reclaim);
    assert.deepEqual(unheld.removed.map(row => row.root), [f.debug], JSON.stringify(unheld));
    assert.equal(existsSync(f.artifact), false);
    f.populate();
    const inode = statSync(f.source).ino;
    const nodeInstallations = join(f.repo.dir, "node-installations");
    const nodeBin = join(nodeInstallations, process.versions.node, "bin");
    mkdirSync(nodeBin, { recursive: true });
    symlinkSync(process.execPath, join(nodeBin, "node"));
    const gate = pinnedGate(f.paths, f.repo.root, () => {}, {
      nodeInstallations, env: f.repo.env, pin: () => process.versions.node, host: f.reclaim.host,
    });
    const assertRetained = () => {
      const held = reclaimDisk(f.reclaim);
      assert.deepEqual(held.removed, []);
      assert.ok(held.kept.some(row => row.root === f.debug && row.reason === "tree resource lock is held"), JSON.stringify(held));
      assert.equal(readFileSync(f.artifact, "utf8"), "obsolete output");
    };
    const observed: string[] = [];
    const result = stageData(f.request, f.guards, run => (tool, args) => {
      const output = run(tool, args);
      if (tool === "rsync" && args.includes("--fsync")) {
        observed.push("copy");
        assertRetained();
        assert.throws(() => gate.steps(f.commit), { message: "full-check gate tree is in use: " + f.paths.tree });
      } else if (tool === "rsync") {
        observed.push("verify");
        assertRetained();
      } else if (args.includes("--exchange")) {
        observed.push("exchange");
        assert.equal(statSync(f.source).mode & 0o777, 0);
        const movedTarget = path === "nts-full-check/tree" ? join(f.sibling, "target") : f.sibling;
        const held = reclaimDisk({ ...f.reclaim,
          services: [...f.reclaim.services, { tree: f.paths.tree, target: movedTarget, service: true }],
        });
        assert.deepEqual(held.removed, []);
        assert.ok(held.kept.some(row => row.root === join(movedTarget, "debug") &&
          row.reason === "tree resource lock is held"), JSON.stringify(held));
        assert.equal(readFileSync(join(movedTarget, "debug/artifact"), "utf8"), "obsolete output");
      }
      return output;
    });
    try {
      assert.deepEqual(observed, ["copy", "verify", "exchange"]);
      assert.deepEqual(result.counts, verifyCopy(f.backup, f.destination));
      assert.equal(statSync(f.backup).ino, inode);
      assert.equal(statSync(f.source).mode & 0o777, 0);
      assert.equal(existsSync(f.sibling), false);
    } finally { chmodSync(f.source, 0o700); }
    assert.deepEqual(readdirSync(f.source), []);
    const released = GateResource.tryAcquire(f.paths.tree + ".lock");
    assert.ok(released);
    released.close();
  });
}

test("staging refuses an active detached trash drain by path before copying", t => {
  const f = stageFixture(t, "nts-full-check/tree");
  // A different mount ID on the same device places the reclaimer's trash
  // beside the profile, inside the tree the owner is about to stage.
  const disk = (path: string) => {
    const mount = path === f.paths.home || path.startsWith(f.paths.home + "/") ? f.paths.home : "/";
    return { ...f.reclaim.host.disk(path), mount,
      mountIdentity: { id: mount === "/" ? "1" : "2", device: "0:1", aliases: ["/", f.paths.home], descendants: [] } };
  };
  const trash = join(f.target, DISK_TRASH);
  let attempted = false;
  const report = reclaimDisk({ ...f.reclaim, host: { ...f.reclaim.host, disk },
    removePayload(payload, _kind, remove) {
      assert.ok(payload.startsWith(trash + "/"));
      assert.throws(() => stageData(f.request, f.guards), { message: "pending disk reclamation trash: " + trash });
      assert.equal(existsSync(f.destination), false);
      assert.equal(existsSync(f.backup), false);
      attempted = true;
      remove();
    },
  });
  assert.ok(attempted, JSON.stringify(report));
  assert.deepEqual(report.removed.map(row => row.root), [f.debug], JSON.stringify(report));
});

test("a partial destination is named and retained on retry", t => {
  const f = stageFixture(t, "nts-full-check/target");
  mkdirSync(f.destination, { recursive: true });
  const partial = join(f.destination, "partial");
  writeFileSync(partial, "keep");
  const error = { message: "staging destination already exists: " + f.destination + ". Move it aside before retrying." };
  assert.throws(() => stageData(f.request, f.guards), error);
  assert.throws(() => copyPayload(f.source, f.destination), error);
  assert.equal(readFileSync(partial, "utf8"), "keep");
  assert.ok(existsSync(f.artifact));
  assert.equal(existsSync(f.backup), false);
});

test("failed verification leaves the original inode in place and the stage available for inspection", t => {
  const f = stageFixture(t, "nts-full-check/target");
  const inode = statSync(f.source).ino;
  const staged = join(f.destination, "debug/artifact");
  assert.throws(() => stageData(f.request, f.guards, run => (tool, args) => {
    const output = run(tool, args);
    if (tool === "rsync" && args.includes("--fsync")) writeFileSync(staged, "damaged output!");
    return output;
  }), /checksum verification differs/);
  assert.equal(readFileSync(staged, "utf8"), "damaged output!");
  assert.equal(statSync(f.source).ino, inode);
  assert.equal(readFileSync(f.artifact, "utf8"), "obsolete output");
  assert.equal(existsSync(f.backup), false);
});

test("an existing cutover sibling is refused by name and preserved", t => {
  const f = stageFixture(t, "nts-full-check/tree");
  mkdirSync(f.sibling);
  const held = join(f.sibling, "original-data");
  writeFileSync(held, "keep");
  assert.throws(() => stageData(f.request, f.guards), { message: "unfinished move at " + f.sibling });
  assert.equal(readFileSync(held, "utf8"), "keep");
  assert.equal(existsSync(f.destination), false);
  assert.equal(existsSync(f.backup), false);
});

test("a late backup collision restores the original without replacing the backup", t => {
  const f = stageFixture(t, "nts-full-check/target");
  const inode = statSync(f.source).ino;
  assert.throws(() => stageData(f.request, f.guards, run => (tool, args) => {
    if (tool === "mv" && args.includes("--update=none-fail")) mkdirSync(f.backup);
    return run(tool, args);
  }), (error: unknown) => error instanceof Error && error.message.includes(f.backup));
  assert.equal(statSync(f.source).ino, inode);
  assert.equal(readFileSync(f.artifact, "utf8"), "obsolete output");
  assert.deepEqual(readdirSync(f.backup), []);
  assert.equal(existsSync(f.sibling), false);
  assert.deepEqual(verifyCopy(f.source, f.destination), { entries: 3n, bytes: 15n });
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

function scratchStageFixture(t: TestContext) {
  const root = testScratch(t, "move-data-scratch-stage");
  const path = "nts-scratch", cache = join(root, "cache"), data = join(root, "data");
  const source = join(cache, path), destination = join(data, path), backup = join(root, "backup");
  mkdirSync(source, { recursive: true });
  mkdirSync(data);
  const request = { path, cache, data, device: statSync(data).dev, backup };
  const guards = { quiescent: () => {}, assertUnused: () => {}, omissions: () => [] };
  return { root, data, source, destination, backup, request, guards };
}

test("scratch seed and stage preserve byte names and agree with rsync's counts and hard links", t => {
  const f = scratchStageFixture(t);
  const topDir = Buffer.from("1\xff", "latin1");
  const top = Buffer.concat([topDir, Buffer.from("/file")]);
  const dir = Buffer.concat([topDir, Buffer.from("/tree-\xe2(\xa1", "latin1")]);
  const nested = Buffer.concat([dir, Buffer.from("/file-\xed\xa0\x80", "latin1")]);
  const unicodeDir = Buffer.from("2\u00e9");
  const unicode = Buffer.concat([unicodeDir, Buffer.from("/file")]);
  const bytePath = (root: string, name: Buffer) => Buffer.concat([Buffer.from(root + "/"), name]);
  mkdirSync(bytePath(f.source, dir), { recursive: true });
  mkdirSync(bytePath(f.source, unicodeDir));
  writeFileSync(bytePath(f.source, top), "abc");
  linkSync(bytePath(f.source, top), bytePath(f.source, nested));
  writeFileSync(bytePath(f.source, unicode), "defg");

  const omissions = () => scratchOmissions(f.source, {
    now: 0, display: path => path, open: [], openIssues: () => [], readOpenIssues: () => [],
  }, line => assert.match(line, /0 numbered directories/)).map(row => row.name);
  assert.deepEqual(omissions(), []);
  const empty = join(f.root, "empty");
  mkdirSync(empty);
  const rsync = spawnTest("rsync", ["-aHAXSx", "--dry-run", "--stats", "--itemize-changes", "--out-format=%i %n%L",
    "--", f.source + "/", empty + "/"], { encoding: "utf8" });
  assert.equal(rsync.status, 0, rsync.stderr);
  const files = /^Number of files: (\d+)/m.exec(rsync.stdout);
  const size = /^Total file size: (\d+) bytes$/m.exec(rsync.stdout);
  assert.ok(files && size, rsync.stdout);
  const counts = { entries: BigInt(files[1]!), bytes: BigInt(size[1]!) };
  // The itemized report renders invalid bytes as octal sequences.
  const rsyncLinks = rsync.stdout.split("\n").filter(line => line.startsWith("hf")).map(line =>
    line.slice(line.indexOf(" ") + 1).split(" => ").map(path =>
      Buffer.from(path.replace(/\\#([0-7]{3})/g, (_, octal: string) => String.fromCharCode(parseInt(octal, 8))), "latin1"))
      .sort(Buffer.compare));
  assert.deepEqual(rsyncLinks, [[top, nested]]);

  seedData(f.request, omissions);
  for (const [name, content] of [[top, "abc"], [nested, "abc"], [unicode, "defg"]] as const)
    assert.equal(readFileSync(bytePath(f.destination, name), "utf8"), content);

  const staged = stageData(f.request, { ...f.guards, omissions });
  chmodSync(f.source, 0o700);
  assert.deepEqual(staged.counts, counts);
  const links = new Map<bigint, Buffer[]>();
  assert.deepEqual(directoryCounts(f.destination, [], links), counts);
  assert.deepEqual([...links.values()].map(names => names.sort(Buffer.compare)), rsyncLinks);
  assert.deepEqual(verifyCopy(f.backup, f.destination), counts);
});

test("a live seed leaves the origin intact and the quiet delta reconciles additions, edits and deletions", t => {
  const f = scratchStageFixture(t);
  const original = join(f.source, "edit");
  const removed = join(f.source, "removed");
  writeFileSync(original, "old");
  utimesSync(original, stamp, stamp);
  writeFileSync(removed, "remove");
  const before = statSync(f.source, { bigint: true });
  const phases: string[] = [];
  seedData(f.request, f.guards.omissions, run => (tool, args, codes) => {
    phases.push(tool);
    if (tool === "rsync") {
      assert.deepEqual(codes, [0, 24]);
      assert.ok(!args.includes("--fsync"));
      assert.throws(() => stageData(f.request, f.guards), /another scratch move holds the destination parent/);
    }
    return run(tool, args, codes);
  });
  const after = statSync(f.source, { bigint: true });
  assert.deepEqual([after.dev, after.ino, after.mtimeNs, after.ctimeNs], [before.dev, before.ino, before.mtimeNs, before.ctimeNs]);
  assert.deepEqual(readdirSync(f.source).sort(), ["edit", "removed"]);
  assert.deepEqual(readdirSync(f.destination).sort(), ["edit", "removed"]);
  assert.equal(readFileSync(original, "utf8"), "old");
  assert.equal(readFileSync(removed, "utf8"), "remove");
  assert.equal(existsSync(f.backup), false);
  const marker = JSON.parse(readFileSync(f.destination + ".move-data-seed", "utf8")) as { source: { path: string } };
  assert.equal(marker.source.path, f.source);

  writeFileSync(original, "new");
  utimesSync(original, stamp, stamp);
  writeFileSync(join(f.source, "added"), "add");
  renameSync(removed, join(f.root, "removed"));
  const result = stageData(f.request, f.guards, run => (tool, args, codes) => {
    if (tool === "rsync") {
      phases.push(args.includes("--dry-run") ? "verify" : "delta");
      assert.ok(args.includes("--checksum"));
      if (!args.includes("--dry-run")) {
        assert.ok(args.includes("--delete"));
        assert.ok(!args.includes("--fsync"));
      }
    } else phases.push(tool);
    return run(tool, args, codes);
  });
  chmodSync(f.source, 0o700);
  assert.deepEqual(phases, ["rsync", "sync", "delta", "sync", "verify", "mv", "mv"]);
  assert.deepEqual(result.counts, { entries: 3n, bytes: 6n });
  assert.equal(readFileSync(join(f.destination, "edit"), "utf8"), "new");
  assert.equal(readFileSync(join(f.destination, "added"), "utf8"), "add");
  assert.equal(existsSync(join(f.destination, "removed")), false);
  assert.equal(statSync(f.backup, { bigint: true }).ino, before.ino);
});

test("seed refuses a destination inside its origin before writing anything", t => {
  const f = scratchStageFixture(t);
  assert.throws(() => seedData({ ...f.request, data: f.source }, f.guards.omissions), /must be disjoint/);
  assert.deepEqual(readdirSync(f.source), []);
});

test("scratch stage refuses an unmarked destination and a seed for a replaced directory", t => {
  const f = scratchStageFixture(t);
  mkdirSync(f.destination);
  const unrelated = join(f.root, "unrelated");
  writeFileSync(join(f.destination, "partial"), "retain");
  assert.throws(() => stageData(f.request, f.guards), /staging destination already exists/);
  assert.equal(readFileSync(join(f.destination, "partial"), "utf8"), "retain");
  renameSync(f.destination, unrelated);
  seedData(f.request, f.guards.omissions);
  renameSync(f.destination, join(f.root, "moved-seed"));
  renameSync(unrelated, f.destination);
  assert.throws(() => stageData(f.request, f.guards), /scratch seed marker does not match/);
  assert.equal(readFileSync(join(f.destination, "partial"), "utf8"), "retain");
  assert.equal(existsSync(f.backup), false);
});

test("scratch stage refuses a seed for a replaced origin", t => {
  const f = scratchStageFixture(t);
  seedData(f.request, f.guards.omissions);
  renameSync(f.source, join(f.root, "moved-origin"));
  mkdirSync(f.source);
  assert.throws(() => stageData(f.request, f.guards), /scratch seed marker does not match/);
  assert.equal(existsSync(f.backup), false);
});

test("a vanished entry is tolerated in seed and status 24 refuses the quiet delta", t => {
  const f = scratchStageFixture(t);
  const simulatedExit24: Parameters<typeof seedData>[2] = run => (tool, args, codes = [0]) => {
    const output = run(tool, args);
    if (tool === "rsync" && !codes.includes(24)) throw Error("rsync: simulated status 24");
    return output;
  };
  seedData(f.request, f.guards.omissions, simulatedExit24);
  assert.throws(() => stageData(f.request, f.guards, simulatedExit24), /rsync: simulated status 24/);
  assert.equal(existsSync(f.backup), false);
});

test("checksum verification refuses a single corruption after the quiet delta", t => {
  const f = scratchStageFixture(t);
  const original = join(f.source, "file"), staged = join(f.destination, "file");
  writeFileSync(original, "abc");
  utimesSync(original, stamp, stamp);
  seedData(f.request, f.guards.omissions);
  let transfers = 0;
  assert.throws(() => stageData(f.request, f.guards, run => (tool, args, codes) => {
    const output = run(tool, args, codes);
    if (tool === "rsync" && !args.includes("--dry-run") && ++transfers === 1) {
      writeFileSync(staged, "abd");
      utimesSync(staged, stamp, stamp);
    }
    return output;
  }), /checksum verification differs/);
  assert.equal(transfers, 1);
  assert.equal(statSync(staged).mtimeMs, statSync(original).mtimeMs);
  assert.deepEqual(directoryCounts(f.source), directoryCounts(f.destination));
  assert.equal(readFileSync(original, "utf8"), "abc");
  assert.equal(readFileSync(staged, "utf8"), "abd");
  assert.equal(existsSync(f.backup), false);
});

test("scratch stage refuses an extra hard link left over from the seed", t => {
  const f = scratchStageFixture(t);
  const original = join(f.source, "file"), linked = join(f.source, "linked");
  writeFileSync(original, "abc");
  utimesSync(original, stamp, stamp);
  linkSync(original, linked);
  seedData(f.request, f.guards.omissions);
  renameSync(linked, join(f.root, "old-link"));
  writeFileSync(linked, "abc");
  utimesSync(linked, stamp, stamp);
  assert.throws(() => stageData(f.request, f.guards), /hard-link verification differs/);
  assert.equal(existsSync(f.backup), false);
});

test("sweep judgments omit only eligible top-level folders from the verified scratch copy", t => {
  const root = testScratch(t, "move-data-sweep");
  const cache = join(root, "cache"), data = join(root, "data"), path = "nts-scratch";
  const source = join(cache, path), destination = join(data, path), backup = join(root, "backup");
  mkdirSync(data);
  const day = 86_400_000, now = Date.parse("2026-11-30T12:00:00Z");
  const settled = (now - 10 * day) / 1000;
  for (const name of ["900", "901", "902", "other", "other/900"]) {
    const path = join(source, name);
    mkdirSync(path, { recursive: true });
    if (name === "900") {
      const payload = join(path, "payload");
      writeFileSync(payload, "payload");
      utimesSync(payload, settled, settled);
    }
    utimesSync(path, settled, settled);
  }
  const observe: IssueScratchObservations = {
    main: () => new Map([["nts-scratch/901", { why: "cited on main", texts: () => [] }]]),
    branches: () => new Map(),
    states: numbers => new Map(numbers.map(number => [number, { kind: "issue", open: false,
      closedAt: now - (number === 902 ? 1 : 5) * day, closer: null }])),
    reverted: () => null, verified: () => ({ contained: false }), assertUnused: () => {},
  };
  const omitted = scratchOmissions(source, { now, display: path => path, open: [], observe,
    openIssues: () => [], readOpenIssues: () => [] }).map(row => row.name);
  assert.deepEqual(omitted, ["900"]);
  const request = { path, cache, data, device: statSync(data).dev };
  seedData(request, () => []);
  const omissions = () => omitted;
  assert.throws(() => stageData(request, { quiescent() {}, assertUnused() {}, omissions }),
    /byte\/entry verification differs \(0\/5 vs 7\/7\)/);
  assert.equal(readFileSync(join(destination, "900", "payload"), "utf8"), "payload");
  let checks = 0;
  const result = stageData({ ...request, backup }, {
    quiescent(origin, scratch) { assert.equal(origin, source); assert.ok(scratch); checks++; },
    assertUnused() {},
    omissions,
  });
  try {
    assert.equal(statSync(source).mode & 0o777, 0);
    assert.deepEqual(result.counts, { entries: 5n, bytes: 0n });
    assert.equal(checks, 2);
  } finally { chmodSync(source, 0o700); }
  assert.ok(existsSync(join(backup, "900")));
  assert.ok(existsSync(join(destination, "other/900")));
  assert.ok(!existsSync(join(destination, "900")));
});

test("a cited folder whose build output the sweep prunes is never omitted whole from a data move", t => {
  const source = join(testScratch(t, "move-data-prune"), "nts-scratch"), folder = join(source, "901");
  const day = 86_400_000, now = Date.parse("2026-11-30T12:00:00Z"), settled = (now - 10 * day) / 1000;
  mkdirSync(folder, { recursive: true });
  const object = Buffer.alloc(64);
  object.write("\x7fELF", "latin1"); object[4] = 2; object[5] = 1; object[6] = 1; object.writeUInt16LE(1, 16);
  writeFileSync(join(folder, "build.o"), object);
  for (const path of [join(folder, "build.o"), folder]) utimesSync(path, settled, settled);
  const observe: IssueScratchObservations = {
    main: () => new Map([["nts-scratch/901", { why: "cited on main", texts: () => [] }]]),
    branches: () => new Map(),
    states: numbers => new Map(numbers.map(number => [number, { kind: "issue", open: false, closedAt: now - 5 * day, closer: null }])),
    reverted: () => null, verified: () => ({ contained: false }), assertUnused: () => {},
  };
  const lines: string[] = [];
  const omitted = scratchOmissions(source, { now, display: path => path, open: [], observe,
    openIssues: () => [], readOpenIssues: () => [] }, line => lines.push(line));
  assert.deepEqual(omitted, []);
  assert.ok(existsSync(join(folder, "build.o")));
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
