// Owner-operated data move. The default only inventories the host.
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, realpathSync, rmdirSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { DISK_TRASH } from "../gate/disk-reclamation.ts";
import { GateResource } from "../gate/gate-resource.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { sharedCheckout, worktrees } from "../landing/git.ts";
import { workerPresence } from "../landing/pool-presence.ts";
import { describeUsers, treeUsers } from "../landing/tree-users.ts";
import { issueOfBranch } from "../tasks/branch.ts";
import { judgeIssueScratch, liveIssueScratch, type IssueScratchContext } from "./issue-scratch.ts";
import { SCRATCH_FOLDER_PATTERN } from "./keep.ts";
import { layout } from "./layout.ts";
import { once, readOpenIssueTexts } from "./open-issues.ts";
import { assertUnusedFolder } from "./run-retention.ts";

const DATA = "/mnt/nts-data";
const cache = join(homedir(), ".cache");
const full = layout(cache);
const fullCheckPaths = [relative(cache, full.tree), relative(cache, full.target)];
const SCRATCH = "nts-scratch";
const SLOT = /^[1-9][0-9]*$/;
const fullCheckUnits = [
  "nts-full-check-count.timer", "nts-full-check-disk-census.timer",
  "nts-full-check.service", "nts-full-check-count.service", "nts-full-check-disk-census.service",
  "nts-full-check-gate.service", "nts-full-check-records-core.service",
  "nts-full-check-records-wide.service", "nts-full-check-bench.service",
];
const scratchReaders = fullCheckUnits.filter(unit => /-(count|disk-census)\./.test(unit));
const rsyncFlags = ["-aHAXSx", "--checksum"];

