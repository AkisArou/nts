import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { DiskCapacity, type DiskFloor } from "../gate/disk-capacity.ts";
import { DISK_TRASH, orderReclamation, type ReclaimKind, type ReclaimOptions, type ReclaimReport, type TrashEntry } from "../gate/disk-reclamation.ts";
import type { HostObservations } from "../gate/host-observations.ts";
import { deleteBranch, revParse, worktrees } from "./git.ts";
import { Pool, type PoolEffects, type PoolOptions, runPoolCommand } from "./pool.ts";
import { assertWorkerPresenceWritable, migrateWorkerPresence, migrationPending, removeWorkerPresence, workerPresence, writeWorkerPresence, type PresenceStore } from "./pool-presence.ts";
import { TreePin, type TreePinEffects } from "./tree-pin.ts";
import { treeUsers, type TreeProcessFiles } from "./tree-users.ts";
import { absent, observedFiles } from "./observed-files-fixture.ts";
import { observedGit } from "./observed-git-fixture.ts";
import { missingCall } from "./run-observations-fixture.ts";

export const GB = 2 ** 30, DAY = 86_400_000, FLOOR = 40 * GB;
export const NOW = Date.parse("2026-11-06T12:00:00Z");
const boot = "11111111-1111-1111-1111-111111111111";