const HELP = `Owner runbook for #1139

Use a checkout outside the moved directories and the Node in .tool-versions.
Keep your shell and migration logs outside the moved directories. Record
unit state and both df rows before each phase, after mount verification,
and after the owner separately approves retirement of the root backups.

  node tooling/full-check/move-data.ts --dry-run
  df -B1 / /mnt/nts-data
  df -i / /mnt/nts-data
  findmnt --mountpoint /mnt/nts-data
  git --no-optional-locks worktree list --porcelain

Pool relocation waits for #1244. Use the pool-owned operation once present.
It stages outside the lock and rechecks the free state inside the lock.
Keep held checkouts at their recorded paths until returned through pool.ts.
Keep the old pool physical, with no aliases to moved slots. The landing
tree and target, main's target, and legacy nts-<N>-scratch siblings stay put.

Full check
  systemctl --user stop nts-full-check-count.timer nts-full-check-disk-census.timer
  systemctl --user stop nts-full-check.service
  systemctl --user list-units 'nts-full-check*' --all --plain --no-legend
Stop remaining active units by exact name printed in the plan, including
gate, records, bench, count, disk census and any measurement scope. Hold
manual full-check launches through the mount checks.
Save the original unit files, overrides and schedule.

  mkdir -m 0700 -- "$backup_parent"
  node tooling/full-check/move-data.ts --stage nts-full-check/tree --backup "$backup_parent/tree"
  node tooling/full-check/move-data.ts --stage nts-full-check/target --backup "$backup_parent/target"

Bind both paths with the commands below. Use the pinned Node and
the saved schedule when reinstalling. This example uses the 03:00 schedule.
  node tooling/full-check/unit.ts --install --nightly-at=03:00
  systemctl --user start nts-full-check.service nts-full-check-count.timer nts-full-check-disk-census.timer
  node tooling/full-check/service.ts --status
  journalctl --user -u nts-full-check.service
Check that Git still registers the bound gate tree at the canonical path,
and that a fresh full check is green before the owner retires backups.

Scratch root
Use one quiet window for all scratch writers. Pause dispatch and have
workers finish or detach normally. The dry run names attached or unconfirmed
workers, the Signalbox services and agent scopes, the count and disk-census
timers/services and active issue-named units. Stop each applicable timer
before its service. Stop only these exact names, after workers drain.
  systemctl --user list-units 'nts-full-check*' 'nts-[0-9]*' 'signalbox*' --all --plain --no-legend
  systemctl --user stop nts-full-check-count.timer nts-full-check-disk-census.timer
  systemctl --user stop UNIT
Hold manual launches, editors and shells that could write scratch. Stage
rejects active writer units, attached/unconfirmed pool workers,
process and unit users of the source, and mount boundaries. Keep dispatch
paused through the mount and citation check. The controller and gate can
continue during scratch cutover if they have no scratch users.

  node tooling/full-check/move-data.ts --citations > "$citation_baseline"
  mkdir -m 0700 -- "$backup_parent"
  node tooling/full-check/move-data.ts --stage nts-scratch --backup "$backup_parent/nts-scratch"
Use a citation_baseline outside the moved root. The tool runs the existing
issue-scratch judgment and omits only currently sweepable, uncited folders.
Unknown folder observations leave those folders in the copy. An unavailable
open-issue snapshot blocks staging. The source keeps omitted
folders until the owner's backup retirement. The single bind preserves
normal issue-folder sweep behavior. After mounting, check the baseline.
  node tooling/full-check/move-data.ts --check-citations "$citation_baseline"
Review citations with spaces, globs or shell interpolation by hand, and
check recorded digests through the original prefix. Restore previously
active services and timers by exact name once checks pass.
  systemctl --user start UNIT

Bind cutover, after successful staging
The copy preserves metadata, hard links and sparseness. An empty rsync
checksum comparison and independent logical byte and entry counts must
agree. Each stage verifies its copy, atomically exchanges the origin with
an empty mode-000 sibling, then renames the original to the requested
backup path. For both full-check paths it holds the tree resource lock
(~/.cache/nts-full-check/tree.lock) from preflight through the final rename.
Use a physical backup parent on the
origin's device, outside the moved directories. Keep all writers quiescent
through the mount checks.
A failed stage may leave a partial destination. The next stage refuses
that path. Move it aside before retrying. Staging deletes no payload data.
If interrupted during cutover, inspect the origin, its .move-data-backup
sibling and the requested backup before retrying. The sibling may hold
the original and staging refuses to reuse it.
Use --verify PATH for a checksum and count check of an existing copy
while the origin is still in place.
  sync -f /mnt/nts-data
  df -B1 / /mnt/nts-data
For each path set origin and destination as printed by the survey.
As root, save /etc/fstab to a unique backup, then add the exact row from
the survey. The binds use nofail so an unavailable data drive permits boot.
The mode-000 placeholder prevents ordinary writes without the bind.
  cp -a -- /etc/fstab FSTAB_BACKUP
  editor /etc/fstab
  findmnt --verify --verbose
  systemctl daemon-reload
  mount "$origin"
  findmnt --mountpoint "$origin"
  stat -c '%d:%i' -- "$origin" "$destination"
Require equal device/inode, the expected mount source and correct data
mount ordering. For the gate tree also check Git by its mounted path.
  git --no-optional-locks worktree list --porcelain
  git --no-optional-locks -C "$origin" status --short
  df -B1 / /mnt/nts-data

Rollback
Stop the same writers. If writers resumed, or the backup was retired,
first check root headroom and prepare a fresh reverse copy while the data
mount is still in use. If there is insufficient room, keep the live mount.
  df -B1 / /mnt/nts-data
  mkdir -- "$reverse"
  rsync -aHAXSx --checksum --fsync -- "$destination/" "$reverse/"
  node --input-type=module -e 'import {verifyCopy} from "./tooling/full-check/move-data.ts"; verifyCopy(process.argv[1], process.argv[2]);' "$destination" "$reverse"
As root, save fstab and remove the batch's rows. Unmount exact paths.
Drain busy users by named unit or ordinary exit before retrying.
  cp -a -- /etc/fstab FSTAB_BACKUP
  editor /etc/fstab
  umount "$origin"
  systemctl daemon-reload
  findmnt --mountpoint "$origin"
After confirming the mount is gone, restore the verified reverse copy or
the untouched original backup into the canonical path.
  rmdir -- "$origin"
  mv -T --no-copy -- "$restore" "$origin"
Repeat the Git, df, citation and full-check verification. Restore saved
unit files and schedule before reopening dispatch. Keep the data copy
until the owner accepts the rollback.
`;

function command(tool: string, args: string[], codes = [0], cwd = "/", lock?: GateResource): string {
  const result = spawnSync(tool, args, { cwd, encoding: "utf8", maxBuffer: 64 << 20, stdio: lock?.stdio("pipe") });
  if (result.error || result.status === null || !codes.includes(result.status))
    throw Error(`${tool} ${args[0]}: ${result.error?.message ?? (result.stderr.trim() || result.signal || result.status)}`);
  return result.stdout;
}

function git(repo: string, args: string[], codes = [0]): string {
  return command("git", gitArguments(args), codes, repo);
}

function exactMount(path: string): string {
  return command("findmnt", ["--noheadings", "--output", "SOURCE", "--mountpoint", path], [0, 1]).trim();
}

function dataDevice(): number {
  if (!exactMount(DATA) || realpathSync(DATA) !== DATA) throw Error("mount the data filesystem at " + DATA);
  const device = statSync(DATA).dev;
  if (device === statSync(cache).dev) throw Error(DATA + " and " + cache + " are on the same device");
  return device;
}

export function checkLegacyPool(cache: string, mounts: readonly string[]): void {
  const pool = join(cache, "nts-pool");
  if (!existsSync(pool)) {
    if (readdirSync(cache).includes(basename(pool))) throw Error("dangling legacy pool link " + pool);
    return;
  }
  if (realpathSync(pool) !== pool || statSync(pool).dev !== statSync(cache).dev)
    throw Error("legacy pool must be a physical root-drive directory");
  if (mounts.some(path => path === pool || path.startsWith(pool + "/"))) throw Error("mount at or below legacy pool " + pool);
  for (const entry of readdirSync(pool, { withFileTypes: true }))
    if (entry.isSymbolicLink() && /^[0-9]+$/.test(entry.name)) throw Error("legacy pool slot link " + entry.name);
}

function mountTargets(): string[] {
  return command("findmnt", ["--raw", "--noheadings", "--output", "TARGET"]).trim().split("\n");
}

export function attachedWorkers(trees: ReturnType<typeof worktrees>): string[] {
  return trees.flatMap(({ branch, path }) => {
    const issue = branch ? issueOfBranch(branch) : null;
    return branch && issue !== null && workerPresence(path, branch).state !== "detached" ? [`#${issue} at ${path}`] : [];
  });
}

export function scratchOmissions(source: string, context: IssueScratchContext, log: (line: string) => void = () => {}):
  { name: string; why: string }[] {
  const folders = readdirSync(source, { withFileTypes: true })
    .filter(entry => entry.isDirectory() && SLOT.test(entry.name))
    .map(({ name }) => ({ path: join(source, name), folder: SCRATCH + "/" + name, issue: Number(name) }));
  const judgment = judgeIssueScratch(folders, context);
  log(`Issue-scratch sweep judged ${folders.length} numbered directories`);
  for (const line of [...judgment.notes, ...judgment.notices]) log(line);
  return judgment.removable.map(row => ({ name: basename(row.path), why: row.why }));
}

function liveOmissions(repo: string, sourceCache: string, log: (line: string) => void): string[] {
  const openIssues = once(() => readOpenIssueTexts(args => command("gh", args, [0], repo)));
  const texts = openIssues();
  const omitted = scratchOmissions(join(sourceCache, SCRATCH), {
    now: hostObservations().wallNow(), display: path => path, open: texts.map(issue => issue.number),
    openIssues, readOpenIssues: openIssues, observe: liveIssueScratch(repo),
  }, log);
  if (!omitted.length) return [];
  // The migration's citation audit also covers local branches of closed issues.
  const protectedRoots = new Set(citations(repo, sourceCache).paths.filter(path => path.startsWith(SCRATCH + "/"))
    .map(path => path.split("/")[1]));
  return omitted.flatMap(({ name, why }) => {
    if (protectedRoots.has(name)) {
      log(`Keep ${SCRATCH}/${name}: a committed citation audit token names it`);
      return [];
    }
    log(`Sweep would remove ${SCRATCH}/${name}: ${why}`);
    return [name];
  });
}