/** `added` is the pool's folder on a second disk, with its own free bytes; `floors` replaces the disks' declared floors. */
export function observedPool(size = 2, options: PoolOptions & { added?: { folder: string; freeBytes: number }; floors?: readonly DiskFloor[] } = {}, dir = "/observed-pool") {
  const { added } = options;
  let now = NOW, freeBytes = 1000 * GB, freeInodes = 1000;
  let allocated: Record<string, number> = {};
  const files = observedFiles(() => now);
  const s = { ...observedGit(dir, files, () => now), dir };
  s.commit({ "Cargo.toml": "[workspace]\n[profile.nts-dev]\ndebug=0\n" }, "ignore targets");
  const poolDir = join(dir, "pool"), linked: string[] = [];
  if (added) files.mkdirSync(added.folder, { recursive: true });
  const resources = new Set<string>(), fds = new Map<number, string>();
  const held = (path: string) => {
    if (resources.has(path)) return null;
    resources.add(path);
    return { close: () => { resources.delete(path); } };
  };
  const presence: PresenceStore = {
    uid: () => 1000, stat: files.lstatSync, read: files.readFileSync, record: files.record,
    remove: path => files.rmSync(path, { force: true }),
  };
  let pins = 0, nextFd = 10;
  const pinEffects: TreePinEffects = {
    pid: () => 1000, uid: presence.uid, uuid: () => `${dir}:pin:${++pins}`,
    identity: pid => `${boot} ${pid} 1`, lstat: files.lstatSync,
    fstat: fd => files.lstatSync(fds.get(fd) ?? missingCall("pin fd " + fd)),
    open: path => { const fd = ++nextFd; fds.set(fd, path); return fd; },
    close: fd => { assert.ok(fds.delete(fd), "close an owned pin"); },
    mkdir: files.mkdirSync, list: files.readdirSync, rmdir: path => files.rmSync(path),
  };
  const host = new Proxy<Partial<HostObservations>>({
    disk: path => added && path.startsWith(added.folder) ? { freeBytes: added.freeBytes, freeInodes, mount: "/mnt/nts-data" } : { freeBytes, freeInodes, mount: "/" },
    now: () => now, wallNow: () => now,
    allocatedBytes: path => allocated[path] ?? 0,
  }, { get: (target, property, receiver) => {
    if (Reflect.has(target, property)) return Reflect.get(target, property, receiver);
    return missingCall("host observation " + String(property));
  } }) as HostObservations;
  const processFiles: TreeProcessFiles = {
    uid: () => 1000, self: () => 1000,
    text: path => files.readFileSync(path, "utf8"), entries: files.readdirSync, link: path => {
      if (!files.existsSync(path)) throw absent(path);
      return files.readlinkSync(path);
    },
    physical: path => { files.get(path); return path; }, stat: files.lstatSync,
    cgroupStat: path => { const info = files.statSync(path); return { device: String(info.dev), inode: String(info.ino) }; },
    liveCgroupIdentity: path => missingCall("live cgroup " + path),
  };
  const completed = (tree: string, name: string) => files.existsSync(join(tree, "target", name, ".observed-completion"));
  const completeBuild = (tree: string, name: string, output: string) => {
    assert.equal(output, join(tree, "target", name));
    files.writeFileSync(join(output, ".observed-completion"), "successful observation");
  };

  const effects: PoolEffects = {
    folders: dir => ({ dir, ...(added ? { added: added.folder } : {}) }),
    run: (_git, args, cwd) => { const reply = s.command(args, cwd); return { ...reply, stdout: reply.stdout.trim(), stderr: reply.stderr.trim() }; },
    worktrees, revParse, deleteBranch,
    list: files.readdirSync, exists: files.existsSync, read: path => {
      const moved = [...s.checkouts.values()].find(row => path === join(s.gitDir(row.path), "logs/HEAD"));
      return moved ? `${"0".repeat(40)} ${moved.head} nts <nts@example.invalid> ${Math.floor(moved.movedAt / 1000)} +0200\tcheckout: moving > to a task\n` : files.readFileSync(path, "utf8");
    }, mtime: path => files.statSync(path).mtimeMs, clock: () => now, pause: ms => { now += ms; },
    pin: (path, create) => TreePin.open(path, create, pinEffects),
    treeResource: held,
    completedBuild: (tree, name) => completed(tree, name),
    presence: (tree, branch) => workerPresence(tree, branch, presence),
    assertPresenceWritable: tree => assertWorkerPresenceWritable(tree, presence),
    writePresence: (tree, branch, state, at) => writeWorkerPresence(tree, branch, state, at, presence),
    removePresence: tree => removeWorkerPresence(tree, presence),
    migrationPending: (tree, branch) => migrationPending(tree, branch, presence),
    migratePresence: (tree, branch) => migrateWorkerPresence(tree, branch, presence),
    capacity(settings) {
      const capacity = new DiskCapacity({ ...settings, ...(options.floors ? { floors: options.floors } : {}),
        transactionOwner: { pid: 1000, identity: boot + " 1000 1", unit: "observed.service" },
      });
      const diskHost = capacity.host, owns = settings?.reclamation?.ownership ?? (() => {});
      let generation = 0, inside = false;
      capacity.state.read = () => ({ version: 1, generation, intents: [] });
      capacity.state.advance = () => { generation++; };
      capacity.transactions.run = (_operation, _path, body) => {
        const lock = held(join(poolDir, ".lock"));
        assert.ok(lock);
        try { diskHost.now(); return body(); }
        finally { try { diskHost.now(); } finally { lock.close(); } }
      };
      capacity.poolOperation = (body, busy, again = () => false) => {
        files.mkdirSync(poolDir, { recursive: true });
        let lock = held(join(poolDir, ".operations.lock"));
        while (!lock && again()) lock = held(join(poolDir, ".operations.lock"));
        if (!lock) return busy();
        inside = true;
        try { return body(); } finally { inside = false; lock.close(); }
      };
      capacity.poolTarget = (_path, body) => { assert.equal(inside, true); return body(); };
      capacity.admitSync = path => { assert.ok(capacity.reading(path).admitted); };
      capacity.trash = (): TrashEntry[] => {
        const root = join(poolDir, DISK_TRASH);
        if (!files.existsSync(root)) return [];
        return files.readdirSync(root).map(name => {
          const path = join(root, name);
          return { path, allocatedBytes: null, ageMs: diskHost.wallNow() - files.statSync(path).mtimeMs, kind: null, diagnostic: "missing trash receipt" };
        });
      };
      const reclaim = (path: string, protect: readonly { root: string; target: string }[] = [], maintenance?: NonNullable<ReclaimOptions["maintenance"]>) => {
        const before = capacity.reading(path);
        const triggered = before.freeBytes < before.lowBytes;
        const report: ReclaimReport = {
          triggered, lockHeldMs: 0, maxLockHeldMs: 0, before: before.freeBytes, after: before.freeBytes,
          triggerBytes: before.lowBytes, goalBytes: before.highBytes, removed: [], kept: [],
        };
        if (!triggered && !maintenance) return report;
        const trees = [...s.checkouts.values()].filter(tree => [poolDir, added?.folder].includes(dirname(tree.path)) && capacity.reading(tree.path).mount === before.mount);
        const inventory = trees.map(tree => ({ tree: tree.path, target: join(tree.path, "target"), service: false }));
        const candidates: { tree: string; root: string; kind: ReclaimKind; target: string; movedAt: number; branch?: string }[] = [];
        const keep = (root: string, reason: string, routine: boolean) => {
          if (!report.kept.some(row => row.root === root && row.reason === reason)) report.kept.push({ root, reason, routine });
        };
        for (const tree of trees) {
          const path = tree.path, target = join(path, "target");
          const state = workerPresence(path, tree.branch, presence);
          if (!tree.branch && state?.state === 'attached') {
            keep(path, state.diagnostic ?? 'detached checkout remains owned by an attached worker: ' + state.recordedBranch, !state.diagnostic);
            continue;
          }
          if (tree.branch && (!triggered || state?.state !== "detached")) {
            keep(path, "branch remains owned: " + tree.branch, true);
            continue;
          }
          if (!tree.branch && s.dirty(path).length) { keep(path, "uncommitted changes", false); continue; }
          const movedAt = state?.detachedAt ?? tree.movedAt;
          const add = (root: string, kind: ReclaimKind) => candidates.push({ tree: path, root, kind, target, movedAt, ...(tree.branch ? { branch: tree.branch } : {}) });
          if (!files.existsSync(target)) { if (!tree.branch) add(path, "unbuilt-checkout"); continue; }
          const cache = files.existsSync(join(target, "CACHEDIR.TAG"));
          const leftovers = files.readdirSync(target).filter(name => !["nts-dev", "clippy", "debug", "CACHEDIR.TAG", DISK_TRASH].includes(name));
          for (const name of leftovers) keep(join(target, name), "unrecognized target content; writer: observed fixture", true);
          if (!tree.branch && files.existsSync(join(target, "debug"))) add(join(target, "debug"), "obsolete-profile");
          const kind = tree.branch ? "detached-build-output" : "free-build-output";
          if (cache && !leftovers.length) add(target, kind);
          else for (const name of ["nts-dev", "clippy"]) if (completed(path, name) || cache && files.existsSync(join(target, name))) add(join(target, name), kind);
        }
        const unused = (tree: string) => maintenance?.newTrees !== undefined && dirname(tree) !== maintenance.newTrees;
        const { retained, warmReason } = orderReclamation(candidates, inventory.filter(target => !unused(target.tree)),
          target => completed(target.tree, "nts-dev"), maintenance?.keep);
        for (const candidate of candidates) {
          if (triggered && report.after >= before.highBytes) break;
          if (!triggered && maintenance && !unused(candidate.tree) && candidate.movedAt >= maintenance.before) continue;
          if (candidate.kind === "free-build-output" && retained.has(candidate.target)) {
            keep(candidate.target, warmReason, true);
            continue;
          }
          if (!files.existsSync(candidate.root)) continue;
          try {
            if (protect.some(owner => owner.root === candidate.tree)) throw Error("protected pool tree: " + candidate.tree);
            owns(candidate.tree, candidate.root);
          } catch (error) { keep(candidate.root, (error as Error).message, false); continue; }
          const bytes = diskHost.allocatedBytes(candidate.root), previous = report.after;
          if (candidate.kind === "unbuilt-checkout") s.git(["worktree", "remove", candidate.tree]);
          else files.rmSync(candidate.root, { recursive: true });
          report.after = capacity.reading(path).freeBytes;
          report.removed.push({ root: candidate.root, kind: candidate.kind, allocatedBytes: bytes, freeBytesChange: report.after - previous,
            facts: [candidate.branch ? "explicit detached worker; task checkout retained" : "detached clean published worktree"],
            ...(candidate.branch ? { tree: candidate.tree, task: candidate.branch } : {}) });
          maintenance?.removed?.(report.removed.at(-1)!);
        }
        return report;
      };
      capacity.reclaim = (path, protect) => reclaim(path, protect);
      capacity.upkeep = maintenance => reclaim(poolDir, [], maintenance);
      return capacity;
    },
  };
  const openPool = (inputs: (tree: string) => void = tree => linked.push(tree), overrides: PoolOptions = {}) => new Pool(poolDir, s.gitView, inputs, {
    host, processes: { proc: join(dir, "proc"), pids: [], files: processFiles },
    reclamation: { services: [], ownership: () => {} },
    targetBytes: tree => {
      const target=join(tree,"target");
      return files.existsSync(target) ? files.under(target).reduce((total,[path])=>total+files.statSync(path).size,0) : null;
    },
    ...options, ...overrides, effects,
  });
  const p = openPool();
  if (size) p.init(size);
  const withTime = <T>(time: number, body: () => T) => {
    const saved = now; now = time;
    try { return body(); } finally { now = saved; }
  };
  return {
    s, p, host, files, linked, openPool, completeBuild, held, processFiles, fds, boot, withTime, effects,
    at: (ago: number) => new Proxy(p, { get(target, property, receiver) {
      const value = Reflect.get(target, property, receiver);
      return typeof value === "function" ? (...args: unknown[]) => withTime(NOW - ago, () => value.apply(target, args)) : value;
    } }),
    freedAt: (name: string, ago: number) => { s.checkouts.get(join(poolDir, name))!.movedAt = NOW - ago; },
    observe: (disk: { freeBytes: number; freeInodes: number }, paths: Record<string, number> = {}) => {
      freeBytes = disk.freeBytes; freeInodes = disk.freeInodes; allocated = paths;
    },
    async cli(...args: string[]) {
      const stdout: string[] = [], stderr: string[] = [];
      const status = await runPoolCommand([...args, "--pool", poolDir], dir => { assert.equal(dir, poolDir); return p; },
        { log: line => stdout.push(line), error: line => stderr.push(line) }, () => now);
      return { status, stdout: stdout.join("\n"), stderr: stderr.join("\n") };
    },
  };
}

export type ObservedPool = ReturnType<typeof observedPool>;
export function observedProcess(f: ObservedPool, pid = 42, name = "worker") {
  const root = f.s.dir, proc = join(root, "proc"), task = join(proc, String(pid)), tree = join(root, "process-tree");
  const { files } = f;
  files.mkdirSync(tree);
  files.mkdirSync(join(task, "fd"), { recursive: true });
  files.writeFileSync(join(task, "comm"), name + "\n");
  files.writeFileSync(join(task, "status"), "Uid:\t1000\t1000\t1000\t1000\n");
  files.writeFileSync(join(task, "stat"), `${pid} (${name}) ` + ["S", ...Array<string>(18).fill("0"), "99"].join(" "));
  files.writeFileSync(join(task, "cgroup"), "0::/user.slice/nts-agent-private.service\n");
  files.symlinkSync("/outside", join(task, "cwd"));
  files.symlinkSync("/outside/program", join(task, "exe"));
  const options = { proc, pids: [pid], files: f.processFiles };
  return { root, proc, task, tree, options, pid, users: (tree: string) => treeUsers(tree, options) };
}