function activeUnits(): string[] {
  return command("systemctl", ["--user", "list-units", "nts-full-check*", "nts-[0-9]*", "signalbox*",
    "--all", "--plain", "--no-legend"]).trim().split("\n").filter(line => line.trim()).flatMap(line => {
    const [unit, , active] = line.trim().split(/\s+/);
    return unit && ["active", "activating", "deactivating", "reloading"].includes(active ?? "") ? [unit] : [];
  });
}

function phaseUnits(units: readonly string[], scratch: boolean): string[] {
  return units.filter(unit => scratch
    ? scratchReaders.includes(unit) || /^nts-[1-9][0-9]*[-.]/.test(unit)
      || unit === "signalbox@nts.service" || unit === "signalbox-console.service" || /^signalbox-tmux-sb-agents-/.test(unit)
    : unit.startsWith("nts-full-check"));
}

type DuResult = { status: number | null; stdout: string; stderr: string; error?: Error };
const du = (args: string[]): DuResult => spawnSync("du", args, { encoding: "utf8", maxBuffer: 8 << 20 });

function allocated(path: string, log: (line: string) => void, measure = du, omitted: readonly string[] = []): bigint | undefined {
  const result = measure(["--null", "-sx", "-B1", ...omitted.map(name => "--exclude=" + join(path, name)), "--", path]);
  if (result.error || (result.status !== 0 && result.status !== 1))
    throw Error(`du ${path}: ${result.error?.message ?? (result.stderr.trim() || result.status)}`);
  if (result.status === 1) log(`Unreadable while measuring ${path}: ${result.stderr.trim() || "du returned a partial result"}`);
  const match = /^(\d+)\t/.exec(result.stdout);
  return match ? BigInt(match[1]!) : undefined;
}

function shellQuote(value: string): string {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}

function mapping(path: string, sourceCache = cache, data = DATA): { source: string; destination: string; fstab: string } {
  const source = join(sourceCache, path), destination = join(data, path);
  const escape = (part: string) => part.replaceAll("\\", "\\134").replaceAll(" ", "\\040").replaceAll("\t", "\\011");
  return { source, destination, fstab: `${escape(destination)} ${escape(source)} none bind,nofail,x-systemd.requires-mounts-for=${escape(data)} 0 0` };
}

type Survey = {
  cache: string; data: string; device: number; target: string; mounts: string[];
  df: string; trees: ReturnType<typeof worktrees>; units: string[]; targetUsers: string;
};

export function reportSurvey(survey: Survey, omissions: () => string[], log: (line: string) => void = console.log,
  measure = du): void {
  const { cache, data, device, target, mounts, df, trees, units, targetUsers } = survey;
  checkLegacyPool(cache, mounts);
  log(df);
  log("Pool phase blocked until pool-owned relocation and allocation-root support land.");
  let poolBytes = 0n;
  const pool = join(cache, "nts-pool");
  for (const tree of trees.filter(tree => dirname(tree.path) === pool && SLOT.test(basename(tree.path)))) {
    const size = allocated(tree.path, log, measure);
    if (!tree.branch && size !== undefined) poolBytes += size;
    log(`  ${tree.path} | ${size ?? "unknown"} allocated bytes | ${tree.branch ? "held on " + tree.branch : "detached candidate; recheck under pool ownership"}`);
  }
  log(`  detached candidate measured total ${poolBytes}; relocated now 0 bytes; legacy pool has no alias`);
  for (const [label, stop] of [
    ["Full check", [...new Set([...fullCheckUnits, ...phaseUnits(units, false)])]],
    ["Scratch root", [...new Set([...scratchReaders, "signalbox@nts.service", "signalbox-console.service", ...phaseUnits(units, true)])]],
  ] as const) {
    log(`${label}: stop these exact units if active:`);
    for (const unit of stop) log(`  ${unit} (${units.includes(unit) ? "active" : "inactive or unloaded"})`);
  }
  const workers = attachedWorkers(trees);
  log(`Scratch root: drain attached or unconfirmed pool workers: ${workers.join(", ") || "none observed"}`);
  log("Scratch root: pause all dispatch and manual writers. Stage checks units, worker presence, process users, and mount boundaries.");

  function move(path: string, phase: string, bytes: bigint): void {
    const { source, destination, fstab } = mapping(path, cache, data);
    log(`${phase} | ${bytes} allocated bytes to copy | ${source} -> ${destination}`);
    log(`  copy, verify and prepare mountpoint with --stage ${shellQuote(path)} --backup BACKUP`);
    log(`  fstab: ${fstab}`);
    log(`  owner as root: mount ${shellQuote(source)}; verify cutover; retire backup after acceptance`);
  }
  let fullBytes = 0n;
  for (const path of fullCheckPaths) {
    const source = join(cache, path);
    if (!existsSync(source)) { log(`Full check | missing ${source}`); continue; }
    if (statSync(source).dev === device) { log(`Full check | already on data device: ${source}`); continue; }
    const size = allocated(source, log, measure) ?? 0n;
    fullBytes += size;
    move(path, "Full check", size);
  }
  log("  Reinstall full-check units with pinned Node; restart and confirm a fresh green.");
  let scratchBytes = 0n, copyBytes = 0n, skippedBytes = 0n;
  const scratch = join(cache, SCRATCH);
  if (existsSync(scratch) && statSync(scratch).dev !== device) {
    const names = omissions();
    for (const name of names) {
      const size = allocated(join(scratch, name), log, measure);
      log(`  Omit ${SCRATCH}/${name} from copy | ${size ?? "unknown"} allocated bytes`);
      skippedBytes += size ?? 0n;
    }
    scratchBytes = allocated(scratch, log, measure) ?? 0n;
    copyBytes = names.length ? allocated(scratch, log, measure, names) ?? scratchBytes : scratchBytes;
    log(`Scratch root ${scratchBytes} allocated bytes; sweep omissions ${skippedBytes} in ${names.length} folders (independent sizes)`);
    move(SCRATCH, "Scratch root", copyBytes);
    log("  Compare committed citations after the bind and before retiring the root backup.");
  } else log(`Scratch root | ${existsSync(scratch) ? "already on data device" : "missing"}: ${scratch}`);
  const legacy = readdirSync(cache).filter(name => /^nts-[1-9][0-9]*-scratch$/.test(name));
  for (const name of legacy) log(`Legacy scratch outside this bind: ${join(cache, name)}`);
  log(`Main target outside this move: ${target} | ${existsSync(target) ? allocated(target, log, measure) ?? "unknown" : 0n} allocated bytes | ${targetUsers}`);
  const [, root, freeData] = df.split("\n");
  const available = (line?: string) => BigInt(line!.trim().split(/\s+/)[1]!);
  const fullRoot = available(root) + fullBytes, fullData = available(freeData) - fullBytes;
  log(`Full check ${fullBytes}; scratch copy ${copyBytes}; sweep omissions ${skippedBytes}; total root origins ${fullBytes + scratchBytes} allocated bytes`);
  log(`Projected available after full-check backup retirement: / ${fullRoot}; ${data} ${fullData} bytes`);
  log(`Projected available after both backups retire: / ${fullRoot + scratchBytes}; ${data} ${fullData - copyBytes} bytes`);
}

function plan(repo: string): void {
  const device = dataDevice(), target = join(repo, "target");
  let targetUsers: string;
  try {
    const observed = treeUsers(target);
    targetUsers = observed.length ? describeUsers(observed) : "no process user observed in this sample";
  } catch (error) { targetUsers = "ownership unavailable: " + String(error); }
  reportSurvey({ cache, data: DATA, device, target, targetUsers, mounts: mountTargets(), trees: worktrees({ root: repo }),
    units: activeUnits(), df: command("df", ["-B1", "--output=source,avail,target", "/", DATA]).trim() },
  () => {
    try { return liveOmissions(repo, cache, console.log); }
    catch (error) { console.log("Sweep judgment unavailable. The estimate retains every folder: " + String(error)); return []; }
  });
}

export function directoryCounts(root: string, omitted: readonly string[] = []): { entries: bigint; bytes: bigint } {
  const device = lstatSync(root).dev;
  let entries = 0n, bytes = 0n;
  function walk(path: string): void {
    const info = lstatSync(path, { bigint: true });
    if (info.dev !== BigInt(device)) throw Error("cross-device entry " + path);
    entries++;
    if (info.isDirectory()) {
      for (const name of readdirSync(path))
        if (path !== root || !omitted.includes(name)) walk(join(path, name));
    } else if (info.isFile() || info.isSymbolicLink()) bytes += info.size;
    else if (!info.isFIFO() && !info.isSocket() && !info.isBlockDevice() && !info.isCharacterDevice())
      throw Error("unsupported entry " + path);
  }
  walk(root);
  return { entries, bytes };
}

function excludes(omitted: readonly string[]): string[] {
  return omitted.map(name => {
    if (!SLOT.test(name)) throw Error("invalid sweep omission: " + name);
    return "--exclude=/" + name + "/";
  });
}

function refusePartial(destination: string): never {
  throw Error(`staging destination already exists: ${destination}. Move it aside before retrying.`);
}

type Transfer = (tool: "rsync" | "mv", args: string[]) => string;

export function copyPayload(source: string, destination: string, omitted: readonly string[] = [], run: Transfer = command): void {
  try { mkdirSync(destination); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === "EEXIST") refusePartial(destination);
    throw error;
  }
  run("rsync", [...rsyncFlags, "--fsync", ...excludes(omitted), "--", source + "/", destination + "/"]);
}

export function verifyCopy(source: string, destination: string, omitted: readonly string[] = [], run: Transfer = command): { entries: bigint; bytes: bigint } {
  const differences = run("rsync", [...rsyncFlags, "--dry-run", "--itemize-changes", "--out-format=%i %n%L",
    ...excludes(omitted), "--", source + "/", destination + "/"]);
  if (differences) throw Error("checksum verification differs:\n" + differences.slice(0, 2000));
  const left = directoryCounts(source, omitted), right = directoryCounts(destination);
  if (left.bytes !== right.bytes || left.entries !== right.entries)
    throw Error(`byte/entry verification differs (${left.bytes}/${left.entries} vs ${right.bytes}/${right.entries})`);
  return right;
}

function assertNoPendingTrash(target: string): void {
  // Detachment takes the tree lock. An existing trash entry may already be
  // draining under its own owner, so its enclosing target cannot be copied.
  if (!lstatSync(target, { throwIfNoEntry: false })?.isDirectory()) return;
  const trash = join(target, DISK_TRASH);
  const info = lstatSync(trash, { throwIfNoEntry: false });
  if (info && (!info.isDirectory() || readdirSync(trash).length))
    throw Error("pending disk reclamation trash: " + trash);
}

function sameInode(path: string, expected: { dev: number; ino: number }): boolean {
  const info = lstatSync(path, { throwIfNoEntry: false });
  return info?.dev === expected.dev && info.ino === expected.ino;
}

function moveAside(source: string, sibling: string, backup: string, run: Transfer): void {
  const original = lstatSync(source);
  // A cross-parent exchange would need write access to the placeholder to
  // change its '..'. Within the same parent it can already have mode 000.
  mkdirSync(sibling, { mode: 0 });
  const placeholder = lstatSync(sibling);
  const exchange = () => run("mv", ["-T", "--exchange", "--no-copy", "--", source, sibling]);
  try {
    chmodSync(sibling, 0);
    exchange();
    run("mv", ["-T", "--no-copy", "--update=none-fail", "--", sibling, backup]);
  } catch (error) {
    try {
      if (sameInode(source, placeholder) && sameInode(sibling, original)) exchange();
      if (sameInode(sibling, placeholder)) rmdirSync(sibling);
    } catch (restoreError) {
      throw Error(`cutover failed (${String(error)}). Recovery failed (${String(restoreError)}). Inspect ${source}, ${sibling} and ${backup}.`);
    }
    throw error;
  }
}

type StageRequest = { path: string; cache: string; data: string; device: number; backup?: string };
type StageGuards = {
  quiescent(source: string, scratch: boolean): void;
  assertUnused(path: string): void;
  omissions(): readonly string[];
};

export function stageData({ path, cache, data, device, backup }: StageRequest, guards: StageGuards,
  wrapTransfer: (run: Transfer) => Transfer = run => run): {
  source: string; destination: string; fstab: string; counts: ReturnType<typeof verifyCopy>;
} {
  const scratch = path === SCRATCH;
  if (!scratch && !fullCheckPaths.includes(path)) throw Error("not a full-check path or the scratch root: " + path);
  const { source, destination, fstab } = mapping(path, cache, data);
  const tree = layout(cache).tree;
  const resource = scratch ? null : GateResource.tryAcquire(tree + ".lock");
  if (!scratch && !resource) throw Error("tree resource lock is held: " + tree + ".lock");
  try {
    const run = wrapTransfer((tool, args) => command(tool, args, [0], "/", resource ?? undefined));
    const sibling = source + ".move-data-backup";
    if (lstatSync(sibling, { throwIfNoEntry: false })) throw Error("unfinished move at " + sibling);
    const rootDevice = statSync(cache).dev;
    if (!lstatSync(source).isDirectory() || realpathSync(source) !== source || statSync(source).dev !== rootDevice)
      throw Error("source must be a physical root-drive directory: " + source);
    if (!scratch) assertNoPendingTrash(source === tree ? join(tree, "target") : source);
    guards.quiescent(source, scratch);
    if (backup !== undefined) {
      if (lstatSync(destination, { throwIfNoEntry: false })) refusePartial(destination);
      if (backup === sibling) throw Error("backup path is reserved for cutover: " + sibling);
      if (lstatSync(backup, { throwIfNoEntry: false })) throw Error("backup path already exists: " + backup);
      const parent = dirname(backup);
      if (realpathSync(parent) !== parent || statSync(parent).dev !== rootDevice ||
          [...fullCheckPaths, SCRATCH].some(moved => backup.startsWith(join(cache, moved) + "/")))
        throw Error("backup parent must be a physical root-drive directory outside the moved paths: " + parent);
    }
    const omitted = scratch ? guards.omissions() : [];
    if (backup !== undefined) {
      mkdirSync(dirname(destination), { recursive: true });
      if (realpathSync(dirname(destination)) !== dirname(destination) || statSync(dirname(destination)).dev !== device)
        throw Error("destination parent must be on the data device: " + dirname(destination));
      copyPayload(source, destination, omitted, run);
    }
    if (realpathSync(destination) !== destination || statSync(destination).dev !== device || !lstatSync(destination).isDirectory())
      throw Error("destination must be a physical data-drive directory: " + destination);
    guards.assertUnused(destination);
    const counts = verifyCopy(source, destination, omitted, run);
    guards.quiescent(source, scratch);
    if (backup !== undefined) moveAside(source, sibling, backup, run);
    return { source, destination, fstab, counts };
  } finally { resource?.close(); }
}

function stage(repo: string, path: string, backup?: string): void {
  const device = dataDevice();
  checkLegacyPool(cache, mountTargets());
  const { source, destination, fstab, counts } = stageData({ path, cache, data: DATA, device, backup }, {
    quiescent(source, scratch) {
      const units = phaseUnits(activeUnits(), scratch);
      if (units.length) throw Error("quiesce these units first: " + units.join(" "));
      if (scratch) {
        const workers = attachedWorkers(worktrees({ root: repo }));
        if (workers.length) throw Error("drain attached or unconfirmed pool workers: " + workers.join(", "));
      }
      assertUnusedFolder(source);
    },
    assertUnused: assertUnusedFolder,
    omissions: () => liveOmissions(repo, cache, console.log),
  });
  console.log(`Verified ${counts.bytes} logical bytes in ${counts.entries} entries from ${source} to ${destination}`);
  if (backup === undefined) return;
  console.log(`Moved the origin to ${backup} and installed the mode-000 mountpoint at ${source}`);
  console.log("Owner fstab row: " + fstab);
  console.log("Owner as root: mount " + shellQuote(source));
}

export function citations(repo: string, sourceCache = cache): { paths: string[]; missing: string[] } {
  const main = git(repo, ["rev-parse", "--verify", "refs/heads/main^{commit}"]).trim();
  const branchHeads = git(repo, ["for-each-ref", "--format=%(refname:short)%00%(objectname)", "refs/heads"]).trim()
    .split("\n").flatMap(row => {
      const [branch, head] = row.split("\0");
      return branch && head && issueOfBranch(branch) !== null ? [head] : [];
    });
  const pattern = `(${SCRATCH_FOLDER_PATTERN})(/[-+.%@_=a-zA-Z0-9/]+)?`;
  const pathToken = new RegExp("^" + pattern + "$");
  const seen = new Set<string>();
  function collect(ref: string, files: string[]): void {
    const output = git(repo, ["--literal-pathspecs", "grep", "--threads=2", "--no-line-number", "--no-column",
      "--color=never", "-I", "-h", "-o", "-E", pattern, ref, "--", ...files], [0, 1]);
    for (const match of output.split("\n").filter(Boolean)) {
      if (!pathToken.test(match)) throw Error("unexpected scratch citation from git grep: " + match);
      const path = match.replace(/\.+$/, "");
      if (!path.split("/").some(part => part === "." || part === "..")) seen.add(path);
    }
  }
  collect(main, []);
  for (const head of new Set(branchHeads)) {
    const changed = git(repo, ["diff", "--name-only", "--no-renames", "--diff-filter=AMT", "-z", main, head]).split("\0").filter(Boolean);
    for (let at = 0; at < changed.length; at += 512) collect(head, changed.slice(at, at + 512));
  }
  const paths = [...seen].sort();
  return { paths, missing: paths.filter(path => !existsSync(join(sourceCache, path))) };
}

export function checkCitations(repo: string, baseline: string, sourceCache = cache, log = console.log): void {
  const before = JSON.parse(readFileSync(baseline, "utf8")) as ReturnType<typeof citations>;
  const after = citations(repo, sourceCache);
  const knownMissing = new Set(before.missing);
  const missing = new Set([...after.missing, ...before.paths.filter(path => !existsSync(join(sourceCache, path)))]);
  const broken = [...missing].filter(path => !knownMissing.has(path));
  log(`${after.paths.length} committed path tokens, ${missing.size} missing, ${broken.length} newly missing`);
  if (broken.length) throw Error("scratch paths lost:\n" + broken.join("\n"));
}

function main(args: string[]): void {
  const [mode = "--dry-run", value, option, backup] = args;
  if (args.length === 1 && mode === "--help") { process.stdout.write(HELP); return; }
  const repo = sharedCheckout();
  if (args.length <= 1 && mode === "--dry-run") plan(repo);
  else if (args.length === 4 && mode === "--stage" && value && option === "--backup" && backup)
    stage(repo, value, resolve(backup));
  else if (args.length === 2 && mode === "--verify" && value) stage(repo, value);
  else if (args.length === 1 && mode === "--citations") process.stdout.write(JSON.stringify(citations(repo), null, 2) + "\n");
  else if (args.length === 2 && value && mode === "--check-citations") checkCitations(repo, resolve(value));
  else throw Error("usage: move-data.ts [--help | --dry-run | --stage PATH --backup BACKUP | --verify PATH | --citations | --check-citations FILE]");
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try { main(process.argv.slice(2)); }
  catch (error) {
    process.stderr.write("move-data: " + (error instanceof Error ? error.message : String(error)) + "\n");
    process.exitCode = 1;
  }
}
